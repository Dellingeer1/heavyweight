//! Edición en línea del nombre de un tab (sobre `LineEdit`).

use vord_core::TabId;

use crate::line_edit::{EditKey, EditOutcome, LineEdit};
use crate::{App, macos};

pub(crate) const MAX_TAB_NAME_CHARS: usize = 120;

#[derive(Debug, Clone)]
pub struct TabEdit {
    pub workspace: usize,
    pub tab_id: TabId,
    /// Al abrir la edición todo queda seleccionado: escribir lo reemplaza.
    pub line: LineEdit,
}

impl TabEdit {
    fn new(workspace: usize, tab_id: TabId, initial: &str) -> Self {
        Self {
            workspace,
            tab_id,
            line: LineEdit::new(initial, MAX_TAB_NAME_CHARS),
        }
    }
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
        self.tab_edit = Some(TabEdit::new(ws_idx, tab_id, &initial));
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
        let trimmed = edit.line.text().trim();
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

    /// Tecla de edición para el renombre activo. Con una composición del IME
    /// en curso solo se atiende ⌘X: las demás teclas son del IME.
    pub(crate) fn tab_edit_key(&mut self, key: &EditKey) {
        if self.preedit.is_some() && *key != EditKey::Cut {
            return;
        }
        let Some(edit) = &mut self.tab_edit else {
            return;
        };
        match edit.line.apply(key) {
            EditOutcome::Submit { .. } => self.commit_tab_edit(),
            EditOutcome::Cancel => self.cancel_tab_edit(),
            EditOutcome::Cut(text) => {
                macos::clipboard_set(&text);
                self.needs_redraw = true;
            }
            EditOutcome::Changed | EditOutcome::Moved => self.needs_redraw = true,
            EditOutcome::Unchanged => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_selects_all() {
        let e = TabEdit::new(0, TabId(1), "Claude");
        assert!(e.line.is_all_selected());
        assert_eq!(e.line.text(), "Claude");
        assert_eq!(e.line.cursor(), "Claude".len());
    }
}
