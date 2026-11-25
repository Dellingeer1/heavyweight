//! Teclado: atajos, envío de teclas al pane y reporte de foco.

use alacritty_terminal::term::TermMode;
use vord_core::config::OptionAsAlt;
use winit::event::{ElementState, KeyEvent};
use winit::event_loop::ActiveEventLoop;

use crate::keys::EncodeOpts;
use crate::{App, keys};

impl App {
    pub(crate) fn key(&mut self, event: KeyEvent, el: &ActiveEventLoop) {
        if self.tab_edit.is_some() {
            self.edit_tab_key(event, el);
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
