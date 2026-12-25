use std::ops::Range;

use winit::event::KeyEvent;
use winit::keyboard::ModifiersState;

use crate::keys::{self, Chord, MOD_ALT, MOD_CMD, MOD_CTRL, MOD_SHIFT};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AreaKey {
    Newline,
    Submit,
    Cancel,
    Backspace { word: bool, to_line_start: bool },
    Delete,
    Left { word: bool, to_line_start: bool },
    Right { word: bool, to_line_end: bool },
    Up,
    Down,
    Home,
    End,
    SelectAll,
    Cut,
    Text(String),
}

impl AreaKey {
    pub fn from_key(event: &KeyEvent, mods: ModifiersState) -> Option<Self> {
        Self::from_parts(
            keys::mods_bits(mods),
            keys::chord_key(event).as_deref(),
            event.text.as_deref(),
        )
    }

    pub fn from_chord(chord: &Chord) -> Option<Self> {
        let key = chord.key.as_str();
        let text = match key {
            "space" => Some(" ".to_string()),
            "tab" => Some("\t".to_string()),
            k if k.chars().count() == 1 => Some(if chord.mods & MOD_SHIFT != 0 {
                k.to_uppercase()
            } else {
                k.to_string()
            }),
            _ => None,
        };
        Self::from_parts(chord.mods, Some(key), text.as_deref())
    }

    pub fn from_parts(mods: u8, key: Option<&str>, text: Option<&str>) -> Option<Self> {
        let shift = mods & MOD_SHIFT != 0;
        let alt = mods & MOD_ALT != 0;
        let ctrl = mods & MOD_CTRL != 0;
        let cmd = mods & MOD_CMD != 0;
        if cmd && !ctrl && !alt && !shift {
            match key {
                Some("a") => return Some(Self::SelectAll),
                Some("x") => return Some(Self::Cut),
                _ => {}
            }
        }
        Some(match key {
            Some("enter") => {
                if shift {
                    Self::Newline
                } else {
                    Self::Submit
                }
            }
            Some("escape") => Self::Cancel,
            Some("backspace") => Self::Backspace {
                word: alt,
                to_line_start: cmd,
            },
            Some("delete") => Self::Delete,
            Some("left") => Self::Left {
                word: alt,
                to_line_start: cmd,
            },
            Some("right") => Self::Right {
                word: alt,
                to_line_end: cmd,
            },
            Some("up") => Self::Up,
            Some("down") => Self::Down,
            Some("home") => Self::Home,
            Some("end") => Self::End,
            _ => match text {
                Some(t) if !cmd && !ctrl && !t.is_empty() => Self::Text(t.to_string()),
                _ => return None,
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AreaOutcome {
    Changed,
    Moved,
    Unchanged,
    Submit,
    Cancel,
    Cut(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisualRow {
    pub start: usize,
    pub end: usize,
}

impl VisualRow {
    pub fn range(self) -> Range<usize> {
        self.start..self.end
    }

    pub fn slice(self, text: &str) -> &str {
        &text[self.start..self.end]
    }

    pub fn is_empty(self) -> bool {
        self.start == self.end
    }
}

#[derive(Debug, Clone)]
pub struct TextArea {
    text: String,
    cursor: usize,
    all_selected: bool,
    max_chars: usize,
    preferred_x: Option<f32>,
}

impl TextArea {
    pub fn new(initial: &str, max_chars: usize) -> Self {
        Self {
            cursor: initial.len(),
            all_selected: !initial.is_empty(),
            text: initial.to_string(),
            max_chars,
            preferred_x: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_all_selected(&self) -> bool {
        self.all_selected
    }

    pub fn select_all(&mut self) {
        if !self.text.is_empty() {
            self.all_selected = true;
            self.cursor = self.text.len();
            self.preferred_x = None;
        }
    }

    pub fn deselect(&mut self) {
        self.all_selected = false;
    }

    pub fn insert(&mut self, s: &str) -> bool {
        let clean = normalize_insert(s);
        if clean.is_empty() {
            return false;
        }
        if self.all_selected {
            let to_add: String = clean.chars().take(self.max_chars).collect();
            if to_add.is_empty() && self.text.is_empty() {
                self.all_selected = false;
                return false;
            }
            self.text = to_add;
            self.cursor = self.text.len();
            self.all_selected = false;
            self.preferred_x = None;
            return true;
        }
        let avail = self.max_chars.saturating_sub(self.text.chars().count());
        if avail == 0 {
            return false;
        }
        let to_add: String = clean.chars().take(avail).collect();
        self.text.insert_str(self.cursor, &to_add);
        self.cursor += to_add.len();
        self.preferred_x = None;
        true
    }

    pub fn layout(&self, width: f32, measure: impl Fn(&str) -> f32) -> Vec<VisualRow> {
        let mut rows = Vec::new();
        let mut line_start = 0;
        loop {
            let line_end = match self.text[line_start..].find('\n') {
                Some(rel) => line_start + rel,
                None => self.text.len(),
            };
            wrap_line(&self.text, line_start, line_end, width, &measure, &mut rows);
            if line_end == self.text.len() {
                break;
            }
            line_start = line_end + 1;
        }
        rows
    }

    pub fn cursor_position(
        &self,
        rows: &[VisualRow],
        measure: impl Fn(&str) -> f32,
    ) -> (usize, f32) {
        if rows.is_empty() {
            return (0, 0.0);
        }
        let row_idx = self.row_index_for_cursor(rows);
        let row = rows[row_idx];
        let clamped = self.cursor.clamp(row.start, row.end);
        let x = if clamped == row.start {
            0.0
        } else {
            measure(&self.text[row.start..clamped])
        };
        (row_idx, x)
    }

    pub fn apply(
        &mut self,
        key: &AreaKey,
        width: f32,
        measure: impl Fn(&str) -> f32,
    ) -> AreaOutcome {
        let before = (self.text.len(), self.cursor, self.all_selected);
        match key {
            AreaKey::Submit => return AreaOutcome::Submit,
            AreaKey::Cancel => return AreaOutcome::Cancel,
            AreaKey::Cut => {
                self.all_selected = false;
                self.cursor = 0;
                self.preferred_x = None;
                return AreaOutcome::Cut(std::mem::take(&mut self.text));
            }
            AreaKey::Newline => {
                return if self.insert("\n") {
                    AreaOutcome::Changed
                } else {
                    AreaOutcome::Unchanged
                };
            }
            AreaKey::Text(t) => {
                return if self.insert(t) {
                    AreaOutcome::Changed
                } else {
                    AreaOutcome::Unchanged
                };
            }
            AreaKey::SelectAll => self.select_all(),
            AreaKey::Backspace {
                word,
                to_line_start,
            } => self.backspace(*word, *to_line_start, width, &measure),
            AreaKey::Delete => self.delete_forward(),
            AreaKey::Left {
                word,
                to_line_start,
            } => self.move_left(*word, *to_line_start, width, &measure),
            AreaKey::Right { word, to_line_end } => {
                self.move_right(*word, *to_line_end, width, &measure)
            }
            AreaKey::Home => self.move_to_row_start(width, &measure),
            AreaKey::End => self.move_to_row_end(width, &measure),
            AreaKey::Up => self.move_vertical(-1, width, &measure),
            AreaKey::Down => self.move_vertical(1, width, &measure),
        }
        if self.text.len() != before.0 {
            AreaOutcome::Changed
        } else if (self.cursor, self.all_selected) != (before.1, before.2) {
            AreaOutcome::Moved
        } else {
            AreaOutcome::Unchanged
        }
    }

    fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.all_selected = false;
        self.preferred_x = None;
    }

    fn backspace(
        &mut self,
        word: bool,
        to_line_start: bool,
        width: f32,
        measure: &impl Fn(&str) -> f32,
    ) {
        self.preferred_x = None;
        if self.all_selected {
            self.clear();
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let target = if to_line_start {
            let rows = self.layout(width, measure);
            let row_idx = self.row_index_for_cursor(&rows);
            let row_start = rows[row_idx].start;
            if row_start < self.cursor {
                row_start
            } else {
                prev_boundary(&self.text, self.cursor)
            }
        } else if word {
            word_backspace_target(&self.text, self.cursor)
        } else {
            prev_boundary(&self.text, self.cursor)
        };
        self.text.drain(target..self.cursor);
        self.cursor = target;
    }

    fn delete_forward(&mut self) {
        self.preferred_x = None;
        if self.all_selected {
            self.clear();
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        let next = next_boundary(&self.text, self.cursor);
        self.text.drain(self.cursor..next);
    }

    fn move_left(
        &mut self,
        word: bool,
        to_line_start: bool,
        width: f32,
        measure: &impl Fn(&str) -> f32,
    ) {
        if to_line_start {
            self.move_to_row_start(width, measure);
            return;
        }
        self.all_selected = false;
        self.preferred_x = None;
        self.cursor = if word {
            word_left(&self.text, self.cursor)
        } else {
            prev_boundary(&self.text, self.cursor)
        };
    }

    fn move_right(
        &mut self,
        word: bool,
        to_line_end: bool,
        width: f32,
        measure: &impl Fn(&str) -> f32,
    ) {
        if to_line_end {
            self.move_to_row_end(width, measure);
            return;
        }
        self.all_selected = false;
        self.preferred_x = None;
        self.cursor = if word {
            word_right(&self.text, self.cursor)
        } else {
            next_boundary(&self.text, self.cursor)
        };
    }

    fn move_to_row_start(&mut self, width: f32, measure: &impl Fn(&str) -> f32) {
        self.all_selected = false;
        self.preferred_x = None;
        let rows = self.layout(width, measure);
        let row_idx = self.row_index_for_cursor(&rows);
        self.cursor = rows[row_idx].start;
    }

    fn move_to_row_end(&mut self, width: f32, measure: &impl Fn(&str) -> f32) {
        self.all_selected = false;
        self.preferred_x = None;
        let rows = self.layout(width, measure);
        let row_idx = self.row_index_for_cursor(&rows);
        self.cursor = self.row_cursor_end(&rows, row_idx);
    }

    fn move_vertical(&mut self, delta: isize, width: f32, measure: &impl Fn(&str) -> f32) {
        self.all_selected = false;
        let rows = self.layout(width, measure);
        let (row_idx, current_x) = self.cursor_position(&rows, measure);
        if delta < 0 && row_idx == 0 {
            self.cursor = 0;
            self.preferred_x = None;
            return;
        }
        if delta > 0 && row_idx + 1 >= rows.len() {
            self.cursor = self.text.len();
            self.preferred_x = None;
            return;
        }
        let target_x = *self.preferred_x.get_or_insert(current_x);
        let target_row = (row_idx as isize + delta) as usize;
        let max_end = self.row_cursor_end(&rows, target_row);
        self.cursor = byte_at_x(
            &self.text,
            rows[target_row].start,
            max_end,
            target_x,
            measure,
        );
    }

    fn row_index_for_cursor(&self, rows: &[VisualRow]) -> usize {
        if rows.is_empty() {
            return 0;
        }
        for (i, row) in rows.iter().enumerate() {
            if let Some(next) = rows.get(i + 1)
                && self.cursor >= next.start
            {
                continue;
            }
            if self.cursor <= row.end {
                return i;
            }
        }
        rows.len() - 1
    }

    fn row_cursor_end(&self, rows: &[VisualRow], row_idx: usize) -> usize {
        let row = rows[row_idx];
        if let Some(next) = rows.get(row_idx + 1)
            && next.start == row.end
            && row.end > row.start
        {
            return prev_boundary(&self.text, row.end);
        }
        row.end
    }
}

fn normalize_insert(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\n' => out.push('\n'),
            '\t' => out.push_str("    "),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn wrap_line(
    text: &str,
    line_start: usize,
    line_end: usize,
    width: f32,
    measure: &impl Fn(&str) -> f32,
    rows: &mut Vec<VisualRow>,
) {
    if line_start == line_end {
        rows.push(VisualRow {
            start: line_start,
            end: line_end,
        });
        return;
    }

    let mut pos = line_start;
    loop {
        let mut fit_end = pos;
        let mut last_space = None;
        let mut overflow_space = None;

        for (rel, ch) in text[pos..line_end].char_indices() {
            let char_start = pos + rel;
            let char_end = char_start + ch.len_utf8();
            if measure(&text[pos..char_end]) <= width {
                fit_end = char_end;
                if ch == ' ' {
                    last_space = Some(char_start);
                }
            } else {
                if ch == ' ' && fit_end > pos {
                    overflow_space = Some(char_start);
                }
                break;
            }
        }

        if fit_end == line_end {
            rows.push(VisualRow {
                start: pos,
                end: line_end,
            });
            return;
        }

        if let Some(space_at) = overflow_space.or(last_space) {
            rows.push(VisualRow {
                start: pos,
                end: space_at,
            });
            pos = space_at + 1;
            if pos == line_end {
                rows.push(VisualRow {
                    start: line_end,
                    end: line_end,
                });
                return;
            }
        } else {
            let break_at = if fit_end > pos {
                fit_end
            } else {
                next_boundary(text, pos)
            };
            rows.push(VisualRow {
                start: pos,
                end: break_at,
            });
            pos = break_at;
            if pos >= line_end {
                return;
            }
        }
    }
}

fn byte_at_x(
    text: &str,
    row_start: usize,
    max_end: usize,
    target_x: f32,
    measure: &impl Fn(&str) -> f32,
) -> usize {
    let mut best_idx = row_start;
    let mut best_dist = target_x.abs();
    if target_x <= 0.0 || row_start >= max_end {
        return row_start;
    }
    for (rel, ch) in text[row_start..max_end].char_indices() {
        let char_end = row_start + rel + ch.len_utf8();
        let x = measure(&text[row_start..char_end]);
        let dist = (x - target_x).abs();
        if dist < best_dist {
            best_dist = dist;
            best_idx = char_end;
        }
        if x >= target_x {
            break;
        }
    }
    best_idx
}

fn word_backspace_target(text: &str, cursor: usize) -> usize {
    let prev = prev_boundary(text, cursor);
    if &text[prev..cursor] == "\n" {
        return prev;
    }
    let mut i = cursor;
    while i > 0 {
        let p = prev_boundary(text, i);
        let ch = &text[p..i];
        if ch == "\n" || !ch.chars().all(char::is_whitespace) {
            break;
        }
        i = p;
    }
    while i > 0 {
        let p = prev_boundary(text, i);
        let ch = &text[p..i];
        if ch == "\n" || ch.chars().all(char::is_whitespace) {
            break;
        }
        i = p;
    }
    i
}

fn word_left(text: &str, cursor: usize) -> usize {
    let mut i = cursor;
    while i > 0 {
        let p = prev_boundary(text, i);
        if !text[p..i].chars().all(char::is_whitespace) {
            break;
        }
        i = p;
    }
    while i > 0 {
        let p = prev_boundary(text, i);
        if text[p..i].chars().all(char::is_whitespace) {
            break;
        }
        i = p;
    }
    i
}

fn word_right(text: &str, cursor: usize) -> usize {
    let mut i = cursor;
    while i < text.len() {
        let n = next_boundary(text, i);
        if !text[i..n].chars().all(char::is_whitespace) {
            break;
        }
        i = n;
    }
    while i < text.len() {
        let n = next_boundary(text, i);
        if text[i..n].chars().all(char::is_whitespace) {
            break;
        }
        i = n;
    }
    i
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

#[cfg(test)]
mod tests {
    use super::*;

    fn mono(s: &str) -> f32 {
        s.chars().count() as f32
    }

    fn row_slices<'a>(text: &'a str, rows: &[VisualRow]) -> Vec<&'a str> {
        rows.iter().map(|r| r.slice(text)).collect()
    }

    #[test]
    fn insert_newlines_crlf_tabs_and_max_chars() {
        let mut ta = TextArea::new("", 20);
        assert!(!ta.is_all_selected());
        assert!(ta.insert("a\r\nb\rc\td\x07"));
        assert_eq!(ta.text(), "a\nb\nc    d");
        assert_eq!(ta.cursor(), ta.text().len());

        assert!(!ta.insert("\x07\x1b"));
        assert_eq!(ta.text(), "a\nb\nc    d");

        let mut capped = TextArea::new("ab", 5);
        capped.deselect();
        assert!(capped.insert("c\r\ndef"));
        assert_eq!(capped.text(), "abc\nd");
        assert_eq!(capped.text().chars().count(), 5);
        assert!(!capped.insert("z"));
        assert_eq!(
            capped.apply(&AreaKey::Newline, 10.0, mono),
            AreaOutcome::Unchanged
        );

        let mut tab_cap = TextArea::new("ab", 4);
        tab_cap.deselect();
        assert!(tab_cap.insert("\t"));
        assert_eq!(tab_cap.text(), "ab  ");
        assert_eq!(tab_cap.text().chars().count(), 4);
    }

    #[test]
    fn select_all_replace_and_cut() {
        let mut ta = TextArea::new("texto previo", 100);
        assert!(ta.is_all_selected());
        assert_eq!(
            ta.apply(&AreaKey::Text("nuevo".into()), 20.0, mono),
            AreaOutcome::Changed
        );
        assert_eq!(ta.text(), "nuevo");
        assert!(!ta.is_all_selected());
        assert_eq!(ta.cursor(), 5);

        assert_eq!(
            ta.apply(&AreaKey::Newline, 20.0, mono),
            AreaOutcome::Changed
        );
        assert!(ta.insert("línea 2"));
        assert_eq!(ta.text(), "nuevo\nlínea 2");

        assert_eq!(
            ta.apply(&AreaKey::SelectAll, 20.0, mono),
            AreaOutcome::Moved
        );
        assert!(ta.is_all_selected());
        assert_eq!(
            ta.apply(&AreaKey::SelectAll, 20.0, mono),
            AreaOutcome::Unchanged
        );

        assert_eq!(
            ta.apply(&AreaKey::Cut, 20.0, mono),
            AreaOutcome::Cut("nuevo\nlínea 2".into())
        );
        assert_eq!(ta.text(), "");
        assert_eq!(ta.cursor(), 0);
        assert!(!ta.is_all_selected());

        assert_eq!(
            ta.apply(&AreaKey::SelectAll, 20.0, mono),
            AreaOutcome::Unchanged
        );
    }

    #[test]
    fn backspace_char_word_line_and_newline() {
        let mut ta = TextArea::new("uno dos\ntres cuatro", 100);
        ta.deselect();

        assert_eq!(
            ta.apply(
                &AreaKey::Backspace {
                    word: false,
                    to_line_start: false,
                },
                40.0,
                mono,
            ),
            AreaOutcome::Changed
        );
        assert_eq!(ta.text(), "uno dos\ntres cuatr");

        assert_eq!(
            ta.apply(
                &AreaKey::Backspace {
                    word: true,
                    to_line_start: false,
                },
                40.0,
                mono,
            ),
            AreaOutcome::Changed
        );
        assert_eq!(ta.text(), "uno dos\ntres ");

        assert_eq!(
            ta.apply(
                &AreaKey::Backspace {
                    word: false,
                    to_line_start: true,
                },
                40.0,
                mono,
            ),
            AreaOutcome::Changed
        );
        assert_eq!(ta.text(), "uno dos\n");
        assert_eq!(ta.cursor(), 8);

        assert_eq!(
            ta.apply(
                &AreaKey::Backspace {
                    word: false,
                    to_line_start: false,
                },
                40.0,
                mono,
            ),
            AreaOutcome::Changed
        );
        assert_eq!(ta.text(), "uno dos");
        assert_eq!(ta.cursor(), 7);

        let mut at_nl = TextArea::new("alfa\nbeta", 100);
        at_nl.deselect();
        for _ in 0..4 {
            at_nl.apply(
                &AreaKey::Left {
                    word: false,
                    to_line_start: false,
                },
                40.0,
                mono,
            );
        }
        assert_eq!(at_nl.cursor(), 5);
        assert_eq!(
            at_nl.apply(
                &AreaKey::Backspace {
                    word: true,
                    to_line_start: false,
                },
                40.0,
                mono,
            ),
            AreaOutcome::Changed
        );
        assert_eq!(at_nl.text(), "alfabeta");
        assert_eq!(at_nl.cursor(), 4);

        let mut cmd_at_nl = TextArea::new("alfa\nbeta", 100);
        cmd_at_nl.deselect();
        cmd_at_nl.apply(&AreaKey::Home, 40.0, mono);
        assert_eq!(cmd_at_nl.cursor(), 5);
        assert_eq!(
            cmd_at_nl.apply(
                &AreaKey::Backspace {
                    word: false,
                    to_line_start: true,
                },
                40.0,
                mono,
            ),
            AreaOutcome::Changed
        );
        assert_eq!(cmd_at_nl.text(), "alfabeta");
        assert_eq!(cmd_at_nl.cursor(), 4);

        let mut utf8 = TextArea::new("añ\nb", 100);
        utf8.deselect();
        utf8.apply(
            &AreaKey::Left {
                word: false,
                to_line_start: false,
            },
            40.0,
            mono,
        );
        utf8.apply(
            &AreaKey::Left {
                word: false,
                to_line_start: false,
            },
            40.0,
            mono,
        );
        assert_eq!(
            utf8.apply(&AreaKey::Delete, 40.0, mono),
            AreaOutcome::Changed
        );
        assert_eq!(utf8.text(), "añb");
    }

    #[test]
    fn layout_wrap_words_long_word_empty_lines_and_empty_text() {
        let empty = TextArea::new("", 100);
        let rows = empty.layout(10.0, mono);
        assert_eq!(rows, vec![VisualRow { start: 0, end: 0 }]);
        assert_eq!(empty.cursor_position(&rows, mono), (0, 0.0));

        let wrapped = TextArea::new("hola mundo cruel", 100);
        let rows = wrapped.layout(10.0, mono);
        assert_eq!(
            row_slices(wrapped.text(), &rows),
            vec!["hola mundo", "cruel"]
        );

        let exact = TextArea::new("uno dos tres", 100);
        let rows = exact.layout(7.0, mono);
        assert_eq!(row_slices(exact.text(), &rows), vec!["uno dos", "tres"]);

        let long_word = TextArea::new("abcdefghij", 100);
        let rows = long_word.layout(4.0, mono);
        assert_eq!(
            row_slices(long_word.text(), &rows),
            vec!["abcd", "efgh", "ij"]
        );

        let mixed = TextArea::new("hi supercalifragilistic ok", 100);
        let rows = mixed.layout(6.0, mono);
        assert_eq!(
            row_slices(mixed.text(), &rows),
            vec!["hi", "superc", "alifra", "gilist", "ic ok"]
        );

        let blanks = TextArea::new("a\n\nb\n", 100);
        let rows = blanks.layout(10.0, mono);
        assert_eq!(row_slices(blanks.text(), &rows), vec!["a", "", "b", ""]);
        assert_eq!(rows[1], VisualRow { start: 2, end: 2 });
        assert_eq!(rows[3], VisualRow { start: 5, end: 5 });
        assert_eq!(blanks.cursor_position(&rows, mono), (3, 0.0));
    }

    #[test]
    fn up_down_visual_and_real_lines_preserve_preferred_x() {
        let mut ta = TextArea::new("abcdef\nxy\n123456", 100);
        ta.deselect();
        ta.apply(&AreaKey::Up, 10.0, mono);
        ta.apply(&AreaKey::Up, 10.0, mono);
        let rows = ta.layout(10.0, mono);
        assert_eq!(ta.cursor_position(&rows, mono), (0, 6.0));

        ta.apply(
            &AreaKey::Left {
                word: false,
                to_line_start: false,
            },
            10.0,
            mono,
        );
        assert_eq!(ta.cursor_position(&rows, mono), (0, 5.0));

        assert_eq!(ta.apply(&AreaKey::Down, 10.0, mono), AreaOutcome::Moved);
        assert_eq!(ta.cursor_position(&rows, mono), (1, 2.0));

        assert_eq!(ta.apply(&AreaKey::Down, 10.0, mono), AreaOutcome::Moved);
        assert_eq!(ta.cursor_position(&rows, mono), (2, 5.0));

        assert_eq!(ta.apply(&AreaKey::Up, 10.0, mono), AreaOutcome::Moved);
        assert_eq!(ta.cursor_position(&rows, mono), (1, 2.0));

        assert_eq!(ta.apply(&AreaKey::Up, 10.0, mono), AreaOutcome::Moved);
        assert_eq!(ta.cursor_position(&rows, mono), (0, 5.0));

        assert_eq!(ta.apply(&AreaKey::Up, 10.0, mono), AreaOutcome::Moved);
        assert_eq!(ta.cursor(), 0);
        assert_eq!(ta.apply(&AreaKey::Up, 10.0, mono), AreaOutcome::Unchanged);

        let mut wrapped = TextArea::new("uno dos tres cuatro", 100);
        wrapped.deselect();
        let w = 8.0;
        let wrows = wrapped.layout(w, mono);
        assert_eq!(
            row_slices(wrapped.text(), &wrows),
            vec!["uno dos", "tres", "cuatro"]
        );
        assert_eq!(wrapped.cursor_position(&wrows, mono), (2, 6.0));

        wrapped.apply(&AreaKey::Up, w, mono);
        assert_eq!(wrapped.cursor_position(&wrows, mono), (1, 4.0));

        wrapped.apply(&AreaKey::Up, w, mono);
        assert_eq!(wrapped.cursor_position(&wrows, mono), (0, 6.0));

        wrapped.apply(&AreaKey::Down, w, mono);
        assert_eq!(wrapped.cursor_position(&wrows, mono), (1, 4.0));

        wrapped.apply(&AreaKey::Down, w, mono);
        assert_eq!(wrapped.cursor_position(&wrows, mono), (2, 6.0));

        assert_eq!(
            wrapped.apply(&AreaKey::Down, w, mono),
            AreaOutcome::Unchanged
        );

        wrapped.apply(&AreaKey::Home, w, mono);
        assert_eq!(wrapped.cursor_position(&wrows, mono), (2, 0.0));
        assert_eq!(wrapped.apply(&AreaKey::Down, w, mono), AreaOutcome::Moved);
        assert_eq!(wrapped.cursor(), wrapped.text().len());
    }

    #[test]
    fn home_end_and_cmd_arrows_on_visual_rows() {
        let mut ta = TextArea::new("hola mundo bonito", 100);
        ta.deselect();
        let w = 6.0;
        let rows = ta.layout(w, mono);
        assert_eq!(
            row_slices(ta.text(), &rows),
            vec!["hola", "mundo", "bonito"]
        );

        ta.apply(&AreaKey::Up, w, mono);
        assert_eq!(ta.cursor_position(&rows, mono), (1, 5.0));

        assert_eq!(ta.apply(&AreaKey::Home, w, mono), AreaOutcome::Moved);
        assert_eq!(ta.cursor(), rows[1].start);
        assert_eq!(ta.cursor_position(&rows, mono), (1, 0.0));

        assert_eq!(ta.apply(&AreaKey::End, w, mono), AreaOutcome::Moved);
        assert_eq!(ta.cursor(), rows[1].end);
        assert_eq!(ta.cursor_position(&rows, mono), (1, 5.0));

        assert_eq!(
            ta.apply(
                &AreaKey::Left {
                    word: false,
                    to_line_start: true,
                },
                w,
                mono,
            ),
            AreaOutcome::Moved
        );
        assert_eq!(ta.cursor(), rows[1].start);

        assert_eq!(
            ta.apply(
                &AreaKey::Right {
                    word: false,
                    to_line_end: true,
                },
                w,
                mono,
            ),
            AreaOutcome::Moved
        );
        assert_eq!(ta.cursor(), rows[1].end);

        let mut chars = TextArea::new("abcdefgh", 100);
        chars.deselect();
        let crows = chars.layout(4.0, mono);
        assert_eq!(row_slices(chars.text(), &crows), vec!["abcd", "efgh"]);
        chars.apply(&AreaKey::Up, 4.0, mono);
        chars.apply(&AreaKey::Home, 4.0, mono);
        assert_eq!(chars.cursor_position(&crows, mono), (0, 0.0));
        chars.apply(&AreaKey::End, 4.0, mono);
        assert_eq!(chars.cursor_position(&crows, mono), (0, 3.0));
    }

    #[test]
    fn word_navigation_and_submit_cancel() {
        let mut ta = TextArea::new("uno dos\ntres", 100);
        ta.deselect();
        assert_eq!(ta.apply(&AreaKey::Submit, 20.0, mono), AreaOutcome::Submit);
        assert_eq!(ta.apply(&AreaKey::Cancel, 20.0, mono), AreaOutcome::Cancel);

        ta.apply(
            &AreaKey::Left {
                word: true,
                to_line_start: false,
            },
            20.0,
            mono,
        );
        assert_eq!(ta.cursor(), 8);
        ta.apply(
            &AreaKey::Left {
                word: true,
                to_line_start: false,
            },
            20.0,
            mono,
        );
        assert_eq!(ta.cursor(), 4);
        ta.apply(
            &AreaKey::Right {
                word: true,
                to_line_end: false,
            },
            20.0,
            mono,
        );
        assert_eq!(ta.cursor(), 7);
        ta.apply(
            &AreaKey::Right {
                word: true,
                to_line_end: false,
            },
            20.0,
            mono,
        );
        assert_eq!(ta.cursor(), 12);
    }

    #[test]
    fn area_key_from_parts() {
        assert_eq!(
            AreaKey::from_parts(0, Some("enter"), Some("\r")),
            Some(AreaKey::Submit)
        );
        assert_eq!(
            AreaKey::from_parts(MOD_SHIFT, Some("enter"), Some("\r")),
            Some(AreaKey::Newline)
        );
        assert_eq!(
            AreaKey::from_parts(0, Some("escape"), None),
            Some(AreaKey::Cancel)
        );
        assert_eq!(
            AreaKey::from_parts(0, Some("backspace"), None),
            Some(AreaKey::Backspace {
                word: false,
                to_line_start: false,
            })
        );
        assert_eq!(
            AreaKey::from_parts(MOD_ALT, Some("backspace"), None),
            Some(AreaKey::Backspace {
                word: true,
                to_line_start: false,
            })
        );
        assert_eq!(
            AreaKey::from_parts(MOD_CMD, Some("backspace"), None),
            Some(AreaKey::Backspace {
                word: false,
                to_line_start: true,
            })
        );
        assert_eq!(
            AreaKey::from_parts(0, Some("delete"), None),
            Some(AreaKey::Delete)
        );
        assert_eq!(
            AreaKey::from_parts(0, Some("left"), None),
            Some(AreaKey::Left {
                word: false,
                to_line_start: false,
            })
        );
        assert_eq!(
            AreaKey::from_parts(MOD_ALT, Some("left"), None),
            Some(AreaKey::Left {
                word: true,
                to_line_start: false,
            })
        );
        assert_eq!(
            AreaKey::from_parts(MOD_CMD, Some("left"), None),
            Some(AreaKey::Left {
                word: false,
                to_line_start: true,
            })
        );
        assert_eq!(
            AreaKey::from_parts(0, Some("right"), None),
            Some(AreaKey::Right {
                word: false,
                to_line_end: false,
            })
        );
        assert_eq!(
            AreaKey::from_parts(MOD_ALT, Some("right"), None),
            Some(AreaKey::Right {
                word: true,
                to_line_end: false,
            })
        );
        assert_eq!(
            AreaKey::from_parts(MOD_CMD, Some("right"), None),
            Some(AreaKey::Right {
                word: false,
                to_line_end: true,
            })
        );
        assert_eq!(AreaKey::from_parts(0, Some("up"), None), Some(AreaKey::Up));
        assert_eq!(
            AreaKey::from_parts(0, Some("down"), None),
            Some(AreaKey::Down)
        );
        assert_eq!(
            AreaKey::from_parts(0, Some("home"), None),
            Some(AreaKey::Home)
        );
        assert_eq!(
            AreaKey::from_parts(0, Some("end"), None),
            Some(AreaKey::End)
        );
        assert_eq!(
            AreaKey::from_parts(MOD_CMD, Some("a"), Some("a")),
            Some(AreaKey::SelectAll)
        );
        assert_eq!(
            AreaKey::from_parts(MOD_CMD, Some("x"), Some("x")),
            Some(AreaKey::Cut)
        );
        assert_eq!(
            AreaKey::from_parts(0, Some("a"), Some("a")),
            Some(AreaKey::Text("a".into()))
        );
        assert_eq!(
            AreaKey::from_parts(MOD_SHIFT, Some("a"), Some("A")),
            Some(AreaKey::Text("A".into()))
        );
        assert_eq!(
            AreaKey::from_parts(MOD_ALT, Some("n"), Some("ñ")),
            Some(AreaKey::Text("ñ".into()))
        );
        assert_eq!(AreaKey::from_parts(MOD_CMD, Some("v"), Some("v")), None);
        assert_eq!(AreaKey::from_parts(MOD_CTRL, Some("a"), Some("a")), None);
        assert_eq!(
            AreaKey::from_parts(MOD_CMD | MOD_SHIFT, Some("a"), Some("A")),
            None
        );
        assert_eq!(AreaKey::from_parts(0, Some("pageup"), None), None);
        assert_eq!(AreaKey::from_parts(0, None, Some("")), None);

        let from_chord = |s: &str| AreaKey::from_chord(&Chord::parse(s).unwrap());
        assert_eq!(from_chord("enter"), Some(AreaKey::Submit));
        assert_eq!(from_chord("shift+enter"), Some(AreaKey::Newline));
        assert_eq!(from_chord("cmd+a"), Some(AreaKey::SelectAll));
        assert_eq!(from_chord("cmd+x"), Some(AreaKey::Cut));
        assert_eq!(from_chord("space"), Some(AreaKey::Text(" ".into())));
        assert_eq!(from_chord("tab"), Some(AreaKey::Text("\t".into())));
    }

    #[test]
    fn wrap_long_paragraph_measures_linearly() {
        let mut text = String::with_capacity(20_000);
        while text.len() < 20_000 {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str("abcdef");
        }
        text.truncate(20_000);

        let measured_chars = std::cell::Cell::new(0usize);
        let measure = |s: &str| {
            let count = s.chars().count();
            measured_chars.set(measured_chars.get() + count);
            count as f32
        };

        let ta = TextArea::new(&text, 20_000);
        let rows = ta.layout(60.0, measure);
        assert!(!rows.is_empty());
        assert!(measured_chars.get() < 2_000_000);
    }

    #[test]
    fn wrap_line_edge_cases() {
        let exact = TextArea::new("abcdef", 100);
        let rows = exact.layout(6.0, mono);
        assert_eq!(row_slices(exact.text(), &rows), vec!["abcdef"]);

        let exact_trailing_space = TextArea::new("abc ", 100);
        let rows = exact_trailing_space.layout(4.0, mono);
        assert_eq!(row_slices(exact_trailing_space.text(), &rows), vec!["abc "]);

        let space_at_border = TextArea::new("abc def", 100);
        let rows = space_at_border.layout(4.0, mono);
        assert_eq!(
            row_slices(space_at_border.text(), &rows),
            vec!["abc", "def"]
        );

        let space_after_border = TextArea::new("abcd ef", 100);
        let rows = space_after_border.layout(4.0, mono);
        assert_eq!(
            row_slices(space_after_border.text(), &rows),
            vec!["abcd", "ef"]
        );

        let trailing_space_overflow = TextArea::new("abcd ", 100);
        let rows = trailing_space_overflow.layout(4.0, mono);
        assert_eq!(
            row_slices(trailing_space_overflow.text(), &rows),
            vec!["abcd", ""]
        );

        let long_word = TextArea::new("superlarga", 100);
        let rows = long_word.layout(4.0, mono);
        assert_eq!(
            row_slices(long_word.text(), &rows),
            vec!["supe", "rlar", "ga"]
        );

        let tiny_width = TextArea::new("ab", 100);
        let rows = tiny_width.layout(0.5, mono);
        assert_eq!(row_slices(tiny_width.text(), &rows), vec!["a", "b"]);

        let unicode_words = TextArea::new("niño 🚀🔥 fin", 100);
        let rows = unicode_words.layout(6.0, mono);
        assert_eq!(
            row_slices(unicode_words.text(), &rows),
            vec!["niño", "🚀🔥 fin"]
        );

        let unicode_long = TextArea::new("añ🚀🔥ñ", 100);
        let rows = unicode_long.layout(2.0, mono);
        assert_eq!(
            row_slices(unicode_long.text(), &rows),
            vec!["añ", "🚀🔥", "ñ"]
        );
    }
}
