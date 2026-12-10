//! Teclado: atajos, campos de texto, envío de teclas al pane, entrada
//! simulada por IPC y reporte de foco.

use alacritty_terminal::term::TermMode;
use hw_core::config::OptionAsAlt;
use winit::event::{ElementState, KeyEvent};
use winit::event_loop::ActiveEventLoop;

use crate::find_bar::is_regex_toggle;
use crate::keys::{Action, Chord, EncodeOpts};
use crate::line_edit::EditKey;
use crate::{App, keys, macos};

/// Entrada simulada por el IPC (`vord key`, `vord type`), en orden. Se procesa
/// en el hilo de la UI tras atender el socket, por el mismo camino que el
/// teclado real salvo que nunca llega al pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingInput {
    /// Acorde: al campo de texto si hay uno y es una tecla de edición (o ⌥⌘R
    /// con la barra de búsqueda); si no, al keymap. Sin campo ni atajo, se
    /// ignora.
    Chord(Chord),
    /// Texto para el campo de texto activo; sin campo, se ignora.
    Text(String),
}

impl App {
    /// Hay un campo de texto con el foco del teclado: el renombre de un tab o
    /// la barra de búsqueda (si están los dos, manda el renombre). Mientras
    /// tanto ninguna tecla llega al pane.
    pub(crate) fn text_field_active(&self) -> bool {
        self.tab_edit.is_some() || self.find.is_some()
    }

    /// Tecla de edición para el campo de texto activo.
    pub(crate) fn text_field_key(&mut self, key: &EditKey) {
        if self.tab_edit.is_some() {
            self.tab_edit_key(key);
        } else if self.find.is_some() {
            self.find_key(key);
        }
    }

    /// Texto (IME, pegado o `vord type`) para el campo de texto activo.
    pub(crate) fn text_field_insert(&mut self, text: &str) {
        if let Some(edit) = &mut self.tab_edit {
            if edit.line.insert(text) {
                self.needs_redraw = true;
            }
        } else if self.find.is_some() {
            self.find_insert(text);
        }
    }

    /// Copiar, pegar y seleccionar todo con un campo de texto activo: van al
    /// campo y no al pane. Devuelve `false` si la acción no es para el campo.
    /// Con la barra de búsqueda, ⌘C sin todo seleccionado copia la selección
    /// del pane.
    pub(crate) fn text_field_action(&mut self, a: Action) -> bool {
        let line = if let Some(edit) = &mut self.tab_edit {
            &mut edit.line
        } else if let Some(bar) = &mut self.find {
            if a == Action::Copy && (!bar.line.is_all_selected() || bar.line.text().is_empty()) {
                return false;
            }
            &mut bar.line
        } else {
            return false;
        };
        match a {
            Action::SelectAll => {
                line.select_all();
                self.needs_redraw = true;
            }
            // Sin selección parcial: ⌘C copia solo con todo seleccionado.
            Action::Copy => {
                if line.is_all_selected() {
                    macos::clipboard_set(line.text());
                }
            }
            // En el renombre, varias líneas se unen con espacios, como al
            // escribirlas; en la barra de búsqueda se usa la primera.
            Action::Paste => {
                if let Some(clip) = macos::clipboard_get() {
                    self.text_field_insert(&clip);
                }
            }
            _ => return false,
        }
        true
    }

    /// Procesa la entrada simulada encolada por el IPC.
    pub(crate) fn run_pending_input(&mut self, el: &ActiveEventLoop) {
        for input in std::mem::take(&mut self.pending_input) {
            if self.settings.is_some() {
                if let PendingInput::Chord(c) = input {
                    self.settings_chord(c.mods, Some(&c.key), el);
                }
                continue;
            }
            if self.keyboard_captured() {
                if let PendingInput::Chord(c) = input {
                    let text = keys::chord_text(&c);
                    self.captured_input(c.mods, Some(&c.key), text.as_deref(), el);
                }
                continue;
            }
            match input {
                PendingInput::Chord(c) => {
                    if self.tab_edit.is_none() && self.find.is_some() {
                        let edit = EditKey::from_chord(&c);
                        self.find_chord(c.mods, Some(c.key), edit, el);
                    } else if self.text_field_active()
                        && let Some(k) = EditKey::from_chord(&c)
                    {
                        self.text_field_key(&k);
                    } else if let Some(a) = self.keymap.lookup_with_text(
                        c.mods,
                        &c.key,
                        keys::chord_text(&c).as_deref(),
                    ) {
                        self.action(a, el);
                    }
                }
                PendingInput::Text(t) => self.text_field_insert(&t),
            }
        }
    }

    /// Tecla con la barra de búsqueda abierta, del teclado o del IPC: ⌥⌘R
    /// alterna el modo regex; los atajos con ⌘ o ⌃ del keymap van primero
    /// (⌘End baja al final del pane y no mueve el caret); después, la edición;
    /// por último, el resto del keymap (p. ej. ⇧RePág desplaza el pane).
    fn find_chord(
        &mut self,
        mods: u8,
        key: Option<String>,
        edit: Option<EditKey>,
        el: &ActiveEventLoop,
    ) {
        if is_regex_toggle(mods, key.as_deref()) {
            self.toggle_find_regex();
            return;
        }
        let action = key.and_then(|k| self.keymap.lookup(mods, &k));
        let shortcut = mods & (keys::MOD_CMD | keys::MOD_CTRL) != 0;
        match (action, edit) {
            (Some(a), _) if shortcut => self.action(a, el),
            (_, Some(e)) => self.find_key(&e),
            (Some(a), None) => self.action(a, el),
            (None, None) => {}
        }
    }

    pub(crate) fn key(&mut self, event: KeyEvent, el: &ActiveEventLoop) {
        // Con el modal de configuración abierto, es el único destino del teclado.
        if self.settings.is_some() {
            if event.state == ElementState::Pressed {
                self.settings_chord(
                    keys::mods_bits(self.modifiers),
                    keys::chord_key(&event).as_deref(),
                    el,
                );
            }
            return;
        }
        if self.keyboard_captured() {
            if event.state == ElementState::Pressed {
                let text = keys::produced_text(&event);
                self.captured_input(
                    keys::mods_bits(self.modifiers),
                    keys::chord_key(&event).as_deref(),
                    text.as_deref(),
                    el,
                );
            }
            return;
        }
        // Con la barra de búsqueda abierta nada llega al pane.
        if self.tab_edit.is_none() && self.find.is_some() {
            if event.state == ElementState::Pressed {
                let mods = keys::mods_bits(self.modifiers);
                let edit = EditKey::from_key(&event, self.modifiers);
                self.find_chord(mods, keys::chord_key(&event), edit, el);
            }
            return;
        }
        if self.text_field_active() {
            if event.state == ElementState::Pressed
                && let Some(k) = EditKey::from_key(&event, self.modifiers)
            {
                self.text_field_key(&k);
            }
            return;
        }
        if event.state == ElementState::Pressed {
            let mods = keys::mods_bits(self.modifiers);
            if let Some(k) = keys::chord_key(&event)
                && let Some(a) =
                    self.keymap
                        .lookup_with_text(mods, &k, keys::produced_text(&event).as_deref())
            {
                self.action(a, el);
                return;
            }
            // Atajos traducidos según el agente del pane enfocado (p. ej. Ctrl+M en Claude).
            if let Some(k) = keys::chord_key(&event)
                && let Some(p) = self.session.focused_pane()
                && let Some(pu) = self.panes.get(&p)
                && let Some(agent) = pu.agent.as_ref().map(|a| a.kind.clone())
                && let Some(target) = self.agent_keys.lookup(&agent, mods, &k).cloned()
            {
                let mode = *pu.handle.term.lock().mode();
                if let Some(bytes) = keys::encode_chord(&target, mode) {
                    self.scroll_to_bottom(p);
                    self.write_input(p, bytes);
                }
                return;
            }
        }
        if self.preedit.is_some() {
            return;
        }
        let Some(p) = self.session.focused_pane() else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        let mode = *pu.handle.term.lock().mode();
        // Cmd+tecla sin atajo de Heavyweight: solo llega a la terminal si el programa
        // activó el protocolo kitty (que puede reportar Super); si no, se descarta.
        if self.modifiers.super_key() && !mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL) {
            return;
        }
        let opts = EncodeOpts {
            // winit ya decide qué Option es Alt (izquierda/derecha); si la tecla
            // llegó con Alt y la config lo permite, se trata como Meta.
            option_as_alt: self.config.option_as_alt != OptionAsAlt::None,
        };
        if let Some(bytes) = keys::encode(&event, self.modifiers, mode, opts) {
            if event.state == ElementState::Pressed {
                self.scroll_to_bottom(p);
                if let Some(pu) = self.panes.get_mut(&p) {
                    let mut t = pu.handle.term.lock();
                    if t.selection.is_some() {
                        t.selection = None;
                        drop(t);
                        pu.dirty = true;
                        self.needs_redraw = true;
                    }
                }
            }
            self.write_input(p, bytes);
        }
    }

    fn captured_input(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        el: &ActiveEventLoop,
    ) {
        if self.shortcuts.is_some() {
            self.shortcuts_input(mods, key, text, el);
        } else if self.nav.is_some() {
            self.nav_input(mods, key, text, el);
        }
    }

    pub(crate) fn send_focus_report(&mut self, focused: bool) {
        let Some(p) = self.session.focused_pane() else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        if pu
            .handle
            .term
            .lock()
            .mode()
            .contains(TermMode::FOCUS_IN_OUT)
        {
            self.reactor.write(
                p,
                if focused {
                    b"\x1b[I".to_vec()
                } else {
                    b"\x1b[O".to_vec()
                },
            );
        }
    }
}
