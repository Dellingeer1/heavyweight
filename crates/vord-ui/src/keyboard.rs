//! Teclado: atajos, campos de texto, envío de teclas al pane, entrada
//! simulada por IPC y reporte de foco.

use alacritty_terminal::term::TermMode;
use vord_core::config::OptionAsAlt;
use winit::event::{ElementState, KeyEvent};
use winit::event_loop::ActiveEventLoop;

use crate::keys::{Action, Chord, EncodeOpts};
use crate::line_edit::EditKey;
use crate::{App, keys, macos};

/// Entrada simulada por el IPC (`vord key`, `vord type`), en orden. Se procesa
/// en el hilo de la UI tras atender el socket, por el mismo camino que el
/// teclado real salvo que nunca llega al pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingInput {
    /// Acorde: al campo de texto si hay uno y es una tecla de edición; si no,
    /// al keymap. Sin campo ni atajo, se ignora.
    Chord(Chord),
    /// Texto para el campo de texto activo; sin campo, se ignora.
    Text(String),
}

impl App {
    /// Hay un campo de texto con el foco del teclado (hoy, el renombre de un
    /// tab). Mientras tanto ninguna tecla llega al pane.
    pub(crate) fn text_field_active(&self) -> bool {
        self.tab_edit.is_some()
    }

    /// Tecla de edición para el campo de texto activo.
    pub(crate) fn text_field_key(&mut self, key: &EditKey) {
        if self.tab_edit.is_some() {
            self.tab_edit_key(key);
        }
    }

    /// Texto (IME, pegado o `vord type`) para el campo de texto activo.
    pub(crate) fn text_field_insert(&mut self, text: &str) {
        if let Some(edit) = &mut self.tab_edit
            && edit.line.insert(text)
        {
            self.needs_redraw = true;
        }
    }

    /// Copiar, pegar y seleccionar todo con un campo de texto activo: van al
    /// campo y no al pane. Devuelve `false` si la acción no es para el campo.
    pub(crate) fn text_field_action(&mut self, a: Action) -> bool {
        let Some(edit) = &mut self.tab_edit else {
            return false;
        };
        match a {
            Action::SelectAll => {
                edit.line.select_all();
                self.needs_redraw = true;
            }
            // Sin selección parcial: ⌘C copia solo con todo seleccionado.
            Action::Copy => {
                if edit.line.is_all_selected() {
                    macos::clipboard_set(edit.line.text());
                }
            }
            // Varias líneas se unen con espacios, como al escribirlas.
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
            match input {
                PendingInput::Chord(c) => {
                    if self.text_field_active()
                        && let Some(k) = EditKey::from_chord(&c)
                    {
                        self.text_field_key(&k);
                    } else if let Some(a) = self.keymap.lookup(c.mods, &c.key) {
                        self.action(a, el);
                    }
                }
                PendingInput::Text(t) => self.text_field_insert(&t),
            }
        }
    }

    pub(crate) fn key(&mut self, event: KeyEvent, el: &ActiveEventLoop) {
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
                && let Some(a) = self.keymap.lookup(mods, &k)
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
        // Cmd+tecla sin atajo de Vord: solo llega a la terminal si el programa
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
