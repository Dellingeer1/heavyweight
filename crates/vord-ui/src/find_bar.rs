//! Barra de búsqueda (⌘F): estado y métodos de `App` para abrirla, cerrarla,
//! editar la consulta, correr la pasada de escritura y navegar.
//!
//! Hay una sola barra, ligada al pane enfocado; se cierra con Esc (que deja
//! seleccionada la coincidencia actual), al cambiar el pane enfocado o si el
//! pane muere. Al reabrirla se recuerdan la última consulta y el modo regex.
//! La búsqueda corre solo al abrirla, al escribir, al alternar el modo regex,
//! al navegar (↩/⇧↩, ⌘G/⌘⇧G) o con ⌘K: sin timers ni debounce, y nada en
//! reposo. Cada pasada corre en el hilo de la UI bajo el lock del `Term` con
//! un presupuesto de celdas (ver `find.rs`).
//!
//! Las pasadas de escritura cuentan desde un origen fijo: el final de la vista
//! al abrir la barra. Cuando entra salida al pane, la actual, el cursor de
//! reanudación y el origen se corrigen con `find::content_shift` antes de
//! usarlos ([`FindBar::sync`]).

use std::time::Instant;

use alacritty_terminal::Term;
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Point;
use alacritty_terminal::term::search::Match;
use vord_core::{PaneId, Rect};

use crate::find::{
    self, COUNT_CAP, Compiled, Cursor, Dir, MAX_QUERY_CHARS, SCAN_BUDGET_CELLS, Span, Step, View,
};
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
    /// Se agotó el presupuesto antes de encontrar la siguiente coincidencia
    /// (al escribir, por encima del origen; al navegar, en ese sentido): el
    /// próximo ↩ sigue desde donde quedó.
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

/// Dónde sigue el próximo paso tras agotar el presupuesto.
#[derive(Debug, Clone)]
struct Resume {
    cursor: Cursor,
    dir: Dir,
    /// Índice desde el que se cuenta el paso (el de la actual, o las
    /// coincidencias que hay por debajo del origen si no hay actual).
    index: Option<usize>,
}

/// Costo de una pasada, para `vord stats`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Pass {
    /// Celdas recorridas al contar (pasada de escritura o recuento).
    pub cells: Option<usize>,
    /// Se desplazó la vista: el caché del pane hay que reconstruirlo.
    pub scrolled: bool,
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
    /// Origen de las pasadas de escritura: el final de la vista al abrir la
    /// barra (o tras un resize o ⌘K). Así una consulta que desplazó la vista
    /// no cambia dónde empieza la siguiente.
    origin: Option<Point>,
    resume: Option<Resume>,
    /// Vista y tamaño del grid cuando se corrigieron por última vez la actual,
    /// el cursor y el origen.
    view: View,
    grid: (usize, usize),
    /// Entró salida al pane desde la última corrección (`drain_reactor`).
    pub(crate) output: bool,
    /// Entró salida desde el último recuento: el contador puede estar viejo
    /// y el próximo paso lo recalcula.
    stale: bool,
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
            origin: None,
            resume: None,
            view: View {
                history: 0,
                display_offset: 0,
            },
            grid: (0, 0),
            output: false,
            stale: false,
        }
    }

    fn reset_results(&mut self) {
        self.focus = None;
        self.index = None;
        self.total = 0;
        self.exact = true;
        self.resume = None;
        self.stale = false;
        self.spans.clear();
    }

    /// Fija el origen en el final de la vista actual y toma la foto de la
    /// vista (al abrir la barra o con ⌘K).
    pub(crate) fn anchor<T>(&mut self, term: &Term<T>) {
        self.origin = Some(find::view_end(term));
        self.view = View::of(term);
        self.grid = (term.columns(), term.screen_lines());
        self.output = false;
    }

    /// Corrige la actual, el cursor de reanudación y el origen antes de
    /// usarlos (bajo el lock). Con salida nueva, los sube lo que subió el
    /// contenido; si no se puede saber, se pierden la actual y el cursor y el
    /// origen pasa al final de la vista. Tras un resize (con reflow) la actual
    /// se recupera por su índice desde abajo con una pasada acotada si el
    /// contador era exacto; si no, se pierde. El contador no se recalcula.
    pub(crate) fn sync<T>(&mut self, term: &Term<T>, max_history: usize) {
        let now = View::of(term);
        let grid = (term.columns(), term.screen_lines());
        if grid != self.grid {
            let recovered = match (&mut self.query, self.index, &self.focus) {
                (Compiled::Ok(q), Some(n), Some(_)) if self.exact => {
                    find::nth_from_bottom(term, q, n, SCAN_BUDGET_CELLS)
                        .ok()
                        .flatten()
                }
                _ => None,
            };
            if recovered.is_none() {
                self.index = None;
            }
            self.focus = recovered;
            self.resume = None;
            self.anchor(term);
            return;
        }
        if std::mem::take(&mut self.output) {
            self.stale = true;
            let top = term.topmost_line();
            match find::content_shift(self.view, now, max_history, true) {
                Some(0) => {}
                Some(shift) => {
                    self.focus = self
                        .focus
                        .take()
                        .and_then(|m| find::shift_match(&m, shift, top));
                    if let Some(r) = &mut self.resume {
                        r.cursor = r.cursor.shifted(shift);
                    }
                    self.origin = self.origin.map(|p| find::shift_point(p, shift, top));
                }
                None => {
                    self.focus = None;
                    self.resume = None;
                    self.origin = Some(find::view_end(term));
                }
            }
        }
        self.view = now;
    }

    /// Desplaza la vista si la actual no se ve o queda bajo la barra
    /// (`covered`: filas y columna que tapa).
    fn reveal<T: EventListener>(
        &self,
        term: &mut Term<T>,
        covered: Option<(usize, usize)>,
    ) -> bool {
        let (Some(m), Some((rows, col))) = (&self.focus, covered) else {
            return false;
        };
        let offset = term.grid().display_offset();
        let lines = term.screen_lines();
        let history = term.grid().history_size();
        let target = find::reveal_offset(m, offset, lines, history, rows, col);
        if target == offset {
            return false;
        }
        term.scroll_display(Scroll::Delta(target as i32 - offset as i32));
        true
    }

    /// Pasada de escritura sobre la consulta ya compilada: cuenta de abajo
    /// hacia arriba desde el origen fijo, elige la actual, la revela y
    /// recalcula los tramos visibles.
    fn type_pass<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        max_history: usize,
        covered: Option<(usize, usize)>,
        budget: usize,
    ) -> Pass {
        self.sync(term, max_history);
        let origin = *self.origin.get_or_insert_with(|| find::view_end(term));
        let Compiled::Ok(q) = &mut self.query else {
            self.spans.clear();
            self.view = View::of(term);
            return Pass::default();
        };
        let mut pass = Pass::default();
        match find::scan_from_bottom(term, q, origin, budget, COUNT_CAP) {
            Err(find::TooComplex) => self.state = FindState::TooComplex,
            Ok(scan) => {
                pass.cells = Some(scan.cells);
                // Recién contado: la salida previa ya está incluida.
                self.stale = false;
                self.total = scan.total;
                self.exact = scan.exact;
                self.index = scan.index;
                self.state = if scan.focus.is_some() {
                    FindState::Ok
                } else if scan.exact {
                    FindState::None
                } else {
                    FindState::Partial
                };
                // Todas las contadas están por debajo del origen.
                self.resume = scan.resume.map(|cursor| Resume {
                    cursor,
                    dir: Dir::Older,
                    index: (scan.total < COUNT_CAP).then_some(scan.total),
                });
                self.focus = scan.focus;
                pass.scrolled = self.reveal(term, covered);
            }
        }
        self.refresh_spans(term);
        self.view = View::of(term);
        pass
    }

    /// Paso de navegación: la siguiente en el sentido `dir` desde la actual
    /// (o desde donde quedó el paso anterior si agotó el presupuesto), con
    /// vuelta en los extremos y sin recontar: el índice sube o baja de a uno
    /// ([`step_index`]). Si entró salida desde el último recuento, recuenta
    /// con la nueva actual como origen. `None` si no hay desde dónde partir
    /// (sin actual): hace falta una pasada de escritura.
    fn step_pass<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        max_history: usize,
        covered: Option<(usize, usize)>,
        dir: Dir,
        budget: usize,
    ) -> Option<Pass> {
        self.sync(term, max_history);
        let from = match (&self.resume, &self.focus) {
            (Some(r), _) if r.dir == dir => (r.cursor.clone(), r.index),
            (_, Some(m)) => (Cursor::at(*m.start()), self.index),
            _ => return None,
        };
        let Compiled::Ok(q) = &mut self.query else {
            return Some(Pass::default());
        };
        let mut pass = Pass::default();
        match find::step(term, q, from.0, dir, budget) {
            Err(find::TooComplex) => {
                self.state = FindState::TooComplex;
                self.reset_results();
            }
            Ok(Step::None) => {
                self.state = FindState::None;
                self.reset_results();
            }
            Ok(Step::Budget(cursor)) => {
                self.state = FindState::Partial;
                self.resume = Some(Resume {
                    cursor,
                    dir,
                    index: from.1,
                });
            }
            Ok(Step::Match(m, wrapped)) => {
                (self.index, self.total, self.exact) =
                    step_index(from.1, self.total, self.exact, dir, wrapped);
                if self.stale {
                    self.stale = false;
                    match find::scan_from_bottom(term, q, *m.start(), budget, COUNT_CAP) {
                        Ok(scan) => {
                            pass.cells = Some(scan.cells);
                            self.index = scan.index.filter(|_| scan.focus.as_ref() == Some(&m));
                            self.total = scan.total;
                            self.exact = scan.exact;
                        }
                        Err(find::TooComplex) => {
                            self.state = FindState::TooComplex;
                            self.reset_results();
                            self.refresh_spans(term);
                            return Some(pass);
                        }
                    }
                }
                self.state = FindState::Ok;
                self.resume = None;
                self.focus = Some(m);
                pass.scrolled = self.reveal(term, covered);
            }
        }
        self.refresh_spans(term);
        self.view = View::of(term);
        Some(pass)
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

/// Índice, total y exactitud tras un paso desde la coincidencia de índice
/// `index` (1 = la más reciente), sin recontar:
///
/// - hacia las más viejas sube de a uno; pasado el tope ([`COUNT_CAP`]) se
///   desconoce, y si el total no era exacto crece con él ("41/41+");
/// - dar la vuelta por arriba vuelve a 1; si se conocía el índice de partida,
///   esa era la más vieja y el total pasa a ser exacto;
/// - hacia las más nuevas baja de a uno;
/// - dar la vuelta por abajo va a la más vieja: el total si es exacto; si no,
///   se desconoce.
pub(crate) fn step_index(
    index: Option<usize>,
    total: usize,
    exact: bool,
    dir: Dir,
    wrapped: bool,
) -> (Option<usize>, usize, bool) {
    match (dir, wrapped) {
        (Dir::Older, false) => {
            let i = index.map(|i| i + 1).filter(|&i| i <= COUNT_CAP);
            match i {
                Some(i) if i > total => (Some(i), i, false),
                _ => (i, total, exact),
            }
        }
        (Dir::Older, true) => match index {
            Some(k) if k >= 1 => (Some(1), k, true),
            _ => (Some(1), total, exact),
        },
        (Dir::Newer, false) => (index.filter(|&i| i > 1).map(|i| i - 1), total, exact),
        (Dir::Newer, true) => (exact.then_some(total).filter(|&t| t > 0), total, exact),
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
/// p. ej. "1/999+"), "Sin resultados", "↩ busca más atrás" (presupuesto
/// agotado), "Regex inválida" o "Regex muy compleja". Vacío sin consulta.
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
        FindState::None => "Sin resultados".into(),
        FindState::Partial => "↩ busca más atrás".into(),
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
        let mut bar = FindBar::new(p, &self.find_memory);
        if let Some(pu) = self.panes.get(&p) {
            bar.anchor(&pu.handle.term.lock());
        }
        self.find = Some(bar);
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
            EditOutcome::Submit { shift } => {
                self.find_step(if shift { Dir::Newer } else { Dir::Older });
            }
            EditOutcome::Unchanged => {}
            EditOutcome::Cancel => {
                self.select_find_focus();
                self.close_find();
            }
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
    /// desde el origen fijo, elige la actual, desplaza la vista si no se ve (o
    /// queda bajo la barra) y recalcula los tramos visibles. Escribir en la
    /// barra no reconstruye filas del caché: solo cambian los rects del
    /// resaltado, salvo que haya que desplazar la vista.
    pub(crate) fn run_find(&mut self) {
        self.needs_redraw = true;
        let Some(pane) = self.find.as_ref().map(|b| b.pane) else {
            return;
        };
        let covered = self.find_bar_cells(pane);
        let Some(bar) = &mut self.find else {
            return;
        };
        // La consulta se compila fuera del lock.
        bar.reset_results();
        bar.query = find::compile(bar.line.text(), bar.regex);
        bar.state = match bar.query {
            Compiled::Empty => FindState::Empty,
            Compiled::Invalid => FindState::Invalid,
            Compiled::Ok(_) => FindState::Ok,
        };
        if !matches!(bar.query, Compiled::Ok(_)) {
            return;
        }
        let Some(pu) = self.panes.get_mut(&pane) else {
            return;
        };
        let t0 = Instant::now();
        let mut term = pu.handle.term.lock();
        let pass = bar.type_pass(&mut term, pu.scrollback, covered, SCAN_BUDGET_CELLS);
        drop(term);
        if pass.scrolled {
            pu.dirty = true;
        }
        self.stats.record_find_pass(
            pass.cells.map(|c| c as u64),
            t0.elapsed().as_micros() as u64,
        );
    }

    /// ↩/⌘G (`Dir::Older`) y ⇧↩/⌘⇧G (`Dir::Newer`) con la barra abierta. Sin
    /// actual desde la que partir (p. ej. se perdió con salida nueva), corre
    /// una pasada de escritura.
    pub(crate) fn find_step(&mut self, dir: Dir) {
        let Some(pane) = self.find.as_ref().map(|b| b.pane) else {
            return;
        };
        let covered = self.find_bar_cells(pane);
        let Some(bar) = &mut self.find else {
            return;
        };
        if !matches!(bar.query, Compiled::Ok(_)) || bar.state == FindState::TooComplex {
            return;
        }
        let Some(pu) = self.panes.get_mut(&pane) else {
            return;
        };
        self.needs_redraw = true;
        let t0 = Instant::now();
        let mut term = pu.handle.term.lock();
        let pass = bar.step_pass(&mut term, pu.scrollback, covered, dir, SCAN_BUDGET_CELLS);
        drop(term);
        let Some(pass) = pass else {
            self.run_find();
            return;
        };
        if pass.scrolled {
            pu.dirty = true;
        }
        self.stats.record_find_pass(
            pass.cells.map(|c| c as u64),
            t0.elapsed().as_micros() as u64,
        );
    }

    /// ⌘K con la barra abierta en el pane `p`: el contenido se borró, así que
    /// el origen pasa al final de la vista y se vuelve a buscar.
    pub(crate) fn find_after_clear(&mut self, p: PaneId) {
        let Some(bar) = self.find.as_mut().filter(|b| b.pane == p) else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else {
            return;
        };
        bar.anchor(&pu.handle.term.lock());
        self.run_find();
    }

    /// Esc: deja seleccionada la coincidencia actual (selección simple del
    /// `Term`), sin copiarla; ⌘C después la copia. Al escribir en el pane,
    /// `scroll_to_bottom` vuelve al fondo y la selección se borra.
    fn select_find_focus(&mut self) {
        let Some(bar) = &mut self.find else {
            return;
        };
        let Some(pu) = self.panes.get_mut(&bar.pane) else {
            return;
        };
        let mut term = pu.handle.term.lock();
        bar.sync(&term, pu.scrollback);
        if let Some(m) = &bar.focus {
            term.selection = Some(find::selection(m));
            drop(term);
            pu.dirty = true;
        }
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
        assert_eq!(
            status_text(S::Partial, Some(4), 40, false),
            "↩ busca más atrás"
        );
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

    #[test]
    fn indice_al_navegar() {
        use Dir::{Newer, Older};
        // Hacia las más viejas sube; vuelta por arriba a 1.
        assert_eq!(
            step_index(Some(1), 5, true, Older, false),
            (Some(2), 5, true)
        );
        assert_eq!(
            step_index(Some(5), 5, true, Older, true),
            (Some(1), 5, true)
        );
        // Hacia las más nuevas baja; vuelta por abajo a la más vieja.
        assert_eq!(
            step_index(Some(2), 5, true, Newer, false),
            (Some(1), 5, true)
        );
        assert_eq!(
            step_index(Some(1), 5, true, Newer, true),
            (Some(5), 5, true)
        );
        // Una sola coincidencia: vuelve a sí misma en los dos sentidos.
        assert_eq!(
            step_index(Some(1), 1, true, Older, true),
            (Some(1), 1, true)
        );
        assert_eq!(
            step_index(Some(1), 1, true, Newer, true),
            (Some(1), 1, true)
        );
        // Total no exacto: crece con el índice; la vuelta por arriba lo fija.
        assert_eq!(
            step_index(Some(40), 40, false, Older, false),
            (Some(41), 41, false)
        );
        assert_eq!(
            step_index(Some(41), 41, false, Older, true),
            (Some(1), 41, true)
        );
        // Vuelta por abajo sin total exacto: índice desconocido.
        assert_eq!(
            step_index(Some(1), 40, false, Newer, true),
            (None, 40, false)
        );
        // Pasado el tope, desconocido; y desconocido sigue desconocido.
        assert_eq!(
            step_index(Some(COUNT_CAP), COUNT_CAP, false, Older, false),
            (None, COUNT_CAP, false)
        );
        assert_eq!(
            step_index(None, COUNT_CAP, false, Newer, false),
            (None, COUNT_CAP, false)
        );
        assert_eq!(
            step_index(None, COUNT_CAP, false, Older, true),
            (Some(1), COUNT_CAP, false)
        );
        // Tras una pasada sin presupuesto (las 3 contadas están por debajo
        // del origen), la primera por encima es la 4.ª; si da la vuelta, el
        // total era exacto.
        assert_eq!(
            step_index(Some(3), 3, false, Older, false),
            (Some(4), 4, false)
        );
        assert_eq!(
            step_index(Some(3), 3, false, Older, true),
            (Some(1), 3, true)
        );
    }

    mod con_term {
        use super::*;
        use alacritty_terminal::event::VoidListener;
        use alacritty_terminal::index::Column;
        use alacritty_terminal::term::Config;
        use alacritty_terminal::term::test::TermSize;
        use alacritty_terminal::vte::ansi::Processor;

        const HISTORY: usize = 10_000;
        /// Barra de una fila desde la columna 10.
        const COVERED: Option<(usize, usize)> = Some((1, 10));

        fn term(cols: usize, rows: usize, text: &str) -> Term<VoidListener> {
            let config = Config {
                scrolling_history: HISTORY,
                ..Config::default()
            };
            let mut term = Term::new(config, &TermSize::new(cols, rows), VoidListener);
            feed(&mut term, text);
            term
        }

        fn feed(term: &mut Term<VoidListener>, text: &str) {
            let mut parser: Processor = Processor::new();
            parser.advance(term, text.as_bytes());
        }

        fn filas(n: usize) -> String {
            (1..=n).map(|i| format!("fila {i}\r\n")).collect()
        }

        /// Barra abierta sobre `term`, con la consulta `text` ya escrita.
        fn open(term: &mut Term<VoidListener>, text: &str) -> FindBar {
            let mut bar = FindBar::new(PaneId(1), &FindMemory::default());
            bar.anchor(term);
            type_query(&mut bar, term, text);
            bar
        }

        fn type_query(bar: &mut FindBar, term: &mut Term<VoidListener>, text: &str) {
            bar.line = LineEdit::new(text, MAX_QUERY_CHARS);
            bar.reset_results();
            bar.query = find::compile(text, false);
            bar.type_pass(term, HISTORY, COVERED, SCAN_BUDGET_CELLS);
        }

        fn nav(bar: &mut FindBar, term: &mut Term<VoidListener>, dir: Dir) {
            bar.step_pass(term, HISTORY, COVERED, dir, SCAN_BUDGET_CELLS)
                .expect("hay actual");
        }

        /// Texto de la fila de la actual.
        fn focus_line(bar: &FindBar, term: &Term<VoidListener>) -> String {
            let m = bar.focus.as_ref().expect("hay actual");
            let row = &term.grid()[m.start().line];
            (0..12)
                .map(|c| row[Column(c)].c)
                .collect::<String>()
                .trim()
                .to_string()
        }

        #[test]
        fn navegar_da_la_vuelta_y_actualiza_el_indice() {
            let mut t = term(20, 10, &filas(300));
            let mut bar = open(&mut t, "fila 1");
            assert_eq!((bar.index, bar.total, bar.exact), (Some(1), 111, true));
            assert_eq!(focus_line(&bar, &t), "fila 199");
            for _ in 0..5 {
                nav(&mut bar, &mut t, Dir::Older);
            }
            assert_eq!(bar.index, Some(6));
            assert_eq!(focus_line(&bar, &t), "fila 194");
            nav(&mut bar, &mut t, Dir::Newer);
            assert_eq!(bar.index, Some(5));
            assert_eq!(
                status_text(bar.state, bar.index, bar.total, bar.exact),
                "5/111"
            );
            // La actual se ve y no queda bajo la barra.
            let m = bar.focus.clone().unwrap();
            let off = t.grid().display_offset();
            assert_eq!(
                find::reveal_offset(&m, off, 10, t.grid().history_size(), 1, 10),
                off
            );
            assert!(bar.spans.iter().any(|s| s.current));

            // Vuelta por abajo: de la 1 a la más vieja ("fila 1"), y vuelta.
            let mut bar = open(&mut t, "fila 1");
            nav(&mut bar, &mut t, Dir::Newer);
            assert_eq!(
                (bar.index, focus_line(&bar, &t).as_str()),
                (Some(111), "fila 1")
            );
            nav(&mut bar, &mut t, Dir::Older);
            assert_eq!(
                (bar.index, focus_line(&bar, &t).as_str()),
                (Some(1), "fila 199")
            );
        }

        #[test]
        fn una_sola_coincidencia() {
            let mut t = term(20, 10, &filas(30));
            let mut bar = open(&mut t, "fila 17");
            for dir in [Dir::Older, Dir::Newer, Dir::Older] {
                nav(&mut bar, &mut t, dir);
                assert_eq!((bar.index, bar.total, bar.exact), (Some(1), 1, true));
                assert_eq!(focus_line(&bar, &t), "fila 17");
            }
        }

        #[test]
        fn origen_fijo_al_escribir() {
            // "fila 12" desplaza la vista hasta "fila 129"; la consulta
            // siguiente sigue contando desde el final de la vista al abrir.
            let mut t = term(20, 10, &filas(300));
            let mut bar = open(&mut t, "fila 12");
            assert_eq!(bar.index, Some(1));
            assert_eq!(focus_line(&bar, &t), "fila 129");
            assert!(t.grid().display_offset() > 0);
            type_query(&mut bar, &mut t, "fila 2");
            assert_eq!(bar.index, Some(1));
            assert_eq!(focus_line(&bar, &t), "fila 299");
            type_query(&mut bar, &mut t, "fila 12");
            assert_eq!((bar.index, bar.total), (Some(1), 11));
        }

        #[test]
        fn presupuesto_agotado_y_reanudacion() {
            let text = format!("aguja vieja\r\n{}aguja\r\n", "x\r\n".repeat(200));
            let mut t = term(20, 10, &text);
            let mut bar = open(&mut t, "aguja");
            assert_eq!((bar.index, bar.total), (Some(1), 2));
            let mut calls = 0;
            loop {
                calls += 1;
                bar.step_pass(&mut t, HISTORY, COVERED, Dir::Older, 20 * 20)
                    .unwrap();
                if bar.state != FindState::Partial {
                    break;
                }
                assert_eq!(
                    status_text(bar.state, bar.index, bar.total, bar.exact),
                    "↩ busca más atrás"
                );
                // La actual sigue siendo la de partida.
                assert_eq!(focus_line(&bar, &t), "aguja");
            }
            assert!(calls > 5);
            assert_eq!(bar.state, FindState::Ok);
            assert_eq!((bar.index, bar.total), (Some(2), 2));
            assert_eq!(focus_line(&bar, &t), "aguja vieja");

            // Una pasada de escritura sin presupuesto también se reanuda.
            let text = format!("aguja\r\n{}", "x\r\n".repeat(200));
            let mut t = term(20, 10, &text);
            let mut bar = FindBar::new(PaneId(1), &FindMemory::default());
            bar.anchor(&t);
            bar.line = LineEdit::new("aguja", MAX_QUERY_CHARS);
            bar.query = find::compile("aguja", false);
            bar.type_pass(&mut t, HISTORY, COVERED, 20 * 20);
            assert_eq!((bar.state, bar.focus.is_none()), (FindState::Partial, true));
            while bar.state == FindState::Partial {
                bar.step_pass(&mut t, HISTORY, COVERED, Dir::Older, 20 * 20)
                    .unwrap();
            }
            assert_eq!(bar.state, FindState::Ok);
            assert_eq!((bar.index, bar.total), (Some(1), 1));
            assert_eq!(focus_line(&bar, &t), "aguja");
        }

        #[test]
        fn salida_nueva_corrige_la_actual_y_el_origen() {
            let mut t = term(20, 10, &filas(300));
            let mut bar = open(&mut t, "fila 12");
            let off = t.grid().display_offset();
            assert!(off > 0);
            feed(&mut t, &filas(12));
            bar.output = true;
            bar.sync(&t, HISTORY);
            // La vista quedó anclada al contenido y la actual sigue en su fila.
            assert_eq!(t.grid().display_offset(), off + 12);
            assert_eq!(focus_line(&bar, &t), "fila 129");
            bar.refresh_spans(&t);
            assert!(bar.spans.iter().any(|s| s.current));
            // El contador no se recalcula hasta la próxima navegación…
            assert_eq!((bar.index, bar.total), (Some(1), 11));
            // …que recuenta: la nueva "fila 12" de abajo es la 1.
            nav(&mut bar, &mut t, Dir::Older);
            assert_eq!(focus_line(&bar, &t), "fila 128");
            assert_eq!((bar.index, bar.total), (Some(3), 12));
            // El origen también subió: la primera por encima sigue siendo
            // "fila 299", ahora 2.ª (la "fila 2" nueva quedó por debajo).
            type_query(&mut bar, &mut t, "fila 2");
            assert_eq!(focus_line(&bar, &t), "fila 299");
            assert_eq!(bar.index, Some(2));
        }

        #[test]
        fn salida_que_no_se_puede_seguir_pierde_la_actual() {
            // Historia llena con la vista abajo: no se sabe cuánto subió.
            let config = Config {
                scrolling_history: 50,
                ..Config::default()
            };
            let mut t = Term::new(config, &TermSize::new(20, 10), VoidListener);
            feed(&mut t, &filas(100));
            let mut bar = FindBar::new(PaneId(1), &FindMemory::default());
            bar.anchor(&t);
            bar.line = LineEdit::new("fila 9", MAX_QUERY_CHARS);
            bar.query = find::compile("fila 9", false);
            bar.type_pass(&mut t, 50, None, SCAN_BUDGET_CELLS);
            assert!(bar.focus.is_some());
            feed(&mut t, &filas(3));
            bar.output = true;
            bar.sync(&t, 50);
            assert_eq!(bar.focus, None);
            // Las demás siguen resaltadas.
            bar.refresh_spans(&t);
            assert!(!bar.spans.is_empty());
            assert!(bar.spans.iter().all(|s| !s.current));
            // Sin actual, navegar pide una pasada de escritura.
            assert_eq!(
                bar.step_pass(&mut t, 50, None, Dir::Older, SCAN_BUDGET_CELLS),
                None
            );
        }

        #[test]
        fn resize_recupera_la_actual_por_su_indice() {
            let mut t = term(20, 10, &filas(300));
            let mut bar = open(&mut t, "fila 1");
            for _ in 0..5 {
                nav(&mut bar, &mut t, Dir::Older);
            }
            assert_eq!(focus_line(&bar, &t), "fila 194");
            t.resize(TermSize::new(6, 8));
            bar.sync(&t, HISTORY);
            assert_eq!(bar.index, Some(6));
            // Con 6 columnas, "fila 194" ocupa dos filas: "fila 1" y "94".
            let m = bar.focus.clone().expect("recuperada");
            t.selection = Some(find::selection(&m));
            assert_eq!(t.selection_to_string().as_deref(), Some("fila 1"));
            let next = &t.grid()[m.end().line + 1usize];
            assert_eq!((next[Column(0)].c, next[Column(1)].c), ('9', '4'));
            // Con el total no exacto, se pierde.
            bar.exact = false;
            t.resize(TermSize::new(20, 10));
            bar.sync(&t, HISTORY);
            assert_eq!((bar.focus.clone(), bar.index), (None, None));
        }

        #[test]
        fn esc_deja_la_actual_seleccionada() {
            let mut t = term(20, 10, &filas(300));
            let mut bar = open(&mut t, "fila 12");
            for _ in 0..2 {
                nav(&mut bar, &mut t, Dir::Older);
            }
            // Se selecciona la coincidencia, no la fila.
            assert_eq!(focus_line(&bar, &t), "fila 127");
            let m = bar.focus.clone().unwrap();
            t.selection = Some(find::selection(&m));
            assert_eq!(t.selection_to_string().as_deref(), Some("fila 12"));
            let range = t.selection.as_ref().unwrap().to_range(&t).unwrap();
            assert_eq!((range.start, range.end), (*m.start(), *m.end()));
        }
    }
}
