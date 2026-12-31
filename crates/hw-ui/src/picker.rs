use std::ops::Range;

use hw_core::Rect;
use hw_core::fuzzy::{FuzzyIndex, FuzzyQuery};
use winit::event_loop::ActiveEventLoop;

use crate::keys::{Action, MOD_CMD, MOD_CTRL};
use crate::line_edit::{EditKey, EditOutcome, LineEdit};
use crate::palette::{PaletteEntry, palette_index};
use crate::{App, macos};

pub(crate) const MAX_ROWS: usize = 200;
pub(crate) const VISIBLE_ROWS: usize = 12;
const MAX_QUERY_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PickerKey {
    Ignored,
    Redraw,
    Submit,
    Cancel,
    Copy(String),
}

pub(crate) enum PickerContent {
    Palette(Vec<PaletteEntry>),
}

pub(crate) struct Picker {
    pub list: PickerList,
    pub content: PickerContent,
    pub caret: Option<Rect>,
}

#[derive(Debug)]
pub(crate) struct PickerList {
    pub line: LineEdit,
    pub query: FuzzyQuery,
    pub rows: Vec<u32>,
    pub total: usize,
    pub selected: usize,
    pub top: usize,
    pub visible: usize,
    index: FuzzyIndex,
    first: Vec<u32>,
    matched: Option<Vec<u32>>,
    scroll_acc: f32,
}

impl PickerList {
    pub fn new(index: FuzzyIndex, first: Vec<u32>) -> Self {
        let mut list = Self {
            line: LineEdit::new("", MAX_QUERY_CHARS),
            query: FuzzyQuery::default(),
            rows: Vec::new(),
            total: 0,
            selected: 0,
            top: 0,
            visible: VISIBLE_ROWS,
            index,
            first,
            matched: None,
            scroll_acc: 0.0,
        };
        list.fill_empty();
        list
    }

    pub fn insert(&mut self, text: &str) -> bool {
        if !self.line.insert(text) {
            return false;
        }
        self.update_query();
        true
    }

    pub fn selected_item(&self) -> Option<u32> {
        self.rows.get(self.selected).copied()
    }

    pub fn select(&mut self, row: usize) -> bool {
        if row >= self.rows.len() || row == self.selected {
            return false;
        }
        self.selected = row;
        true
    }

    pub fn move_by(&mut self, delta: isize) -> bool {
        let len = self.rows.len();
        if len == 0 || delta == 0 {
            return false;
        }
        let next = match delta {
            1 => (self.selected + 1) % len,
            -1 => {
                if self.selected == 0 {
                    len - 1
                } else {
                    self.selected - 1
                }
            }
            _ => self.selected.saturating_add_signed(delta).min(len - 1),
        };
        let prev_selected = self.selected;
        let prev_top = self.top;
        self.selected = next;
        self.ensure_selected_visible();
        self.selected != prev_selected || self.top != prev_top
    }

    pub fn scroll_by(&mut self, rows: f32) -> bool {
        if !rows.is_finite() {
            return false;
        }
        let max_top = self.max_top();
        if max_top == 0 {
            self.scroll_acc = 0.0;
            return false;
        }
        self.scroll_acc += rows;
        let steps = self.scroll_acc.trunc() as isize;
        if steps == 0 {
            return false;
        }
        self.scroll_acc -= steps as f32;
        let next = self.top.saturating_add_signed(steps).min(max_top);
        if next == self.top {
            self.scroll_acc = 0.0;
            return false;
        }
        self.top = next;
        true
    }

    pub fn set_visible(&mut self, visible: usize) {
        let next = visible.max(1);
        let changed = next != self.visible;
        self.visible = next;
        self.top = self.top.min(self.max_top());
        if changed {
            self.ensure_selected_visible();
        }
    }

    pub fn window(&self) -> Range<usize> {
        let end = self.top.saturating_add(self.visible).min(self.rows.len());
        self.top..end
    }

    pub fn handle_key(&mut self, mods: u8, key: Option<&str>, text: Option<&str>) -> PickerKey {
        match (mods, key) {
            (0, Some("up")) | (MOD_CTRL, Some("p")) => {
                return if self.move_by(-1) {
                    PickerKey::Redraw
                } else {
                    PickerKey::Ignored
                };
            }
            (0, Some("down")) | (MOD_CTRL, Some("n")) => {
                return if self.move_by(1) {
                    PickerKey::Redraw
                } else {
                    PickerKey::Ignored
                };
            }
            (0, Some("pageup")) => {
                return if self.move_by(-(self.visible as isize)) {
                    PickerKey::Redraw
                } else {
                    PickerKey::Ignored
                };
            }
            (0, Some("pagedown")) => {
                return if self.move_by(self.visible as isize) {
                    PickerKey::Redraw
                } else {
                    PickerKey::Ignored
                };
            }
            (_, Some("tab")) => return PickerKey::Ignored,
            _ => {}
        }

        let Some(edit_key) = EditKey::from_parts(mods, key, text) else {
            return PickerKey::Ignored;
        };

        match self.line.apply(&edit_key) {
            EditOutcome::Submit { .. } => PickerKey::Submit,
            EditOutcome::Cancel => PickerKey::Cancel,
            EditOutcome::Cut(cut) => {
                self.update_query();
                if cut.is_empty() {
                    PickerKey::Redraw
                } else {
                    PickerKey::Copy(cut)
                }
            }
            EditOutcome::Changed => {
                self.update_query();
                PickerKey::Redraw
            }
            EditOutcome::Moved => PickerKey::Redraw,
            EditOutcome::Unchanged => PickerKey::Ignored,
        }
    }

    fn update_query(&mut self) {
        let next = FuzzyQuery::new(self.line.text());
        if next == self.query {
            return;
        }
        let narrow = next.narrows(&self.query);
        self.query = next;
        self.run_search(narrow);
    }

    fn run_search(&mut self, narrow: bool) {
        if self.query.is_empty() {
            self.fill_empty();
        } else {
            let within = if narrow {
                self.matched.as_deref()
            } else {
                None
            };
            let hits = self.index.search(&self.query, within, MAX_ROWS);
            self.total = hits.all.len();
            self.rows = hits.top;
            self.matched = Some(hits.all);
        }
        self.selected = 0;
        self.top = 0;
        self.scroll_acc = 0.0;
    }

    fn fill_empty(&mut self) {
        let len = self.index.len();
        self.total = len;
        self.matched = None;
        self.rows.clear();
        let cap = len.min(MAX_ROWS);
        self.rows.reserve(cap);
        for &item in &self.first {
            if self.rows.len() == MAX_ROWS {
                break;
            }
            if (item as usize) < len && !self.rows.contains(&item) {
                self.rows.push(item);
            }
        }
        let first_count = self.rows.len();
        for idx in 0..len as u32 {
            if self.rows.len() == MAX_ROWS {
                break;
            }
            if !self.rows[..first_count].contains(&idx) {
                self.rows.push(idx);
            }
        }
    }

    fn max_top(&self) -> usize {
        self.rows.len().saturating_sub(self.visible)
    }

    fn ensure_selected_visible(&mut self) {
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + self.visible {
            self.top = self.selected + 1 - self.visible;
        }
        self.top = self.top.min(self.max_top());
    }
}

impl App {
    pub(crate) fn open_palette(&mut self) {
        self.press = None;
        self.link_hover = None;
        self.preedit = None;
        let entries = self.palette_entries();
        let index = palette_index(&entries);
        self.picker = Some(Picker {
            list: PickerList::new(index, Vec::new()),
            content: PickerContent::Palette(entries),
            caret: None,
        });
        self.needs_redraw = true;
    }

    pub(crate) fn close_picker(&mut self) {
        if self.picker.take().is_some() {
            self.preedit = None;
            self.needs_redraw = true;
        }
    }

    pub(crate) fn picker_input(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        el: &ActiveEventLoop,
    ) {
        if let Some(k) = key
            && let Some(a) = self.keymap.lookup_with_text(mods, k, text)
        {
            match a {
                Action::Quit | Action::Palette => {
                    self.action(a, el);
                    return;
                }
                Action::Copy | Action::Paste | Action::SelectAll => {
                    self.text_field_action(a);
                    return;
                }
                _ => {}
            }
        }
        let is_cut = mods == MOD_CMD && key == Some("x");
        if self.preedit.is_some() && !is_cut {
            return;
        }
        let Some(picker) = &mut self.picker else {
            return;
        };
        match picker.list.handle_key(mods, key, text) {
            PickerKey::Redraw => {
                self.needs_redraw = true;
            }
            PickerKey::Copy(t) => {
                macos::clipboard_set(&t);
                self.needs_redraw = true;
            }
            PickerKey::Cancel => self.close_picker(),
            PickerKey::Submit => self.submit_picker(el),
            PickerKey::Ignored => {}
        }
    }

    pub(crate) fn submit_picker(&mut self, el: &ActiveEventLoop) {
        let target = self.picker.as_ref().and_then(|picker| {
            let idx = picker.list.selected_item()? as usize;
            match &picker.content {
                PickerContent::Palette(entries) => entries.get(idx).map(|e| e.target.clone()),
            }
        });
        let Some(target) = target else {
            return;
        };
        self.close_picker();
        self.run_palette_target(target, el);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{MOD_CMD, MOD_SHIFT};

    fn indice_de_rutas(rutas: &[&str]) -> FuzzyIndex {
        let mut index = FuzzyIndex::default();
        for ruta in rutas {
            index.push_path(ruta);
        }
        index
    }

    fn indice_numerado(cantidad: usize) -> FuzzyIndex {
        let mut index = FuzzyIndex::with_capacity(cantidad, cantidad * 10);
        for i in 0..cantidad {
            index.push_label(&format!("elemento_{i:03}"));
        }
        index
    }

    fn escribir(lista: &mut PickerList, texto: &str) {
        for c in texto.chars() {
            let s = c.to_string();
            let clave = if c == ' ' { "space" } else { s.as_str() };
            lista.handle_key(0, Some(clave), Some(s.as_str()));
        }
    }

    #[test]
    fn consulta_vacia_sin_y_con_first() {
        let sin_first = PickerList::new(indice_numerado(250), Vec::new());
        assert_eq!(sin_first.total, 250);
        assert_eq!(sin_first.rows.len(), MAX_ROWS);
        assert_eq!(sin_first.rows[0], 0);
        assert_eq!(sin_first.rows[MAX_ROWS - 1], (MAX_ROWS - 1) as u32);
        assert_eq!(sin_first.selected_item(), Some(0));
        assert_eq!(sin_first.window(), 0..VISIBLE_ROWS);

        let con_first = PickerList::new(indice_numerado(250), vec![240, 2, 240, 999, 5]);
        assert_eq!(con_first.total, 250);
        assert_eq!(con_first.rows.len(), MAX_ROWS);
        assert_eq!(&con_first.rows[..6], &[240, 2, 5, 0, 1, 3]);
        assert_eq!(con_first.selected_item(), Some(240));
    }

    #[test]
    fn escribir_filtra_y_vuelve_la_seleccion_arriba() {
        let rutas = [
            "crates/hw-ui/src/app.rs",
            "crates/hw-ui/src/keys.rs",
            "crates/hw-core/src/fuzzy.rs",
            "crates/hw-ui/src/line_edit.rs",
        ];
        let mut lista = PickerList::new(indice_de_rutas(&rutas), Vec::new());
        assert!(lista.move_by(1));
        assert!(lista.move_by(1));
        assert_eq!(lista.selected, 2);

        assert_eq!(lista.handle_key(0, Some("k"), Some("k")), PickerKey::Redraw);
        assert_eq!(lista.selected, 0);
        assert_eq!(lista.top, 0);
        assert_eq!(lista.rows, vec![1]);
        assert_eq!(lista.total, 1);
        assert_eq!(lista.selected_item(), Some(1));
    }

    #[test]
    fn filtrar_de_a_una_letra_da_lo_mismo_que_todo_de_una_vez() {
        let rutas = [
            "crates/hw-ui/src/keys.rs",
            "crates/hw-core/src/keybind.rs",
            "crates/hw-core/src/fuzzy.rs",
            "crates/hw-ui/src/hotkey.rs",
            "docs/keep.md",
            "crates/hw-ui/src/picker.rs",
        ];
        let mut paso_a_paso = PickerList::new(indice_de_rutas(&rutas), Vec::new());
        escribir(&mut paso_a_paso, "ui key");

        let mut de_una_vez = PickerList::new(indice_de_rutas(&rutas), Vec::new());
        assert!(de_una_vez.insert("ui key"));

        assert_eq!(paso_a_paso.rows, de_una_vez.rows);
        assert_eq!(paso_a_paso.total, de_una_vez.total);
        assert_eq!(paso_a_paso.query, de_una_vez.query);
    }

    #[test]
    fn borrar_letras_recupera_resultados() {
        let rutas = ["src/alpha.rs", "src/alpine.rs", "src/beta.rs"];
        let mut lista = PickerList::new(indice_de_rutas(&rutas), Vec::new());
        escribir(&mut lista, "alpha");
        assert_eq!(lista.rows, vec![0]);
        assert_eq!(lista.total, 1);

        assert_eq!(
            lista.handle_key(0, Some("backspace"), None),
            PickerKey::Redraw
        );
        assert_eq!(
            lista.handle_key(0, Some("backspace"), None),
            PickerKey::Redraw
        );
        assert_eq!(lista.total, 2);
        assert_eq!(lista.rows, vec![0, 1]);

        for _ in 0..3 {
            lista.handle_key(0, Some("backspace"), None);
        }
        assert!(lista.query.is_empty());
        assert_eq!(lista.total, 3);
        assert_eq!(lista.rows, vec![0, 1, 2]);
    }

    #[test]
    fn un_espacio_al_final_no_mueve_la_seleccion() {
        let rutas = [
            "crates/hw-ui/src/keys.rs",
            "crates/hw-core/src/keybind.rs",
            "crates/hw-ui/src/hotkey.rs",
        ];
        let mut lista = PickerList::new(indice_de_rutas(&rutas), Vec::new());
        escribir(&mut lista, "key");
        assert!(lista.move_by(1));
        assert_eq!(lista.selected, 1);
        let filas_antes = lista.rows.clone();

        assert_eq!(
            lista.handle_key(0, Some("space"), Some(" ")),
            PickerKey::Redraw
        );
        assert_eq!(lista.selected, 1);
        assert_eq!(lista.rows, filas_antes);
    }

    #[test]
    fn vuelta_en_los_extremos_y_pagina_se_queda_en_ellos() {
        let mut lista = PickerList::new(indice_numerado(10), Vec::new());
        lista.set_visible(4);

        assert!(lista.move_by(-1));
        assert_eq!(lista.selected, 9);
        assert_eq!(lista.window(), 6..10);

        assert!(lista.move_by(1));
        assert_eq!(lista.selected, 0);
        assert_eq!(lista.window(), 0..4);

        assert_eq!(
            lista.handle_key(0, Some("pagedown"), None),
            PickerKey::Redraw
        );
        assert_eq!(lista.selected, 4);
        assert_eq!(
            lista.handle_key(0, Some("pagedown"), None),
            PickerKey::Redraw
        );
        assert_eq!(lista.selected, 8);
        assert_eq!(
            lista.handle_key(0, Some("pagedown"), None),
            PickerKey::Redraw
        );
        assert_eq!(lista.selected, 9);
        assert_eq!(
            lista.handle_key(0, Some("pagedown"), None),
            PickerKey::Ignored
        );
        assert_eq!(lista.selected, 9);

        assert_eq!(lista.handle_key(0, Some("pageup"), None), PickerKey::Redraw);
        assert_eq!(lista.selected, 5);
        assert_eq!(lista.handle_key(0, Some("pageup"), None), PickerKey::Redraw);
        assert_eq!(lista.selected, 1);
        assert_eq!(lista.handle_key(0, Some("pageup"), None), PickerKey::Redraw);
        assert_eq!(lista.selected, 0);
        assert_eq!(
            lista.handle_key(0, Some("pageup"), None),
            PickerKey::Ignored
        );
        assert_eq!(lista.selected, 0);
    }

    #[test]
    fn top_sigue_a_la_seleccion() {
        let mut lista = PickerList::new(indice_numerado(10), Vec::new());
        lista.set_visible(3);
        assert_eq!(lista.top, 0);
        assert_eq!(lista.window(), 0..3);

        lista.move_by(1);
        lista.move_by(1);
        assert_eq!(lista.selected, 2);
        assert_eq!(lista.top, 0);

        lista.move_by(1);
        assert_eq!(lista.selected, 3);
        assert_eq!(lista.top, 1);
        assert_eq!(lista.window(), 1..4);

        lista.move_by(-1);
        lista.move_by(-1);
        assert_eq!(lista.selected, 1);
        assert_eq!(lista.top, 1);

        lista.move_by(-1);
        assert_eq!(lista.selected, 0);
        assert_eq!(lista.top, 0);
        assert_eq!(lista.window(), 0..3);
    }

    #[test]
    fn rueda_no_cambia_seleccion_y_respeta_limites() {
        let mut lista = PickerList::new(indice_numerado(10), Vec::new());
        lista.set_visible(4);
        assert!(lista.select(2));
        assert!(!lista.select(2));
        assert!(!lista.select(10));

        assert!(!lista.scroll_by(0.4));
        assert_eq!(lista.top, 0);
        assert!(lista.scroll_by(0.7));
        assert_eq!(lista.top, 1);
        assert_eq!(lista.selected, 2);

        assert!(lista.scroll_by(10.0));
        assert_eq!(lista.top, 6);
        assert_eq!(lista.window(), 6..10);
        assert_eq!(lista.selected, 2);
        assert!(!lista.scroll_by(1.0));

        lista.set_visible(4);
        assert_eq!(lista.top, 6);

        assert!(lista.scroll_by(-20.0));
        assert_eq!(lista.top, 0);
        assert!(!lista.scroll_by(-1.0));
        assert_eq!(lista.selected, 2);
    }

    #[test]
    fn teclas_especiales_enter_esc_ctrl_np_tab_y_cmd_x() {
        let mut lista = PickerList::new(
            indice_de_rutas(&["src/alfa.rs", "src/beta.rs", "src/gama.rs"]),
            Vec::new(),
        );

        assert_eq!(
            lista.handle_key(MOD_CTRL, Some("n"), None),
            PickerKey::Redraw
        );
        assert_eq!(lista.selected, 1);
        assert_eq!(
            lista.handle_key(MOD_CTRL, Some("p"), None),
            PickerKey::Redraw
        );
        assert_eq!(lista.selected, 0);
        assert_eq!(
            lista.handle_key(MOD_SHIFT, Some("down"), None),
            PickerKey::Ignored
        );
        assert_eq!(lista.selected, 0);

        assert_eq!(
            lista.handle_key(0, Some("tab"), Some("\t")),
            PickerKey::Ignored
        );
        assert_eq!(lista.line.text(), "");

        assert_eq!(lista.handle_key(0, Some("enter"), None), PickerKey::Submit);
        assert_eq!(lista.handle_key(0, Some("escape"), None), PickerKey::Cancel);

        escribir(&mut lista, "beta");
        assert_eq!(lista.rows, vec![1]);
        assert_eq!(
            lista.handle_key(MOD_CMD, Some("x"), None),
            PickerKey::Copy("beta".into())
        );
        assert_eq!(lista.line.text(), "");
        assert_eq!(lista.rows, vec![0, 1, 2]);
        assert_eq!(
            lista.handle_key(MOD_CMD, Some("x"), None),
            PickerKey::Redraw
        );
    }

    #[test]
    fn sin_resultados_no_hay_elemento_elegido() {
        let mut lista =
            PickerList::new(indice_de_rutas(&["src/alfa.rs", "src/beta.rs"]), Vec::new());
        escribir(&mut lista, "zzzz");

        assert!(lista.rows.is_empty());
        assert_eq!(lista.total, 0);
        assert_eq!(lista.selected_item(), None);
        assert_eq!(lista.window(), 0..0);
        assert!(!lista.move_by(1));
        assert!(!lista.move_by(-1));
        assert_eq!(lista.handle_key(0, Some("down"), None), PickerKey::Ignored);
        assert_eq!(lista.handle_key(0, Some("up"), None), PickerKey::Ignored);
    }
}
