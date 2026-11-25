//! Edición en línea del nombre de un tab.

use vord_core::TabId;
use winit::event::{ElementState, KeyEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};

use crate::{App, keys, macos};

pub(crate) const MAX_TAB_NAME_CHARS: usize = 120;

#[derive(Debug, Clone)]
pub struct TabEdit {
    pub workspace: usize,
    pub tab_id: TabId,
    pub text: String,
    /// Posición del cursor en bytes (siempre en frontera UTF-8).
    pub cursor: usize,
    /// Tras abrir la edición o Cmd+A, escribir reemplaza todo el texto.
    pub selected_all: bool,
}

impl TabEdit {
    fn new(workspace: usize, tab_id: TabId, initial: String) -> Self {
        let cursor = initial.len();
        Self {
            workspace,
            tab_id,
            text: initial,
            cursor,
            selected_all: true,
        }
    }

    pub(crate) fn insert(&mut self, s: &str) {
        let clean: String = s
            .chars()
            .map(|c| {
                if c == '\n' || c == '\r' || c == '\t' {
                    ' '
                } else {
                    c
                }
            })
            .filter(|c| !c.is_control())
            .collect();
        if clean.is_empty() {
            return;
        }
        if self.selected_all {
            self.text.clear();
            self.cursor = 0;
            self.selected_all = false;
        }
        let avail = MAX_TAB_NAME_CHARS.saturating_sub(self.text.chars().count());
        if avail == 0 {
            return;
        }
        let to_add: String = clean.chars().take(avail).collect();
        self.text.insert_str(self.cursor, &to_add);
        self.cursor += to_add.len();
    }

    fn backspace(&mut self, word: bool, to_start: bool) {
        if self.selected_all {
            self.text.clear();
            self.cursor = 0;
            self.selected_all = false;
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let target = if to_start {
            0
        } else if word {
            let mut i = self.cursor;
            while i > 0 {
                let p = prev_boundary(&self.text, i);
                if self.text[p..i].chars().all(char::is_whitespace) {
                    i = p;
                } else {
                    break;
                }
            }
            while i > 0 {
                let p = prev_boundary(&self.text, i);
                if !self.text[p..i].chars().all(char::is_whitespace) {
                    i = p;
                } else {
                    break;
                }
            }
            i
        } else {
            prev_boundary(&self.text, self.cursor)
        };
        self.text.drain(target..self.cursor);
        self.cursor = target;
    }

    fn delete_forward(&mut self) {
        if self.selected_all {
            self.text.clear();
            self.cursor = 0;
            self.selected_all = false;
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        let next = next_boundary(&self.text, self.cursor);
        self.text.drain(self.cursor..next);
    }

    fn move_left(&mut self, to_start: bool) {
        self.selected_all = false;
        self.cursor = if to_start {
            0
        } else {
            prev_boundary(&self.text, self.cursor)
        };
    }

    fn move_right(&mut self, to_end: bool) {
        self.selected_all = false;
        self.cursor = if to_end {
            self.text.len()
        } else {
            next_boundary(&self.text, self.cursor)
        };
    }
}

fn prev_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    if idx == 0 {
        return 0;
    }
    idx -= 1;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn next_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    if idx >= s.len() {
        return s.len();
    }
    idx += 1;
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

impl App {
    pub(crate) fn prune_tab_edit(&mut self) {
        let valid = self.tab_edit.as_ref().is_some_and(|e| {
            self.session
                .workspaces
                .get(e.workspace)
                .is_some_and(|w| w.tabs.iter().any(|t| t.id == e.tab_id))
        });
        if !valid {
            self.tab_edit = None;
        }
    }

    pub(crate) fn start_tab_rename(&mut self, ws_idx: usize, tab_idx: usize) {
        if self.tab_edit.is_some() {
            self.commit_tab_edit();
        }
        let Some(ws) = self.session.workspaces.get(ws_idx) else {
            return;
        };
        let Some(tab) = ws.tabs.get(tab_idx) else {
            return;
        };
        let initial = tab
            .name
            .clone()
            .unwrap_or_else(|| self.tab_label_for(tab, Some(&ws.name)));
        let tab_id = tab.id;
        if let Some(ws_mut) = self.session.workspaces.get_mut(ws_idx) {
            ws_mut.active_tab = tab_idx;
        }
        self.tab_edit = Some(TabEdit::new(ws_idx, tab_id, initial));
        self.preedit = None;
        self.needs_redraw = true;
    }

    pub(crate) fn start_tab_rename_active(&mut self) {
        let ws_idx = self.session.active;
        if let Some(ws) = self.session.workspaces.get(ws_idx)
            && ws.active_tab < ws.tabs.len()
        {
            self.start_tab_rename(ws_idx, ws.active_tab);
        }
    }

    pub(crate) fn commit_tab_edit(&mut self) {
        let Some(edit) = self.tab_edit.take() else {
            return;
        };
        self.preedit = None;
        let trimmed = edit.text.trim();
        let next = (!trimmed.is_empty()).then(|| trimmed.to_string());
        if let Some(ws) = self.session.workspaces.get_mut(edit.workspace)
            && let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == edit.tab_id)
            && tab.name != next
        {
            tab.name = next;
            self.schedule_save();
        }
        self.needs_redraw = true;
    }

    fn cancel_tab_edit(&mut self) {
        if self.tab_edit.take().is_some() {
            self.preedit = None;
            self.needs_redraw = true;
        }
    }

    pub(crate) fn edit_tab_key(&mut self, event: KeyEvent, el: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        let mods = self.modifiers;
        if mods.super_key()
            && !mods.control_key()
            && !mods.alt_key()
            && let Some(k) = keys::chord_key(&event)
        {
            match k.as_str() {
                "q" => {
                    self.commit_tab_edit();
                    self.quit(el);
                    return;
                }
                "a" => {
                    if let Some(edit) = &mut self.tab_edit {
                        edit.selected_all = true;
                        edit.cursor = edit.text.len();
                        self.needs_redraw = true;
                    }
                    return;
                }
                "c" => {
                    if let Some(edit) = &self.tab_edit {
                        macos::clipboard_set(&edit.text);
                    }
                    return;
                }
                "x" => {
                    if let Some(edit) = &mut self.tab_edit {
                        macos::clipboard_set(&edit.text);
                        edit.text.clear();
                        edit.cursor = 0;
                        edit.selected_all = false;
                        self.needs_redraw = true;
                    }
                    return;
                }
                "v" => {
                    if let Some(clip) = macos::clipboard_get()
                        && let Some(edit) = &mut self.tab_edit
                    {
                        edit.insert(&clip);
                        self.needs_redraw = true;
                    }
                    return;
                }
                _ => {}
            }
        }
        if self.preedit.is_some() {
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => self.commit_tab_edit(),
            Key::Named(NamedKey::Escape) => self.cancel_tab_edit(),
            Key::Named(NamedKey::Backspace) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.backspace(mods.alt_key(), mods.super_key());
                    self.needs_redraw = true;
                }
            }
            Key::Named(NamedKey::Delete) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.delete_forward();
                    self.needs_redraw = true;
                }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.move_left(mods.super_key());
                    self.needs_redraw = true;
                }
            }
            Key::Named(NamedKey::ArrowRight) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.move_right(mods.super_key());
                    self.needs_redraw = true;
                }
            }
            Key::Named(NamedKey::Home) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.move_left(true);
                    self.needs_redraw = true;
                }
            }
            Key::Named(NamedKey::End) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.move_right(true);
                    self.needs_redraw = true;
                }
            }
            _ => {
                if !mods.super_key()
                    && !mods.control_key()
                    && let Some(text) = &event.text
                    && let Some(edit) = &mut self.tab_edit
                {
                    edit.insert(text);
                    self.needs_redraw = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_edit_utf8_and_selection() {
        let mut e = TabEdit::new(0, TabId(1), "Claude".into());
        assert!(e.selected_all);
        // Escribir con todo seleccionado reemplaza el contenido.
        e.insert("Diseño UI");
        assert_eq!(e.text, "Diseño UI");
        assert!(!e.selected_all);
        // Mover izquierda por caracteres multibyte ("ñ").
        e.move_left(false);
        e.move_left(false);
        e.move_left(false);
        e.backspace(false, false); // borra 'o'
        e.insert("ó");
        assert_eq!(e.text, "Diseñó UI");
        // Option+Backspace borra palabra.
        e.move_right(true);
        e.backspace(true, false);
        assert_eq!(e.text, "Diseñó ");
        // Saltos de línea pegados se aplanan a espacio.
        e.insert("v2\nfinal");
        assert_eq!(e.text, "Diseñó v2 final");
    }
}
