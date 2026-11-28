//! Búsqueda en el scrollback (⌘F): lógica pura sobre `Term<T>`.
//!
//! El motor recorre el grid **por línea lógica** (las filas envueltas forman
//! una sola): desde el inicio de la línea hasta su última celda no vacía, con
//! `regex_search_right` de vendor y siempre hacia la derecha. Así se evitan dos
//! fallos de la búsqueda global de `alacritty_terminal`: pierde coincidencias
//! cuando una línea termina con una coincidencia parcial y la siguiente empieza
//! con una celda ancha, y hacia la izquierda las coincidencias se solapan.
//! Recortar las celdas vacías del final hace que `$` sea "fin del texto" y que
//! un espacio no coincida con miles de celdas vacías.
//!
//! Cada pasada corre bajo el lock del `Term` (el reactor espera), así que
//! tiene un presupuesto de celdas: se revisa tras cada línea lógica, que nunca
//! se corta a la mitad.
//!
//! Si el DFA perezoso de vendor se rinde con una regex patológica, registra un
//! WARN y devuelve "sin resultados". El logger de Heavyweight cuenta esos WARN en
//! [`REGEX_TOO_COMPLEX`]; las pasadas lo revisan tras cada línea y abortan con
//! [`TooComplex`].

use std::sync::atomic::{AtomicU32, Ordering};

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::search::{Match, RegexSearch};

/// Celdas por pasada (~8 ms): exacto con el scrollback por defecto.
pub const SCAN_BUDGET_CELLS: usize = 1_500_000;
/// Tope del contador ("999+").
pub const COUNT_CAP: usize = 999;
/// Filas por encima y por debajo de la pantalla que se miran para completar
/// las líneas lógicas visibles.
pub const VISIBLE_MARGIN_LINES: i32 = 100;
/// Largo máximo de la consulta, en caracteres.
pub const MAX_QUERY_CHARS: usize = 256;

/// WARN "Regex exceeded complexity limit" de vendor vistos hasta ahora. Lo
/// incrementa el logger del binario; las pasadas abortan si cambia.
pub static REGEX_TOO_COMPLEX: AtomicU32 = AtomicU32::new(0);

/// La pasada se abortó porque el DFA se rindió ("Regex muy compleja").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooComplex;

/// Consulta compilada.
#[derive(Debug, Clone)]
pub struct Query {
    regex: RegexSearch,
    /// El patrón empieza con `^`: solo vale la coincidencia que arranca al
    /// inicio de la línea lógica (vendor acepta `^` en cada reinicio).
    line_start: bool,
}

#[derive(Debug)]
pub enum Compiled {
    /// Consulta vacía: no se busca nada.
    Empty,
    /// Regex inválida (o más larga que [`MAX_QUERY_CHARS`]).
    Invalid,
    Ok(Box<Query>),
}

/// Sentido de un paso: ↩ va a las más viejas (arriba), ⇧↩ a las más nuevas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Older,
    Newer,
}

/// Resultado de [`scan_from_bottom`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    /// La primera coincidencia, de abajo hacia arriba, que empieza en el
    /// origen o antes. Si no hay ninguna por encima, la más reciente (vuelta).
    /// `None` si no hay coincidencias o el presupuesto se agotó antes.
    pub focus: Option<Match>,
    /// Posición del foco desde abajo (1 = la más reciente). `None` si quedó
    /// más allá del tope.
    pub index: Option<usize>,
    /// Coincidencias contadas, como mucho el tope.
    pub total: usize,
    /// `total` es el número exacto: se recorrió todo y no se pasó el tope.
    pub exact: bool,
    /// Celdas recorridas.
    pub cells: usize,
    /// Sin foco porque se agotó el presupuesto: un paso hacia las más viejas
    /// desde aquí sigue donde quedó la pasada (por encima del origen).
    pub resume: Option<Cursor>,
}

/// Punto desde el que sigue un paso: una coincidencia o un paso que agotó su
/// presupuesto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    /// Inicio de la coincidencia de la que se partió.
    anchor: Point,
    /// Fila de la próxima línea lógica a revisar.
    row: Line,
    /// Ya se dio la vuelta por un extremo.
    wrapped: bool,
}

impl Cursor {
    /// Paso desde la coincidencia que empieza en `anchor`.
    pub fn at(anchor: Point) -> Self {
        Self {
            anchor,
            row: anchor.line,
            wrapped: false,
        }
    }

    /// El mismo cursor después de que el contenido subió `shift` filas (ver
    /// [`content_shift`]). Si queda fuera del grid, [`step`] lo trae de vuelta
    /// por el extremo que corresponde.
    pub fn shifted(&self, shift: usize) -> Self {
        let up = |l: Line| Line(l.0 - shift as i32);
        Self {
            anchor: Point::new(up(self.anchor.line), self.anchor.column),
            row: up(self.row),
            wrapped: self.wrapped,
        }
    }
}

/// Resultado de [`step`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// La coincidencia siguiente; `true` si se dio la vuelta por un extremo.
    Match(Match, bool),
    /// No hay coincidencias.
    None,
    /// Se agotó el presupuesto: el próximo paso sigue desde aquí.
    Budget(Cursor),
}

/// Tramo resaltado dentro de una fila de la pantalla. Columnas inclusivas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// Fila de la pantalla (0 = arriba).
    pub row: usize,
    pub c0: usize,
    pub c1: usize,
    /// Pertenece a la coincidencia actual.
    pub current: bool,
}

/// Historia y desplazamiento de la vista en un momento dado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct View {
    pub history: usize,
    pub display_offset: usize,
}

impl View {
    pub fn of<T>(term: &Term<T>) -> Self {
        Self {
            history: term.grid().history_size(),
            display_offset: term.grid().display_offset(),
        }
    }
}

/// Última celda de la vista actual: el origen de las pasadas de escritura.
pub fn view_end<T>(term: &Term<T>) -> Point {
    let offset = term.grid().display_offset() as i32;
    Point::new(
        Line(term.screen_lines() as i32 - 1 - offset),
        term.last_column(),
    )
}

/// `m` después de que el contenido subió `shift` filas (ver
/// [`content_shift`]); `None` si salió del grid por arriba (`top` es la
/// primera fila de la historia).
pub fn shift_match(m: &Match, shift: usize, top: Line) -> Option<Match> {
    let up = |p: Point| Point::new(Line(p.line.0 - shift as i32), p.column);
    let (s, e) = (up(*m.start()), up(*m.end()));
    (s.line >= top).then_some(s..=e)
}

/// Un punto después de que el contenido subió `shift` filas, sin salir del
/// grid por arriba (para el origen de las pasadas de escritura).
pub fn shift_point(p: Point, shift: usize, top: Line) -> Point {
    let line = Line(p.line.0 - shift as i32);
    if line < top {
        Point::new(top, Column(0))
    } else {
        Point::new(line, p.column)
    }
}

/// Selección simple que cubre `m` (Esc deja seleccionada la actual).
pub fn selection(m: &Match) -> Selection {
    let mut sel = Selection::new(SelectionType::Simple, *m.start(), Side::Left);
    sel.update(*m.end(), Side::Right);
    sel
}

/// Smart case: distingue mayúsculas si la consulta tiene alguna. En modo regex
/// no cuentan las letras de los escapes (`\S`, `\W`, `\x4E`) ni el nombre de
/// una clase Unicode (`\p{Lu}`, `\pL`).
pub fn case_sensitive(query: &str, regex: bool) -> bool {
    if !regex {
        return query.chars().any(char::is_uppercase);
    }
    let mut chars = query.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            if c.is_uppercase() {
                return true;
            }
            continue;
        }
        match chars.next() {
            // `\p{Lu}` o `\pL`.
            Some('p' | 'P') => {
                if chars.next() == Some('{') {
                    for c in chars.by_ref() {
                        if c == '}' {
                            break;
                        }
                    }
                }
            }
            // `\x{4E}` o `\x4E` (y `\u`, `\U`).
            Some('x' | 'u' | 'U') => {
                let mut look = chars.clone();
                if look.next() == Some('{') {
                    chars = look;
                    for c in chars.by_ref() {
                        if c == '}' {
                            break;
                        }
                    }
                } else {
                    let mut look = chars.clone();
                    while look.next().is_some_and(|c| c.is_ascii_hexdigit()) {
                        chars.next();
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// Escapa los metacaracteres de una consulta literal.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '.'
                | '+'
                | '*'
                | '?'
                | '('
                | ')'
                | '|'
                | '['
                | ']'
                | '{'
                | '}'
                | '^'
                | '$'
                | '#'
                | '&'
                | '-'
                | '~'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Patrón para vendor: prefijo `(?i)`/`(?-i)` con smart case propio (manda
/// sobre la heurística de vendor), la consulta escapada en modo literal y, en
/// modo regex, `\b`/`\B` como `(?-u:\b)`/`(?-u:\B)` (el DFA perezoso no admite
/// límites de palabra Unicode).
pub fn pattern(query: &str, regex: bool) -> String {
    let flag = if case_sensitive(query, regex) {
        "(?-i)"
    } else {
        "(?i)"
    };
    let mut out = String::with_capacity(query.len() + 16);
    out.push_str(flag);
    if !regex {
        out.push_str(&escape(query));
        return out;
    }
    let mut chars = query.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('b') => out.push_str(r"(?-u:\b)"),
            Some('B') => out.push_str(r"(?-u:\B)"),
            Some(n) => {
                out.push('\\');
                out.push(n);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Compila la consulta.
pub fn compile(query: &str, regex: bool) -> Compiled {
    if query.is_empty() {
        return Compiled::Empty;
    }
    if query.chars().count() > MAX_QUERY_CHARS {
        return Compiled::Invalid;
    }
    match RegexSearch::new(&pattern(query, regex)) {
        Ok(re) => Compiled::Ok(Box::new(Query {
            regex: re,
            line_start: regex && query.starts_with('^'),
        })),
        Err(_) => Compiled::Invalid,
    }
}

/// Foto del contador de rendición al empezar una pasada.
struct Guard<'a> {
    counter: &'a AtomicU32,
    start: u32,
}

impl<'a> Guard<'a> {
    fn new(counter: &'a AtomicU32) -> Self {
        Self {
            counter,
            start: counter.load(Ordering::Relaxed),
        }
    }

    fn global() -> Guard<'static> {
        Guard::new(&REGEX_TOO_COMPLEX)
    }

    fn check(&self) -> Result<(), TooComplex> {
        if self.counter.load(Ordering::Relaxed) == self.start {
            Ok(())
        } else {
            Err(TooComplex)
        }
    }
}

/// Primera y última fila de la línea lógica que contiene `row`.
fn bounds<T>(term: &Term<T>, row: Line) -> (Line, Line) {
    let p = Point::new(row, Column(0));
    (
        term.line_search_left(p).line,
        term.line_search_right(p).line,
    )
}

/// Última celda no vacía entre las filas `start..=end`. Si es una celda
/// ancha, su espaciador (ahí termina la coincidencia que la incluye).
fn text_end<T>(term: &Term<T>, start: Line, end: Line) -> Option<Point> {
    let grid = term.grid();
    let last = term.last_column().0;
    let mut row = end;
    loop {
        let cells = &grid[row];
        for col in (0..=last).rev() {
            let cell = &cells[Column(col)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            if cell.c != ' ' {
                let col = if cell.flags.contains(Flags::WIDE_CHAR) && col < last {
                    col + 1
                } else {
                    col
                };
                return Some(Point::new(row, Column(col)));
            }
        }
        if row <= start {
            return None;
        }
        row = Line(row.0 - 1);
    }
}

/// Coincidencias de izquierda a derecha en las filas `start..=end` (una línea
/// lógica o un trozo de ella). No usa `RegexIter`: tras una coincidencia que
/// termina en una celda ancha, su `skip` podría pasar del final y la búsqueda
/// siguiente daría la vuelta a todo el buffer.
fn line_matches<T>(term: &Term<T>, q: &mut Query, start: Line, end: Line, out: &mut Vec<Match>) {
    let Some(last) = text_end(term, start, end) else {
        return;
    };
    let first = Point::new(start, Column(0));
    let mut p = first;
    while p <= last {
        let Some(m) = term.regex_search_right(&mut q.regex, p, last) else {
            break;
        };
        if *m.start() < p || *m.end() > last {
            break;
        }
        if q.line_start && *m.start() != first {
            break;
        }
        // Si empieza en el espaciador de una celda ancha que no entró al final
        // de la fila, la coincidencia empieza en la celda ancha.
        let mut m = m;
        let s = *m.start();
        if term.grid()[s]
            .flags
            .contains(Flags::LEADING_WIDE_CHAR_SPACER)
            && s < *m.end()
        {
            m = Point::new(s.line + 1usize, Column(0))..=*m.end();
        }
        let end = *m.end();
        out.push(m);
        if q.line_start || end >= last {
            break;
        }
        p = term
            .expand_wide(end, Direction::Right)
            .add(term, Boundary::None, 1);
    }
}

fn line_cells<T>(term: &Term<T>, start: Line, end: Line) -> usize {
    (end.0 - start.0 + 1) as usize * term.columns()
}

/// Pasada al escribir: cuenta de abajo hacia arriba (hasta `cap` o el
/// presupuesto) y elige como foco la primera coincidencia que empieza en
/// `origin` o antes.
pub fn scan_from_bottom<T>(
    term: &Term<T>,
    q: &mut Query,
    origin: Point,
    budget: usize,
    cap: usize,
) -> Result<Scan, TooComplex> {
    scan_in(term, q, origin, budget, cap, &Guard::global())
}

fn scan_in<T>(
    term: &Term<T>,
    q: &mut Query,
    origin: Point,
    budget: usize,
    cap: usize,
    guard: &Guard,
) -> Result<Scan, TooComplex> {
    let top = term.topmost_line();
    let mut row = term.bottommost_line();
    let mut buf = Vec::new();
    let mut seen = 0usize;
    let mut newest = None;
    let mut focus = None;
    let mut index = None;
    let mut cells = 0usize;
    let mut complete = false;
    let mut resume = None;
    loop {
        let (start, end) = bounds(term, row);
        cells += line_cells(term, start, end);
        buf.clear();
        line_matches(term, q, start, end, &mut buf);
        for m in buf.drain(..).rev() {
            seen += 1;
            if focus.is_none() && *m.start() <= origin {
                index = (seen <= cap).then_some(seen);
                focus = Some(m);
            } else if newest.is_none() {
                newest = Some(m);
            }
        }
        guard.check()?;
        if start <= top {
            complete = true;
            break;
        }
        if seen > cap && focus.is_some() {
            break;
        }
        if cells >= budget {
            if focus.is_none() {
                resume = Some(Cursor {
                    anchor: origin,
                    row: Line(start.0 - 1),
                    wrapped: false,
                });
            }
            break;
        }
        row = Line(start.0 - 1);
    }
    // Ninguna por encima del origen: vuelta a la más reciente.
    if focus.is_none() && complete && seen > 0 {
        focus = newest;
        index = Some(1);
    }
    Ok(Scan {
        focus,
        index,
        total: seen.min(cap),
        exact: complete && seen <= cap,
        cells,
        resume,
    })
}

/// La `n`-ésima coincidencia desde abajo (1 = la más reciente), en una pasada
/// acotada por `budget` celdas: `None` si no llega o no existe. Recupera la
/// actual tras un resize con reflow.
pub fn nth_from_bottom<T>(
    term: &Term<T>,
    q: &mut Query,
    n: usize,
    budget: usize,
) -> Result<Option<Match>, TooComplex> {
    let guard = Guard::global();
    let top = term.topmost_line();
    let mut row = term.bottommost_line();
    let mut buf = Vec::new();
    let mut seen = 0usize;
    let mut cells = 0usize;
    loop {
        let (start, end) = bounds(term, row);
        cells += line_cells(term, start, end);
        buf.clear();
        line_matches(term, q, start, end, &mut buf);
        guard.check()?;
        if seen + buf.len() >= n {
            return Ok(Some(buf.swap_remove(buf.len() - (n - seen))));
        }
        seen += buf.len();
        if start <= top || cells >= budget {
            return Ok(None);
        }
        row = Line(start.0 - 1);
    }
}

/// Paso al navegar: la coincidencia siguiente en el sentido `dir`, con vuelta
/// en los extremos.
pub fn step<T>(
    term: &Term<T>,
    q: &mut Query,
    from: Cursor,
    dir: Dir,
    budget: usize,
) -> Result<Step, TooComplex> {
    step_in(term, q, from, dir, budget, &Guard::global())
}

fn step_in<T>(
    term: &Term<T>,
    q: &mut Query,
    from: Cursor,
    dir: Dir,
    budget: usize,
    guard: &Guard,
) -> Result<Step, TooComplex> {
    let top = term.topmost_line();
    let bottom = term.bottommost_line();
    let mut cur = from;
    let mut buf = Vec::new();
    let mut cells = 0usize;
    loop {
        // Fuera del grid (p. ej. la historia se recortó).
        if cur.row < top || cur.row > bottom {
            let wrap = (cur.row < top) == (dir == Dir::Older);
            if wrap {
                if cur.wrapped {
                    return Ok(Step::None);
                }
                cur.wrapped = true;
            }
            cur.row = match (wrap, dir) {
                (true, Dir::Older) => bottom,
                (true, Dir::Newer) => top,
                (false, _) => cur.row.clamp(top, bottom),
            };
        }
        let (start, end) = bounds(term, cur.row);
        let has_anchor = start <= cur.anchor.line && cur.anchor.line <= end;
        cells += line_cells(term, start, end);
        buf.clear();
        line_matches(term, q, start, end, &mut buf);
        let a = cur.anchor;
        let found = match (dir, has_anchor, cur.wrapped) {
            (Dir::Older, true, false) => buf.iter().rev().find(|m| *m.start() < a),
            (Dir::Older, true, true) => buf.iter().rev().find(|m| *m.start() >= a),
            (Dir::Older, false, _) => buf.last(),
            (Dir::Newer, true, false) => buf.iter().find(|m| *m.start() > a),
            (Dir::Newer, true, true) => buf.iter().find(|m| *m.start() <= a),
            (Dir::Newer, false, _) => buf.first(),
        };
        guard.check()?;
        if let Some(m) = found {
            return Ok(Step::Match(m.clone(), cur.wrapped));
        }
        if has_anchor && cur.wrapped {
            return Ok(Step::None);
        }
        let next = match dir {
            Dir::Older => Line(start.0 - 1),
            Dir::Newer => Line(end.0 + 1),
        };
        if next < top || next > bottom {
            if cur.wrapped {
                return Ok(Step::None);
            }
            cur.wrapped = true;
            cur.row = match dir {
                Dir::Older => bottom,
                Dir::Newer => top,
            };
        } else {
            cur.row = next;
        }
        if cells >= budget {
            return Ok(Step::Budget(cur));
        }
    }
}

/// Coincidencias visibles como tramos por fila de la pantalla. Completa las
/// líneas lógicas que cruzan los bordes, hasta [`VISIBLE_MARGIN_LINES`] filas
/// más allá. Los tramos de `focused` se marcan como actuales.
pub fn visible<T>(
    term: &Term<T>,
    q: &mut Query,
    focused: Option<&Match>,
) -> Result<Vec<Span>, TooComplex> {
    visible_in(term, q, focused, &Guard::global())
}

fn visible_in<T>(
    term: &Term<T>,
    q: &mut Query,
    focused: Option<&Match>,
    guard: &Guard,
) -> Result<Vec<Span>, TooComplex> {
    let grid = term.grid();
    let last = term.last_column();
    let wraps = |row: Line| grid[row][last].flags.contains(Flags::WRAPLINE);
    let offset = grid.display_offset() as i32;
    let first_row = Line(-offset);
    let last_row = Line(term.screen_lines() as i32 - 1 - offset);

    let mut from = first_row;
    while from > term.topmost_line()
        && from.0 > first_row.0 - VISIBLE_MARGIN_LINES
        && wraps(Line(from.0 - 1))
    {
        from = Line(from.0 - 1);
    }
    let mut to = last_row;
    while to < term.bottommost_line() && to.0 < last_row.0 + VISIBLE_MARGIN_LINES && wraps(to) {
        to = Line(to.0 + 1);
    }

    let mut spans = Vec::new();
    let mut buf = Vec::new();
    let mut row = from;
    while row <= to {
        let mut end = row;
        while end < to && wraps(end) {
            end = Line(end.0 + 1);
        }
        buf.clear();
        line_matches(term, q, row, end, &mut buf);
        for m in &buf {
            let current = focused == Some(m);
            let (s, e) = (*m.start(), *m.end());
            for r in s.line.0.max(first_row.0)..=e.line.0.min(last_row.0) {
                let line = Line(r);
                let mut c0 = if line == s.line { s.column.0 } else { 0 };
                let mut c1 = if line == e.line { e.column.0 } else { last.0 };
                let cells = &grid[line];
                if cells[Column(c0)].flags.contains(Flags::WIDE_CHAR_SPACER) && c0 > 0 {
                    c0 -= 1;
                }
                if line == e.line {
                    if cells[Column(c1)].flags.contains(Flags::WIDE_CHAR) && c1 < last.0 {
                        c1 += 1;
                    }
                } else if cells[Column(c1)]
                    .flags
                    .contains(Flags::LEADING_WIDE_CHAR_SPACER)
                    && c1 > c0
                {
                    c1 -= 1;
                }
                spans.push(Span {
                    row: (r + offset) as usize,
                    c0,
                    c1,
                    current,
                });
            }
        }
        guard.check()?;
        row = Line(end.0 + 1);
    }
    Ok(spans)
}

/// Desplazamiento de la vista que deja ver `m`: el actual si ya se ve y no
/// queda bajo la barra (`bar_rows` filas de arriba, desde la columna
/// `bar_col`); si no, el que la centra, dentro de `0..=history`.
pub fn reveal_offset(
    m: &Match,
    display_offset: usize,
    screen_lines: usize,
    history: usize,
    bar_rows: usize,
    bar_col: usize,
) -> usize {
    let off = display_offset as i32;
    let (s, e) = (*m.start(), *m.end());
    let top = s.line.0 + off;
    let bottom = e.line.0 + off;
    let shown = top >= 0 && bottom < screen_lines as i32;
    let covered =
        (top..=bottom).any(|r| r < bar_rows as i32 && (r != bottom || e.column.0 >= bar_col));
    if shown && !covered {
        return display_offset;
    }
    let middle = (s.line.0 + e.line.0).div_euclid(2);
    let target = screen_lines as i32 / 2 - middle;
    target.clamp(0, history as i32) as usize
}

/// Cuántas filas subió el contenido entre dos fotos de la vista (una línea
/// del grid `l` pasa a ser `l - shift`), para corregir el foco y el origen.
///
/// - Sin salida: 0.
/// - La historia no está llena: lo que creció, o 0 si no creció (salida que
///   reescribe la pantalla sin hacer scroll, como zsh al redibujar el prompt
///   tras un resize: las líneas no se movieron).
/// - Si no, con la vista desplazada el grid sube el offset al entrar salida
///   (la vista queda anclada al contenido): lo que subió, si no topó.
/// - Si no se puede saber (historia llena con la vista abajo o el offset al
///   tope, o la historia se achicó): `None`, y se pierde el foco.
pub fn content_shift(before: View, after: View, max_history: usize, output: bool) -> Option<usize> {
    if !output {
        return Some(0);
    }
    if after.history < max_history {
        return after.history.checked_sub(before.history);
    }
    if before.display_offset > 0
        && after.display_offset >= before.display_offset
        && after.display_offset < max_history
        && after.history >= before.history
    {
        return Some(after.display_offset - before.display_offset);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::term::test::{TermSize, mock_term};
    use alacritty_terminal::vte::ansi::Processor;

    fn term(cols: usize, rows: usize, text: &str) -> Term<VoidListener> {
        let config = Config {
            scrolling_history: 10_000,
            ..Config::default()
        };
        let mut term = Term::new(config, &TermSize::new(cols, rows), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, text.as_bytes());
        term
    }

    fn query(text: &str, regex: bool) -> Query {
        match compile(text, regex) {
            Compiled::Ok(q) => *q,
            other => panic!("{text:?} no compiló: {other:?}"),
        }
    }

    fn bottom<T>(term: &Term<T>) -> Point {
        Point::new(term.bottommost_line(), term.last_column())
    }

    fn scan<T>(term: &Term<T>, text: &str, regex: bool) -> Scan {
        let mut q = query(text, regex);
        scan_from_bottom(term, &mut q, bottom(term), SCAN_BUDGET_CELLS, COUNT_CAP).unwrap()
    }

    fn count<T>(term: &Term<T>, text: &str, regex: bool) -> usize {
        let s = scan(term, text, regex);
        assert!(s.exact);
        s.total
    }

    /// Texto de una coincidencia, sin espaciadores de celdas anchas.
    fn text_of<T>(term: &Term<T>, m: &Match) -> String {
        let mut out = String::new();
        let mut p = *m.start();
        loop {
            let cell = &term.grid()[p];
            if !cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                out.push(cell.c);
            }
            if p == *m.end() {
                return out;
            }
            p = p.add(term, Boundary::None, 1);
        }
    }

    fn filas(n: usize) -> String {
        (1..=n).map(|i| format!("fila {i}\r\n")).collect()
    }

    #[test]
    fn fallo_de_vendor_con_celda_ancha_no_pierde_coincidencias() {
        let t = term(
            200,
            10,
            "error agente Finished release target test 中文 test fila 2357\r\n\
             中文 target ok\r\nerror ok\r\n",
        );
        assert_eq!(count(&t, "err.*ok", true), 1);
    }

    #[test]
    fn cruza_lineas_envueltas_y_nunca_un_salto_real() {
        let t = mock_term("abcde\nfgh\r\nijk");
        assert_eq!(count(&t, "defg", false), 1);
        assert_eq!(count(&t, "hij", false), 0);
        assert_eq!(count(&t, "h.*i", true), 0);
        assert_eq!(count(&t, "a.*h$", true), 1);
    }

    #[test]
    fn celdas_anchas_al_final_y_al_inicio_de_fila() {
        // 10 columnas: 中 no entra en la última y pasa a la fila siguiente.
        let t = term(10, 5, "abcdefghi中x\r\nab中\r\n");
        let mut q = query("i中", false);
        let spans = visible(&t, &mut q, None).unwrap();
        assert_eq!(
            spans,
            vec![
                Span {
                    row: 0,
                    c0: 8,
                    c1: 8,
                    current: false
                },
                Span {
                    row: 1,
                    c0: 0,
                    c1: 1,
                    current: false
                },
            ]
        );

        let s = scan(&t, "中", false);
        assert_eq!(s.total, 2);
        let focus = s.focus.unwrap();
        assert_eq!(text_of(&t, &focus), "中");
        let mut q = query("中", false);
        let spans = visible(&t, &mut q, Some(&focus)).unwrap();
        assert_eq!(
            spans,
            vec![
                Span {
                    row: 1,
                    c0: 0,
                    c1: 1,
                    current: false
                },
                Span {
                    row: 2,
                    c0: 2,
                    c1: 3,
                    current: true
                },
            ]
        );
        assert_eq!(count(&t, "中$", true), 1);
        assert_eq!(count(&t, "中x$", true), 1);
    }

    #[test]
    fn smart_case() {
        assert!(!case_sensitive("error", false));
        assert!(case_sensitive("Error", false));
        assert!(case_sensitive(r"\Serror", false));
        assert!(!case_sensitive(r"\Serror", true));
        assert!(!case_sensitive(r"\p{Lu}x\pL\x4E\x{4E}\W", true));
        assert!(case_sensitive(r"\p{Lu}X", true));
        assert!(case_sensitive(r"\x4EZ", true));
        assert!(!case_sensitive("ñ", false));
        assert!(case_sensitive("Ñ", false));

        let t = mock_term("aError aerror aERROR\r\nÑandú ñandú");
        assert_eq!(count(&t, "error", false), 3);
        assert_eq!(count(&t, "Error", false), 1);
        assert_eq!(count(&t, r"\Serror", true), 3);
        assert_eq!(count(&t, r"\SError", true), 1);
        assert_eq!(count(&t, "ñandú", false), 2);
        assert_eq!(count(&t, "Ñandú", false), 1);
    }

    #[test]
    fn dolar_es_fin_del_texto() {
        let t = term(40, 5, "fila 10\r\nfila 15\r\nfila 150\r\n");
        assert_eq!(count(&t, "fila 1[0-9]$", true), 2);
        let t = term(40, 5, "fila 15\r\nfila 150\r\n");
        assert_eq!(count(&t, "fila 1[0-9]$", true), 1);
        // Sin el recorte, las celdas vacías del final impedirían `$`.
        assert_eq!(count(&t, "0$", true), 1);
    }

    #[test]
    fn circunflejo_solo_al_inicio_de_la_linea() {
        let t = mock_term("aaa\r\nbaaa");
        assert_eq!(count(&t, "^a", true), 1);
        assert_eq!(count(&t, "a", true), 6);
        // En modo literal `^` es un carácter más.
        assert_eq!(count(&t, "^a", false), 0);
    }

    #[test]
    fn compilar() {
        assert!(matches!(compile("", true), Compiled::Empty));
        assert!(matches!(compile("(", true), Compiled::Invalid));
        assert!(matches!(compile(r"\", true), Compiled::Invalid));
        assert!(matches!(compile("(", false), Compiled::Ok(_)));
        let largo = "a".repeat(MAX_QUERY_CHARS + 1);
        assert!(matches!(compile(&largo, false), Compiled::Invalid));
        assert!(matches!(compile(&largo[1..], false), Compiled::Ok(_)));

        assert_eq!(pattern(r"\bfila\B", true), r"(?i)(?-u:\b)fila(?-u:\B)");
        assert_eq!(pattern(r"\\b", true), r"(?i)\\b");
        assert_eq!(pattern("a.B", false), r"(?-i)a\.B");
        assert_eq!(
            escape(r"a.b(c)[d]{e}^$|?*+\#&-~"),
            r"a\.b\(c\)\[d\]\{e\}\^\$\|\?\*\+\\\#\&\-\~"
        );

        let t = mock_term("fila filas (x) a.b axb");
        assert_eq!(count(&t, r"\bfila\b", true), 1);
        assert_eq!(count(&t, "(x)", false), 1);
        assert_eq!(count(&t, "a.b", false), 1);
        assert_eq!(count(&t, "a.b", true), 2);
    }

    #[test]
    fn orden_desde_abajo_y_vuelta() {
        let t = term(20, 10, &filas(300));
        let s = scan(&t, "fila 2", false);
        assert_eq!((s.total, s.exact, s.index), (111, true, Some(1)));
        let newest = s.focus.unwrap();
        assert_eq!(text_of(&t, &newest), "fila 2");
        assert_eq!(t.grid()[newest.start().line][Column(7)].c, '9');

        let mut q = query("fila 2", false);
        let mut step_to = |from: &Match, dir| match step(
            &t,
            &mut q,
            Cursor::at(*from.start()),
            dir,
            SCAN_BUDGET_CELLS,
        )
        .unwrap()
        {
            Step::Match(m, wrapped) => (m, wrapped),
            other => panic!("{other:?}"),
        };
        let line_of = |m: &Match| {
            let row = &t.grid()[m.start().line];
            (0..8)
                .map(|c| row[Column(c)].c)
                .collect::<String>()
                .trim()
                .to_string()
        };

        let (older, wrapped) = step_to(&newest, Dir::Older);
        assert_eq!((line_of(&older), wrapped), ("fila 298".into(), false));
        let (back, wrapped) = step_to(&older, Dir::Newer);
        assert_eq!((back.clone(), wrapped), (newest.clone(), false));
        // Vuelta por abajo: de la más reciente a la más vieja.
        let (oldest, wrapped) = step_to(&newest, Dir::Newer);
        assert_eq!((line_of(&oldest), wrapped), ("fila 2".into(), true));
        // Vuelta por arriba: de la más vieja a la más reciente.
        let (again, wrapped) = step_to(&oldest, Dir::Older);
        assert_eq!((again, wrapped), (newest.clone(), true));

        // Con el origen en "fila 250", el foco es ella: la 50.ª desde abajo.
        let mut q = query("fila 2", false);
        let origin = Point::new(older.start().line - 48usize, Column(19));
        let s = scan_from_bottom(&t, &mut q, origin, SCAN_BUDGET_CELLS, COUNT_CAP).unwrap();
        assert_eq!(s.index, Some(50));
        assert_eq!(line_of(&s.focus.unwrap()), "fila 250");

        // Sin ninguna por encima del origen: vuelta a la más reciente.
        let mut q = query("fila 299", false);
        let origin = Point::new(t.topmost_line(), Column(0));
        let s = scan_from_bottom(&t, &mut q, origin, SCAN_BUDGET_CELLS, COUNT_CAP).unwrap();
        assert_eq!((s.index, s.total), (Some(1), 1));
        assert_eq!(s.focus.unwrap().start(), newest.start());
    }

    #[test]
    fn una_sola_coincidencia_vuelve_a_si_misma() {
        let t = term(20, 5, "uno\r\ndos\r\ntres\r\n");
        let m = scan(&t, "dos", false).focus.unwrap();
        let mut q = query("dos", false);
        for dir in [Dir::Older, Dir::Newer] {
            let r = step(&t, &mut q, Cursor::at(*m.start()), dir, SCAN_BUDGET_CELLS).unwrap();
            assert_eq!(r, Step::Match(m.clone(), true));
        }
        let mut q = query("cuatro", false);
        let r = step(
            &t,
            &mut q,
            Cursor::at(*m.start()),
            Dir::Older,
            SCAN_BUDGET_CELLS,
        );
        assert_eq!(r, Ok(Step::None));
    }

    #[test]
    fn tope_del_contador() {
        let t = term(10, 5, &"x\r\n".repeat(1200));
        let s = scan(&t, "x", false);
        assert_eq!((s.total, s.exact, s.index), (COUNT_CAP, false, Some(1)));
        assert!(s.cells < 1100 * 10);
    }

    #[test]
    fn presupuesto_de_celdas() {
        let t = term(20, 10, &filas(300));
        let mut q = query("fila 2", false);
        let s = scan_from_bottom(&t, &mut q, bottom(&t), 50 * 20, COUNT_CAP).unwrap();
        assert!(!s.exact);
        assert!(s.total > 0 && s.total < 111);
        assert_eq!(s.index, Some(1));
        assert_eq!(s.cells, 50 * 20);

        // Un paso que se queda sin presupuesto sigue desde donde quedó.
        let text = format!("aguja\r\n{}aguja\r\n", "x\r\n".repeat(200));
        let t = term(20, 10, &text);
        let newest = scan(&t, "aguja", false).focus.unwrap();
        let mut q = query("aguja", false);
        let mut cursor = Cursor::at(*newest.start());
        let mut calls = 0;
        let found = loop {
            calls += 1;
            match step(&t, &mut q, cursor, Dir::Older, 20 * 20).unwrap() {
                Step::Budget(next) => cursor = next,
                other => break other,
            }
        };
        assert!(calls > 5);
        match found {
            Step::Match(m, wrapped) => {
                assert!(!wrapped);
                assert!(*m.start() < *newest.start());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn visibles_con_la_vista_desplazada() {
        let mut t = term(20, 10, &filas(300));
        t.scroll_display(alacritty_terminal::grid::Scroll::Delta(100));
        let mut q = query("fila 2", false);
        let spans = visible(&t, &mut q, None).unwrap();
        // En pantalla, "fila 192" a "fila 201".
        assert_eq!(
            spans,
            vec![
                Span {
                    row: 8,
                    c0: 0,
                    c1: 5,
                    current: false
                },
                Span {
                    row: 9,
                    c0: 0,
                    c1: 5,
                    current: false
                },
            ]
        );
    }

    #[test]
    fn reveal() {
        let m = |l0: i32, c0: usize, l1: i32, c1: usize| {
            Point::new(Line(l0), Column(c0))..=Point::new(Line(l1), Column(c1))
        };
        // Visible y lejos de la barra: no se mueve.
        assert_eq!(reveal_offset(&m(5, 0, 5, 3), 0, 20, 100, 1, 60), 0);
        // En la fila de la barra pero a su izquierda: tampoco.
        assert_eq!(reveal_offset(&m(-10, 0, -10, 3), 10, 20, 100, 1, 60), 10);
        // Bajo la barra: se centra.
        assert_eq!(reveal_offset(&m(-10, 60, -10, 63), 10, 20, 100, 1, 60), 20);
        // Si cruza a otra fila, la de arriba llega hasta el borde derecho.
        assert_eq!(reveal_offset(&m(-10, 0, -9, 3), 10, 20, 100, 1, 60), 20);
        // Fuera de pantalla, arriba y abajo.
        assert_eq!(reveal_offset(&m(-50, 0, -50, 3), 0, 20, 100, 1, 60), 60);
        assert_eq!(reveal_offset(&m(15, 0, 15, 3), 90, 20, 100, 1, 60), 0);
        // Límites: no pasa del fondo ni de la historia.
        assert_eq!(reveal_offset(&m(19, 0, 19, 3), 50, 20, 100, 1, 60), 0);
        assert_eq!(reveal_offset(&m(-100, 0, -100, 3), 0, 20, 100, 1, 60), 100);
        assert_eq!(reveal_offset(&m(-100, 0, -100, 3), 0, 20, 30, 1, 60), 30);
    }

    #[test]
    fn desplazamiento_del_contenido() {
        let v = |history, display_offset| View {
            history,
            display_offset,
        };
        // Sin salida.
        assert_eq!(content_shift(v(10, 3), v(10, 3), 100, false), Some(0));
        // Creció la historia.
        assert_eq!(content_shift(v(10, 3), v(14, 7), 100, true), Some(4));
        assert_eq!(content_shift(v(10, 0), v(14, 0), 100, true), Some(4));
        // Salida sin scroll (el prompt se redibuja tras un resize): no se movió.
        assert_eq!(content_shift(v(10, 0), v(10, 0), 100, true), Some(0));
        assert_eq!(content_shift(v(10, 4), v(10, 4), 100, true), Some(0));
        // La historia se achicó: no se puede saber.
        assert_eq!(content_shift(v(10, 0), v(6, 0), 100, true), None);
        // Historia llena, hubo salida y subió el offset.
        assert_eq!(content_shift(v(100, 3), v(100, 8), 100, true), Some(5));
        assert_eq!(content_shift(v(97, 3), v(100, 8), 100, true), Some(5));
        // No se puede saber: vista abajo u offset al tope.
        assert_eq!(content_shift(v(100, 0), v(100, 0), 100, true), None);
        assert_eq!(content_shift(v(100, 98), v(100, 100), 100, true), None);
    }

    #[test]
    fn regex_muy_compleja_aborta_la_pasada() {
        let t = term(20, 10, &filas(50));
        let counter = AtomicU32::new(0);
        let guard = Guard::new(&counter);
        let mut q = query("fila", false);
        let at = Cursor::at(Point::new(Line(0), Column(0)));
        assert!(scan_in(&t, &mut q, bottom(&t), SCAN_BUDGET_CELLS, COUNT_CAP, &guard).is_ok());
        assert!(
            step_in(
                &t,
                &mut q,
                at.clone(),
                Dir::Older,
                SCAN_BUDGET_CELLS,
                &guard
            )
            .is_ok()
        );
        assert!(visible_in(&t, &mut q, None, &guard).is_ok());

        // El logger lo incrementa durante la pasada; la pasada lo ve tras la
        // primera línea.
        counter.fetch_add(1, Ordering::Relaxed);
        assert_eq!(
            scan_in(&t, &mut q, bottom(&t), SCAN_BUDGET_CELLS, COUNT_CAP, &guard),
            Err(TooComplex)
        );
        assert_eq!(
            step_in(&t, &mut q, at, Dir::Older, SCAN_BUDGET_CELLS, &guard),
            Err(TooComplex)
        );
        assert_eq!(visible_in(&t, &mut q, None, &guard), Err(TooComplex));
    }

    #[test]
    fn desplazar_match_cursor_y_origen() {
        let p = |l: i32, c: usize| Point::new(Line(l), Column(c));
        let m = p(3, 2)..=p(4, 1);
        assert_eq!(shift_match(&m, 0, Line(-10)), Some(m.clone()));
        assert_eq!(shift_match(&m, 5, Line(-10)), Some(p(-2, 2)..=p(-1, 1)));
        // Justo en la primera fila de la historia, todavía está.
        assert_eq!(shift_match(&m, 13, Line(-10)), Some(p(-10, 2)..=p(-9, 1)));
        // Salió del grid por arriba.
        assert_eq!(shift_match(&m, 14, Line(-10)), None);

        let c = Cursor {
            anchor: p(3, 2),
            row: Line(1),
            wrapped: true,
        };
        assert_eq!(
            c.shifted(4),
            Cursor {
                anchor: p(-1, 2),
                row: Line(-3),
                wrapped: true,
            }
        );
        assert_eq!(Cursor::at(p(0, 0)).shifted(0), Cursor::at(p(0, 0)));

        assert_eq!(shift_point(p(5, 19), 3, Line(-10)), p(2, 19));
        assert_eq!(shift_point(p(5, 19), 30, Line(-10)), p(-10, 0));
    }

    #[test]
    fn el_contenido_sube_y_la_coincidencia_sigue() {
        let mut t = term(20, 10, &filas(50));
        let m = scan(&t, "fila 45", false).focus.unwrap();
        let before = View::of(&t);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut t, filas(3).as_bytes());
        let shift = content_shift(before, View::of(&t), 10_000, true).unwrap();
        assert_eq!(shift, 3);
        let moved = shift_match(&m, shift, t.topmost_line()).unwrap();
        assert_eq!(text_of(&t, &moved), "fila 45");
        assert_eq!(t.grid()[moved.start().line][Column(6)].c, '5');
    }

    #[test]
    fn enesima_desde_abajo() {
        let t = term(20, 10, &filas(300));
        let mut q = query("fila 2", false);
        let first = nth_from_bottom(&t, &mut q, 1, SCAN_BUDGET_CELLS).unwrap();
        assert_eq!(first, scan(&t, "fila 2", false).focus);
        let line = |m: &Match| {
            let row = &t.grid()[m.start().line];
            (0..8).map(|c| row[Column(c)].c).collect::<String>()
        };
        let m = nth_from_bottom(&t, &mut q, 50, SCAN_BUDGET_CELLS)
            .unwrap()
            .unwrap();
        assert_eq!(line(&m), "fila 250");
        let m = nth_from_bottom(&t, &mut q, 111, SCAN_BUDGET_CELLS)
            .unwrap()
            .unwrap();
        assert_eq!(line(&m).trim(), "fila 2");
        assert_eq!(
            nth_from_bottom(&t, &mut q, 112, SCAN_BUDGET_CELLS),
            Ok(None)
        );
        // Sin presupuesto para llegar.
        assert_eq!(nth_from_bottom(&t, &mut q, 50, 10 * 20), Ok(None));
        // Varias en una misma línea, de derecha a izquierda.
        let t = mock_term("ab ab ab");
        let mut q = query("ab", false);
        let m = nth_from_bottom(&t, &mut q, 1, SCAN_BUDGET_CELLS)
            .unwrap()
            .unwrap();
        assert_eq!(m.start().column, Column(6));
        let m = nth_from_bottom(&t, &mut q, 3, SCAN_BUDGET_CELLS)
            .unwrap()
            .unwrap();
        assert_eq!(m.start().column, Column(0));
    }

    #[test]
    fn seleccion_de_la_actual() {
        let mut t = term(20, 10, &filas(300));
        let m = scan(&t, "fila 129", false).focus.unwrap();
        t.selection = Some(selection(&m));
        assert_eq!(t.selection_to_string().as_deref(), Some("fila 129"));
        let range = t.selection.as_ref().unwrap().to_range(&t).unwrap();
        assert_eq!((range.start, range.end), (*m.start(), *m.end()));
        assert!(!range.is_block);

        // Envuelta en dos filas y con una celda ancha al final.
        let mut t = term(10, 5, "abcdefghi中x\r\n");
        let m = scan(&t, "hi中x", false).focus.unwrap();
        t.selection = Some(selection(&m));
        assert_eq!(t.selection_to_string().as_deref(), Some("hi中x"));
    }

    #[test]
    fn pasada_sin_presupuesto_deja_reanudar() {
        // La única por encima del origen está lejos: la pasada se queda sin
        // presupuesto y un paso hacia las más viejas sigue donde quedó.
        let text = format!("aguja\r\n{}", "x\r\n".repeat(200));
        let t = term(20, 10, &text);
        let mut q = query("aguja", false);
        let s = scan_from_bottom(&t, &mut q, bottom(&t), 20 * 20, COUNT_CAP).unwrap();
        assert_eq!((s.focus.clone(), s.total, s.exact), (None, 0, false));
        let mut cursor = s.resume.expect("cursor de reanudación");
        assert!(cursor.row < bottom(&t).line - 15);
        let found = loop {
            match step(&t, &mut q, cursor, Dir::Older, 20 * 20).unwrap() {
                Step::Budget(next) => cursor = next,
                other => break other,
            }
        };
        match found {
            Step::Match(m, wrapped) => {
                assert!(!wrapped);
                assert_eq!(text_of(&t, &m), "aguja");
            }
            other => panic!("{other:?}"),
        }
        // Con presupuesto, o con foco, no hay cursor.
        assert_eq!(scan(&t, "aguja", false).resume, None);
    }
}
