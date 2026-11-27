//! Barra de búsqueda (⌘F): estado y métodos de `App` para abrirla, cerrarla,
//! editar la consulta y correr la pasada de escritura.
//!
//! Hay una sola barra, ligada al pane enfocado; se cierra con Esc, al cambiar
//! el pane enfocado o si el pane muere. Al reabrirla se recuerdan la última
//! consulta y el modo regex. La búsqueda corre solo al abrirla, al escribir o
//! al alternar el modo regex: sin timers ni debounce, y nada en reposo. Cada
//! pasada corre en el hilo de la UI bajo el lock del `Term` con un presupuesto
//! de celdas (ver `find.rs`).

use std::time::Instant;

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Line, Point};
use alacritty_terminal::term::search::Match;
use vord_core::{PaneId, Rect};

use crate::find::{self, COUNT_CAP, Compiled, MAX_QUERY_CHARS, SCAN_BUDGET_CELLS, Span};
use crate::keys::{MOD_ALT, MOD_CMD};
use crate::line_edit::{EditKey, EditOutcome, LineEdit};
use crate::{App, macos};

/// Estado de la búsqueda, como lo muestra la barra (y `vord stats`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindState {
    /// Consulta vacía.
    Empty,
    /// Hay una coincidencia actual.
    Ok,
    /// Se recorrió todo y no hay coincidencias.
    None,
    /// Regex inválida.
    Invalid,
    /// El DFA de vendor se rindió.
    TooComplex,
    /// Se agotó el presupuesto antes de encontrar una coincidencia por encima
    /// de la vista.
    Partial,
}

impl FindState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Ok => "ok",
            Self::None => "none",
            Self::Invalid => "invalid",
            Self::TooComplex => "too_complex",
            Self::Partial => "partial",
        }
    }
}

/// Lo que se recuerda al cerrar la barra, para la próxima vez.
#[derive(Debug, Clone, Default)]
pub struct FindMemory {
    pub query: String,
    pub regex: bool,
}

pub struct FindBar {
    pub pane: PaneId,
    /// Al abrir (o con ⌘F) todo queda seleccionado: escribir lo reemplaza.
    pub line: LineEdit,
    pub regex: bool,
    query: Compiled,
    pub state: FindState,
    /// Coincidencia actual.
    pub focus: Option<Match>,
    /// Posición de la actual desde abajo (1 = la más reciente).
    pub index: Option<usize>,
    pub total: usize,
    pub exact: bool,
    /// Tramos visibles a resaltar; se recalculan tras cada pasada y cada vez
    /// que se reconstruye el caché del pane (`term_view::update`).
    pub spans: Vec<Span>,
    /// Caret del último frame (px), para ubicar la ventana del IME.
    pub caret: Option<Rect>,
}

impl FindBar {
    fn new(pane: PaneId, memory: &FindMemory) -> Self {
        Self {
            pane,
            line: LineEdit::new(&memory.query, MAX_QUERY_CHARS),
            regex: memory.regex,
            query: Compiled::Empty,
            state: FindState::Empty,
            focus: None,
            index: None,
            total: 0,
            exact: true,
            spans: Vec::new(),
            caret: None,
        }
    }

    fn reset_results(&mut self) {
        self.focus = None;
        self.index = None;
        self.total = 0;
        self.exact = true;
        self.spans.clear();
    }

    /// Recalcula los tramos visibles (bajo el lock del `Term`, que tiene el
    /// caller). Si el DFA se rinde, la búsqueda queda en "Regex muy compleja".
    pub(crate) fn refresh_spans<T>(&mut self, term: &alacritty_terminal::Term<T>) {
        let Compiled::Ok(q) = &mut self.query else {
            self.spans.clear();
            return;
        };
        if self.state == FindState::TooComplex {
            self.spans.clear();
            return;
        }
        match find::visible(term, q, self.focus.as_ref()) {
            Ok(spans) => self.spans = spans,
            Err(find::TooComplex) => {
                self.state = FindState::TooComplex;
                self.reset_results();
            }
        }
    }
}

/// La barra se cierra si su pane ya no es el enfocado o si murió.
pub(crate) fn should_close(bar_pane: PaneId, focused: Option<PaneId>, alive: bool) -> bool {
    !alive || focused != Some(bar_pane)
}

/// Pegar varias líneas en la barra usa solo la primera.
pub(crate) fn first_line(text: &str) -> &str {
    text.split(['\n', '\r']).next().unwrap_or("")
}

/// ⌥⌘R: alterna el modo regex con la barra abierta (antes de convertir la
/// tecla en `EditKey`, que no conoce las teclas con ⌘).
pub(crate) fn is_regex_toggle(mods: u8, key: Option<&str>) -> bool {
    mods == MOD_ALT | MOD_CMD && key == Some("r")
}

/// Texto de estado de la barra: "k/N" (con "+" si el total no es exacto,
/// p. ej. "1/999+"), "Sin resultados", "Regex inválida" o "Regex muy
/// compleja". Vacío sin consulta.
pub(crate) fn status_text(
    state: FindState,
    index: Option<usize>,
    total: usize,
    exact: bool,
) -> String {
    match state {
        FindState::Empty => String::new(),
        FindState::Invalid => "Regex inválida".into(),
        FindState::TooComplex => "Regex muy compleja".into(),
        // T4 cambia `Partial` por "↩ busca más atrás".
        FindState::None | FindState::Partial => "Sin resultados".into(),
        FindState::Ok => {
            let total = if exact {
                total.to_string()
            } else {
                format!("{total}+")
            };
            match index {
                Some(i) => format!("{i}/{total}"),
                None => total,
            }
        }
    }
}

impl App {
    /// ⌘F: abre la barra en el pane enfocado, o vuelve a seleccionar su texto
    /// si ya estaba abierta. Al abrirla con una consulta recordada, busca.
    pub(crate) fn open_find(&mut self) {
        let Some(p) = self.session.focused_pane() else {
            return;
        };
        if !self.panes.contains_key(&p) {
            return;
        }
        if let Some(bar) = &mut self.find
            && bar.pane == p
        {
            bar.line.select_all();
            self.needs_redraw = true;
            return;
        }
        self.close_find();
        self.find = Some(FindBar::new(p, &self.find_memory));
        self.preedit = None;
        self.run_find();
    }

    /// Cierra la barra y recuerda la consulta y el modo regex.
    pub(crate) fn close_find(&mut self) {
        let Some(bar) = self.find.take() else {
            return;
        };
        self.find_memory = FindMemory {
            query: bar.line.text().to_string(),
            regex: bar.regex,
        };
        if self.tab_edit.is_none() {
            self.preedit = None;
        }
        self.needs_redraw = true;
    }

    /// Cierra la barra si su pane dejó de estar enfocado o murió.
    pub(crate) fn prune_find(&mut self) {
        if let Some(bar) = &self.find
            && should_close(
                bar.pane,
                self.session.focused_pane(),
                self.panes.contains_key(&bar.pane),
            )
        {
            self.close_find();
        }
    }

    /// Tecla de edición para la barra. Con una composición del IME en curso
    /// solo se atiende ⌘X: las demás teclas son del IME.
    pub(crate) fn find_key(&mut self, key: &EditKey) {
        if self.preedit.is_some() && *key != EditKey::Cut {
            return;
        }
        let Some(bar) = &mut self.find else {
            return;
        };
        match bar.line.apply(key) {
            EditOutcome::Changed => self.run_find(),
            EditOutcome::Moved => self.needs_redraw = true,
            // La navegación con ↩/⇧↩ es de T4.
            EditOutcome::Submit { .. } | EditOutcome::Unchanged => {}
            EditOutcome::Cancel => self.close_find(),
            EditOutcome::Cut(text) => {
                macos::clipboard_set(&text);
                self.run_find();
            }
        }
    }

    /// Texto (IME, pegado o `vord type`) para la barra: solo la primera línea.
    pub(crate) fn find_insert(&mut self, text: &str) {
        if let Some(bar) = &mut self.find
            && bar.line.insert(first_line(text))
        {
            self.run_find();
        }
    }

    /// ⌥⌘R o el botón ".*".
    pub(crate) fn toggle_find_regex(&mut self) {
        if let Some(bar) = &mut self.find {
            bar.regex = !bar.regex;
            self.run_find();
        }
    }

    /// Pasada de escritura: compila la consulta, cuenta de abajo hacia arriba
    /// con el origen al final de la vista actual, elige la actual, desplaza la
    /// vista si no se ve (o queda bajo la barra) y recalcula los tramos
    /// visibles. Escribir en la barra no reconstruye filas del caché: solo
    /// cambian los rects del resaltado, salvo que haya que desplazar la vista.
    pub(crate) fn run_find(&mut self) {
        self.needs_redraw = true;
        let Some(pane) = self.find.as_ref().map(|b| b.pane) else {
            return;
        };
        let covered = self.find_bar_cells(pane);
        let Some(bar) = &mut self.find else {
            return;
        };
        bar.reset_results();
        bar.query = find::compile(bar.line.text(), bar.regex);
        bar.state = match bar.query {
            Compiled::Empty => FindState::Empty,
            Compiled::Invalid => FindState::Invalid,
            Compiled::Ok(_) => FindState::Ok,
        };
        let Compiled::Ok(q) = &mut bar.query else {
            return;
        };
        let Some(pu) = self.panes.get_mut(&pane) else {
            return;
        };
        let t0 = Instant::now();
        let mut term = pu.handle.term.lock();
        let lines = term.screen_lines();
        let offset = term.grid().display_offset();
        let origin = Point::new(Line(lines as i32 - 1 - offset as i32), term.last_column());
        let mut cells = 0;
        let mut scrolled = false;
        match find::scan_from_bottom(&term, q, origin, SCAN_BUDGET_CELLS, COUNT_CAP) {
            Err(find::TooComplex) => bar.state = FindState::TooComplex,
            Ok(scan) => {
                cells = scan.cells;
                bar.total = scan.total;
                bar.exact = scan.exact;
                bar.index = scan.index;
                bar.state = if scan.focus.is_some() {
                    FindState::Ok
                } else if scan.exact {
                    FindState::None
                } else {
                    FindState::Partial
                };
                if let (Some(m), Some((rows, col))) = (&scan.focus, covered) {
                    let history = term.grid().history_size();
                    let target = find::reveal_offset(m, offset, lines, history, rows, col);
                    if target != offset {
                        term.scroll_display(Scroll::Delta(target as i32 - offset as i32));
                        scrolled = true;
                    }
                }
                bar.focus = scan.focus;
            }
        }
        bar.refresh_spans(&term);
        drop(term);
        if scrolled {
            pu.dirty = true;
        }
        self.stats
            .record_find_pass(cells as u64, t0.elapsed().as_micros() as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_rules() {
        let p = PaneId(3);
        assert!(!should_close(p, Some(p), true));
        assert!(should_close(p, Some(PaneId(4)), true));
        assert!(should_close(p, None, true));
        assert!(should_close(p, Some(p), false));
    }

    #[test]
    fn paste_uses_first_line() {
        assert_eq!(first_line("error\nwarn"), "error");
        assert_eq!(first_line("a\r\nb"), "a");
        assert_eq!(first_line("solo"), "solo");
        assert_eq!(first_line("\nb"), "");
    }

    #[test]
    fn regex_toggle_chord() {
        assert!(is_regex_toggle(MOD_ALT | MOD_CMD, Some("r")));
        assert!(!is_regex_toggle(MOD_CMD, Some("r")));
        assert!(!is_regex_toggle(
            MOD_ALT | MOD_CMD | crate::keys::MOD_SHIFT,
            Some("r")
        ));
        assert!(!is_regex_toggle(MOD_ALT | MOD_CMD, Some("e")));
        assert!(!is_regex_toggle(MOD_ALT | MOD_CMD, None));
    }

    #[test]
    fn status_texts() {
        use FindState as S;
        assert_eq!(status_text(S::Empty, None, 0, true), "");
        assert_eq!(status_text(S::Ok, Some(1), 111, true), "1/111");
        assert_eq!(status_text(S::Ok, Some(3), COUNT_CAP, false), "3/999+");
        assert_eq!(status_text(S::Ok, None, COUNT_CAP, false), "999+");
        assert_eq!(status_text(S::Ok, Some(2), 40, false), "2/40+");
        assert_eq!(status_text(S::None, None, 0, true), "Sin resultados");
        assert_eq!(status_text(S::Partial, None, 0, false), "Sin resultados");
        assert_eq!(status_text(S::Invalid, None, 0, true), "Regex inválida");
        assert_eq!(
            status_text(S::TooComplex, None, 0, true),
            "Regex muy compleja"
        );
    }

    #[test]
    fn new_bar_recalls_memory_selected() {
        let mem = FindMemory {
            query: "error".into(),
            regex: true,
        };
        let bar = FindBar::new(PaneId(1), &mem);
        assert_eq!(bar.line.text(), "error");
        assert!(bar.line.is_all_selected());
        assert!(bar.regex);
        assert_eq!(bar.state, FindState::Empty);
        assert_eq!(FindState::TooComplex.as_str(), "too_complex");
    }
}
