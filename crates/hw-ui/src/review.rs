use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hw_core::diff::{DiffLine, FileDiff, LineKind, parse_file_diff};
use hw_core::git::{
    ChangeKind, ChangedFile, DiffTarget, changed_files_args, diff_attributes, file_diff_args,
    function_name_args, parse_changed_files, parse_untracked_files, untracked_files_args,
};
use hw_core::paths::{diff_attributes_file, home};
use hw_core::{
    Importance, MainScreen, NoteSide, PaneCtx, PaneId, ReviewNote, ReviewTarget, Session, Task,
    TaskId,
};
use hw_term::CommandSpec;

use crate::editor::OpenRequest;
use crate::note_editor::note_anchor;
use crate::review_rows::{RowKind, RowNote, RowScroll, VisualRow, number_digits, visual_rows};
use crate::task_launch::{StepResult, git_env};
use crate::{App, keys};

const REVIEW_TIMEOUT: Duration = Duration::from_secs(30);
const QUOTE_COMPARE_CHARS: usize = 300;
const CHANGE_CONTEXT_ROWS: usize = 3;
pub(crate) const PROJECT_DIR_MISSING: &str = "No se encuentra la carpeta del proyecto";
const NO_TASK_TOAST: &str =
    "Son los cambios del proyecto: aquí no hay tarea que comentar ni mergear";

pub(crate) const REVIEW_KEYS: &[(&str, &str)] = &[
    ("↑↓  jk", "Mover la línea actual"),
    ("n  p", "Cambio siguiente o anterior"),
    ("←→", "Archivo anterior o siguiente"),
    ("m", "Marcar el archivo como visto y pasar al siguiente"),
    ("e", "Abrir el archivo en el editor, en la línea actual"),
    ("Espacio  ⇧Espacio", "Página siguiente o anterior"),
    ("g  G", "Ir al inicio o al final"),
    ("↩  c", "Comentar la línea actual"),
    ("⌫  d", "Borrar el comentario pendiente de la línea"),
    ("s", "Enviar los comentarios al agente"),
    ("M", "Aprobar y mergear el PR"),
    ("r", "Actualizar los cambios"),
    ("b", "Sumar o quitar los commits sin subir"),
    ("Esc  q", "Cerrar el visor"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileMark {
    pub kind: ChangeKind,
    pub added: Option<u32>,
    pub removed: Option<u32>,
    pub len: Option<u64>,
    pub modified: Option<SystemTime>,
}

pub(crate) fn file_mark(file: &ChangedFile, meta: Option<&std::fs::Metadata>) -> FileMark {
    FileMark {
        kind: file.kind,
        added: file.added,
        removed: file.removed,
        len: meta.map(std::fs::Metadata::len),
        modified: meta.and_then(|m| m.modified().ok()),
    }
}

pub(crate) type SeenFiles = HashMap<String, FileMark>;

pub(crate) fn prune_seen(
    seen: &mut SeenFiles,
    files: &[ChangedFile],
    mark_of: impl Fn(&ChangedFile) -> FileMark,
) -> bool {
    if seen.is_empty() {
        return false;
    }
    let by_path: HashMap<&str, &ChangedFile> = files
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    let before = seen.len();
    seen.retain(|path, saved| {
        by_path
            .get(path.as_str())
            .is_some_and(|file| mark_of(file) == *saved)
    });
    seen.len() != before
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReviewKey {
    Close,
    File(isize),
    Change(isize),
    ToggleSeen,
    OpenEditor,
    Rows(isize),
    Page(isize),
    Top,
    Bottom,
    Refresh,
    Commits,
    Comment,
    DeleteNote,
    Send,
    Merge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeleteTarget {
    pub id: u64,
    pub off_diff_line: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoteDeleteStep {
    None,
    Confirm { id: u64, off_diff_line: Option<u32> },
    Delete(u64),
}

pub(crate) fn delete_note_target(
    notes: &[&ReviewNote],
    path: &str,
    diff: Option<&FileDiff>,
    cursor: Option<(NoteSide, u32)>,
) -> Option<DeleteTarget> {
    if let Some((side, line)) = cursor
        && let Some(note) = notes
            .iter()
            .filter(|n| n.sent.is_none() && n.path == path && n.side == side && n.line == line)
            .max_by_key(|n| n.id)
    {
        return Some(DeleteTarget {
            id: note.id,
            off_diff_line: None,
        });
    }
    let anchors = diff.map(diff_anchors).unwrap_or_default();
    notes
        .iter()
        .filter(|n| {
            n.sent.is_none() && n.path == path && !anchors.contains_key(&anchor_key(n.side, n.line))
        })
        .max_by_key(|n| (n.line, n.id))
        .map(|n| DeleteTarget {
            id: n.id,
            off_diff_line: Some(n.line),
        })
}

pub(crate) fn step_note_delete(
    pending_delete: &mut Option<u64>,
    target: Option<DeleteTarget>,
) -> NoteDeleteStep {
    let Some(target) = target else {
        *pending_delete = None;
        return NoteDeleteStep::None;
    };
    if *pending_delete == Some(target.id) {
        *pending_delete = None;
        NoteDeleteStep::Delete(target.id)
    } else {
        *pending_delete = Some(target.id);
        NoteDeleteStep::Confirm {
            id: target.id,
            off_diff_line: target.off_diff_line,
        }
    }
}

pub(crate) fn review_key(mods: u8, key: Option<&str>, text: Option<&str>) -> Option<ReviewKey> {
    if mods & (keys::MOD_CMD | keys::MOD_CTRL | keys::MOD_ALT) != 0 {
        return None;
    }
    if let Some(k) = key {
        match k {
            "escape" if mods == 0 => return Some(ReviewKey::Close),
            "up" if mods == 0 => return Some(ReviewKey::Rows(-1)),
            "down" if mods == 0 => return Some(ReviewKey::Rows(1)),
            "left" if mods == 0 => return Some(ReviewKey::File(-1)),
            "right" if mods == 0 => return Some(ReviewKey::File(1)),
            "pageup" if mods == 0 => return Some(ReviewKey::Page(-1)),
            "pagedown" if mods == 0 => return Some(ReviewKey::Page(1)),
            "home" if mods == 0 => return Some(ReviewKey::Top),
            "end" if mods == 0 => return Some(ReviewKey::Bottom),
            "enter" if mods == 0 => return Some(ReviewKey::Comment),
            "backspace" if mods == 0 => return Some(ReviewKey::DeleteNote),
            "space" => {
                return Some(if mods & keys::MOD_SHIFT != 0 {
                    ReviewKey::Page(-1)
                } else {
                    ReviewKey::Page(1)
                });
            }
            _ => {}
        }
    }
    match text {
        Some("q") => Some(ReviewKey::Close),
        Some("k") => Some(ReviewKey::Rows(-1)),
        Some("j") => Some(ReviewKey::Rows(1)),
        Some("p") => Some(ReviewKey::Change(-1)),
        Some("n") => Some(ReviewKey::Change(1)),
        Some("m") => Some(ReviewKey::ToggleSeen),
        Some("e") => Some(ReviewKey::OpenEditor),
        Some("M") => Some(ReviewKey::Merge),
        Some("g") => Some(ReviewKey::Top),
        Some("G") => Some(ReviewKey::Bottom),
        Some("r") => Some(ReviewKey::Refresh),
        Some("b") => Some(ReviewKey::Commits),
        Some("c") => Some(ReviewKey::Comment),
        Some("d") => Some(ReviewKey::DeleteNote),
        Some("s") => Some(ReviewKey::Send),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReviewCmd {
    Changed,
    Untracked,
    File(ChangedFile),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReviewStep {
    Ignored,
    Waiting,
    Updated,
    Load(ChangedFile),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ChangeMove {
    Moved,
    Load(ChangedFile),
    Loading,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RevealCursor {
    None,
    Line,
    Change,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitsToggle {
    Fixed,
    NoBase,
    On,
    Off,
}

pub(crate) struct ReviewState {
    pub target: ReviewTarget,
    pub workdir: PathBuf,
    pub base: Option<String>,
    own_base: bool,
    attributes: Option<String>,
    pub files: Vec<ChangedFile>,
    pub seen: SeenFiles,
    pub selected: usize,
    pub diff: Option<(String, FileDiff)>,
    loading_mark: Option<(String, FileMark)>,
    shown_mark: Option<(String, FileMark)>,
    pub loaded: bool,
    pub error: Option<String>,
    pub scroll: RowScroll,
    pub list_scroll: RowScroll,
    reveal: bool,
    cursor: Option<(usize, usize)>,
    reveal_cursor: RevealCursor,
    enter_at_end: Option<String>,
    diff_capacity: usize,
    rows: Vec<VisualRow>,
    rows_cols: Option<usize>,
    digits: usize,
    notes: Vec<ReviewNote>,
    pub pending_delete: Option<u64>,
    in_flight: HashMap<u64, ReviewCmd>,
    changed: Option<Vec<ChangedFile>>,
    untracked: Option<Vec<ChangedFile>>,
}

impl ReviewState {
    pub(crate) fn new(target: ReviewTarget, workdir: PathBuf, base: Option<String>) -> Self {
        let own_base = base.is_some();
        Self {
            target,
            workdir,
            base,
            own_base,
            attributes: None,
            files: Vec::new(),
            seen: SeenFiles::new(),
            selected: 0,
            diff: None,
            loading_mark: None,
            shown_mark: None,
            loaded: false,
            error: None,
            scroll: RowScroll::default(),
            list_scroll: RowScroll::default(),
            reveal: true,
            cursor: None,
            reveal_cursor: RevealCursor::None,
            enter_at_end: None,
            diff_capacity: 0,
            rows: Vec::new(),
            rows_cols: None,
            digits: 3,
            notes: Vec::new(),
            pending_delete: None,
            in_flight: HashMap::new(),
            changed: None,
            untracked: None,
        }
    }

    pub(crate) fn args(&self, cmd: &ReviewCmd) -> Vec<String> {
        let target = match self.base.as_deref() {
            Some(base) => DiffTarget::MergeBase(base),
            None => DiffTarget::Head,
        };
        match cmd {
            ReviewCmd::Changed => changed_files_args(target),
            ReviewCmd::Untracked => untracked_files_args(),
            ReviewCmd::File(file) => {
                let file_args = file_diff_args(target, file);
                if file.kind != ChangeKind::Untracked
                    && let Some(attrs) = self.attributes.as_deref()
                {
                    let mut args = function_name_args(attrs);
                    args.extend(file_args);
                    args
                } else {
                    file_args
                }
            }
        }
    }

    pub(crate) fn toggle_commits(&mut self, base: Option<String>) -> CommitsToggle {
        if self.own_base {
            return CommitsToggle::Fixed;
        }
        if self.base.is_some() {
            self.base = None;
            self.scroll.reset();
            self.cursor = None;
            self.reveal_cursor = RevealCursor::None;
            self.enter_at_end = None;
            return CommitsToggle::Off;
        }
        let Some(base) = base else {
            return CommitsToggle::NoBase;
        };
        self.base = Some(base);
        self.scroll.reset();
        self.cursor = None;
        self.reveal_cursor = RevealCursor::None;
        self.enter_at_end = None;
        CommitsToggle::On
    }

    pub(crate) fn begin(&mut self, id: u64, cmd: ReviewCmd) -> Vec<u64> {
        match cmd {
            ReviewCmd::Changed => self.changed = None,
            ReviewCmd::Untracked => self.untracked = None,
            ReviewCmd::File(_) => {}
        }
        let replaced: Vec<u64> = self
            .in_flight
            .iter()
            .filter_map(|(&existing_id, existing_cmd)| {
                same_kind(existing_cmd, &cmd).then_some(existing_id)
            })
            .collect();
        for existing_id in &replaced {
            self.in_flight.remove(existing_id);
        }
        self.in_flight.insert(id, cmd);
        replaced
    }

    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.in_flight.contains_key(&id)
    }

    pub(crate) fn cancel_all(&mut self) -> Vec<u64> {
        self.in_flight.drain().map(|(id, _)| id).collect()
    }

    pub(crate) fn current(&self) -> Option<&ChangedFile> {
        self.files.get(self.selected)
    }

    pub(crate) fn is_seen(&self, path: &str) -> bool {
        self.seen.contains_key(path)
    }

    pub(crate) fn seen_count(&self) -> usize {
        self.files
            .iter()
            .filter(|file| self.seen.contains_key(&file.path))
            .count()
    }

    pub(crate) fn current_diff(&self) -> Option<&FileDiff> {
        let selected = self.current()?;
        let (path, diff) = self.diff.as_ref()?;
        (path == &selected.path).then_some(diff)
    }

    pub(crate) fn seen_mark(&self) -> Option<&FileMark> {
        let selected = self.current()?;
        let (path, mark) = self.shown_mark.as_ref()?;
        (path == &selected.path).then_some(mark)
    }

    pub(crate) fn set_notes(&mut self, notes: Vec<ReviewNote>) {
        if self.notes != notes {
            self.notes = notes;
            self.rows_cols = None;
        }
    }

    pub(crate) fn pending_count(&self, path: &str) -> usize {
        self.notes
            .iter()
            .filter(|note| note.sent.is_none() && note.path == path)
            .count()
    }

    pub(crate) fn pending_total(&self) -> usize {
        self.notes.iter().filter(|note| note.sent.is_none()).count()
    }

    pub(crate) fn prepare_rows(&mut self, cols: usize) {
        let Some(path) = self.current().map(|file| file.path.as_str()) else {
            self.rows.clear();
            self.rows_cols = None;
            return;
        };
        let Some((diff_path, diff)) = self.diff.as_ref().filter(|(p, _)| p == path) else {
            self.rows.clear();
            self.rows_cols = None;
            return;
        };
        if self.rows_cols == Some(cols) {
            return;
        }
        let placed = place_notes(diff, diff_path, &self.notes);
        let rows = visual_rows(diff, cols, &placed);
        let digits = number_digits(diff);
        self.rows = rows;
        self.digits = digits;
        self.rows_cols = Some(cols);
    }

    pub(crate) fn rows(&self) -> &[VisualRow] {
        &self.rows
    }

    pub(crate) fn digits(&self) -> usize {
        self.digits
    }

    pub(crate) fn cursor(&self) -> Option<(usize, usize)> {
        let diff = self.current_diff()?;
        let (h, l) = self.cursor?;
        diff.hunks.get(h)?.lines.get(l)?;
        Some((h, l))
    }

    pub(crate) fn cursor_line(&self) -> Option<&DiffLine> {
        let diff = self.current_diff()?;
        let (h, l) = self.cursor?;
        diff.hunks.get(h)?.lines.get(l)
    }

    pub(crate) fn move_cursor(&mut self, delta: isize) -> bool {
        if delta == 0 {
            return false;
        }
        let Some(diff) = self.current_diff() else {
            return false;
        };
        let Some((mut h, mut l)) = self.cursor() else {
            return false;
        };
        let orig = (h, l);
        if delta > 0 {
            let mut steps = delta as usize;
            while steps > 0 {
                let len = diff.hunks[h].lines.len();
                if l + 1 < len {
                    let take = steps.min(len - 1 - l);
                    l += take;
                    steps -= take;
                } else if let Some(next_h) =
                    ((h + 1)..diff.hunks.len()).find(|&idx| !diff.hunks[idx].lines.is_empty())
                {
                    h = next_h;
                    l = 0;
                    steps -= 1;
                } else {
                    break;
                }
            }
        } else {
            let mut steps = delta.unsigned_abs();
            while steps > 0 {
                if l > 0 {
                    let take = steps.min(l);
                    l -= take;
                    steps -= take;
                } else if let Some(prev_h) =
                    (0..h).rev().find(|&idx| !diff.hunks[idx].lines.is_empty())
                {
                    h = prev_h;
                    l = diff.hunks[prev_h].lines.len() - 1;
                    steps -= 1;
                } else {
                    break;
                }
            }
        }
        self.cursor = Some((h, l));
        self.reveal_cursor = RevealCursor::Line;
        (h, l) != orig
    }

    pub(crate) fn move_change(&mut self, forward: bool) -> ChangeMove {
        if self.files.is_empty() {
            return ChangeMove::End;
        }
        if self.current_diff().is_none()
            && self
                .in_flight
                .values()
                .any(|cmd| matches!(cmd, ReviewCmd::File(_)))
        {
            return ChangeMove::Loading;
        }
        if let Some(diff) = self.current_diff()
            && let Some(target) = change_target(diff, self.cursor(), forward)
        {
            self.cursor = Some(target);
            self.reveal_cursor = RevealCursor::Change;
            return ChangeMove::Moved;
        }
        let delta = if forward { 1 } else { -1 };
        let Some(file) = self.move_selection(delta) else {
            return ChangeMove::End;
        };
        if !forward {
            self.enter_at_end = Some(file.path.clone());
        }
        ChangeMove::Load(file)
    }

    pub(crate) fn cursor_to_edge(&mut self, last: bool) -> bool {
        let Some(diff) = self.current_diff() else {
            return false;
        };
        let Some(target) = (if last {
            last_line(diff)
        } else {
            first_line(diff)
        }) else {
            return false;
        };
        let changed = self.cursor != Some(target);
        self.cursor = Some(target);
        self.reveal_cursor = RevealCursor::Line;
        changed
    }

    pub(crate) fn cursor_to_row(&mut self, row: usize) -> bool {
        let Some(diff) = self.current_diff() else {
            return false;
        };
        let Some(vr) = self.rows.get(row) else {
            return false;
        };
        let Some((h, l)) = row_line(vr) else {
            return false;
        };
        if diff
            .hunks
            .get(h)
            .and_then(|hunk| hunk.lines.get(l))
            .is_none()
        {
            return false;
        }
        let changed = self.cursor != Some((h, l));
        self.cursor = Some((h, l));
        changed
    }

    pub(crate) fn page_cursor(&mut self, delta: isize) -> bool {
        if delta == 0 {
            return false;
        }
        let step = self.scroll.page() as f32;
        if self.scroll.by(delta as f32 * step) {
            let window = self.scroll.window(self.rows.len(), self.diff_capacity);
            if let Some(pos) = self.rows[window].iter().find_map(row_line) {
                self.cursor = Some(pos);
            }
            self.reveal_cursor = RevealCursor::None;
            true
        } else {
            self.cursor_to_edge(delta > 0)
        }
    }

    pub(crate) fn diff_window(&mut self, capacity: usize) -> Range<usize> {
        self.diff_capacity = capacity;
        let total = self.rows.len();
        let window = self.scroll.window(total, capacity);
        if self.reveal_cursor == RevealCursor::None || capacity == 0 {
            return window;
        }
        let mode = self.reveal_cursor;
        self.reveal_cursor = RevealCursor::None;
        let Some(cursor) = self.cursor() else {
            return window;
        };
        let target = match mode {
            RevealCursor::None => return window,
            RevealCursor::Line => {
                let Some(cursor_rows) = self.cursor_row_range(cursor) else {
                    return window;
                };
                if cursor_rows.len() > capacity || cursor_rows.start < window.start {
                    cursor_rows.start
                } else if cursor_rows.end > window.end {
                    cursor_rows.end.saturating_sub(capacity)
                } else {
                    return window;
                }
            }
            RevealCursor::Change => {
                let Some(change_rows) = self.change_row_range(cursor) else {
                    return window;
                };
                if change_rows.start >= window.start && change_rows.end <= window.end {
                    return window;
                }
                let context = CHANGE_CONTEXT_ROWS.min(capacity.saturating_sub(1));
                change_rows.start.saturating_sub(context)
            }
        };
        self.scroll.to(target);
        self.scroll.window(total, capacity)
    }

    fn change_row_range(&self, cursor: (usize, usize)) -> Option<Range<usize>> {
        let diff = self.current_diff()?;
        let (h, l) = cursor;
        let hunk = diff.hunks.get(h)?;
        let start = self.cursor_row_range((h, l))?.start;
        let end_l = (l..hunk.lines.len())
            .take_while(|&idx| is_change_line(hunk.lines[idx].kind))
            .last()
            .unwrap_or(l);
        let end = self.cursor_row_range((h, end_l))?.end;
        Some(start..end)
    }

    fn cursor_row_range(&self, cursor: (usize, usize)) -> Option<Range<usize>> {
        let start = self
            .rows
            .iter()
            .position(|row| row_line(row) == Some(cursor))?;
        let after_line = start
            + self.rows[start..]
                .iter()
                .take_while(|row| row_line(row) == Some(cursor))
                .count();
        let end = after_line
            + self.rows[after_line..]
                .iter()
                .take_while(|row| {
                    matches!(
                        row.kind,
                        RowKind::Comment
                            | RowKind::CommentMinor
                            | RowKind::CommentSent
                            | RowKind::Note
                    )
                })
                .count();
        Some(start..end)
    }

    pub(crate) fn list_window(&mut self, capacity: usize) -> Range<usize> {
        let total = self.files.len();
        let window = self.list_scroll.window(total, capacity);
        if !self.reveal || capacity == 0 {
            return window;
        }
        self.reveal = false;
        if total == 0 {
            return window;
        }
        let target = if self.selected < window.start {
            self.selected
        } else if self.selected >= window.end {
            self.selected.saturating_add(1).saturating_sub(capacity)
        } else {
            return window;
        };
        self.list_scroll.to(target);
        self.list_scroll.window(total, capacity)
    }

    pub(crate) fn totals(&self) -> (u64, u64) {
        self.files
            .iter()
            .fold((0u64, 0u64), |(added, removed), file| {
                (
                    added + u64::from(file.added.unwrap_or(0)),
                    removed + u64::from(file.removed.unwrap_or(0)),
                )
            })
    }

    pub(crate) fn select(&mut self, index: usize) -> Option<ChangedFile> {
        if index >= self.files.len() || index == self.selected {
            return None;
        }
        self.selected = index;
        self.reveal = true;
        self.scroll.reset();
        self.cursor = None;
        self.reveal_cursor = RevealCursor::None;
        self.enter_at_end = None;
        self.files.get(index).cloned()
    }

    pub(crate) fn move_selection(&mut self, delta: isize) -> Option<ChangedFile> {
        if self.files.is_empty() {
            return None;
        }
        let max = self.files.len() - 1;
        let next = if delta < 0 {
            self.selected.saturating_sub(delta.unsigned_abs())
        } else {
            self.selected.saturating_add(delta as usize).min(max)
        };
        self.select(next)
    }

    pub(crate) fn finish(&mut self, id: u64, r: StepResult, truncated: bool) -> ReviewStep {
        let Some(cmd) = self.in_flight.remove(&id) else {
            return ReviewStep::Ignored;
        };
        match cmd {
            ReviewCmd::Changed => {
                if !r.ok() {
                    self.error = Some(format!(
                        "No se pudieron leer los cambios: {}",
                        error_detail(&r)
                    ));
                    return ReviewStep::Updated;
                }
                self.changed = Some(parse_changed_files(&r.stdout));
                self.merge_lists()
            }
            ReviewCmd::Untracked => {
                if !r.ok() {
                    self.error = Some(format!(
                        "No se pudieron leer los cambios: {}",
                        error_detail(&r)
                    ));
                    return ReviewStep::Updated;
                }
                self.untracked = Some(parse_untracked_files(&r.stdout));
                self.merge_lists()
            }
            ReviewCmd::File(file) => {
                let from_end = self
                    .enter_at_end
                    .take()
                    .is_some_and(|path| path == file.path);
                let accepted = r.ok()
                    || (file.kind == ChangeKind::Untracked
                        && r.code == Some(1)
                        && !r.timed_out
                        && !r.cancelled);
                if accepted {
                    let same_file = self
                        .diff
                        .as_ref()
                        .is_some_and(|(path, _)| path == &file.path);
                    let diff = parse_file_diff(&r.stdout, truncated);
                    self.cursor = if same_file {
                        match self.cursor {
                            Some(prev) => clamp_cursor(&diff, prev),
                            None => initial_cursor(&diff),
                        }
                    } else if from_end {
                        last_change_cursor(&diff)
                    } else {
                        initial_cursor(&diff)
                    };
                    if !same_file && from_end {
                        self.reveal_cursor = RevealCursor::Change;
                    }
                    self.shown_mark = self
                        .loading_mark
                        .take()
                        .filter(|(path, _)| path == &file.path);
                    self.diff = Some((file.path, diff));
                    self.rows_cols = None;
                    self.error = None;
                } else {
                    self.error = Some(format!("No se pudo leer el diff: {}", error_detail(&r)));
                }
                ReviewStep::Updated
            }
        }
    }

    fn merge_lists(&mut self) -> ReviewStep {
        let (Some(changed), Some(untracked)) = (&self.changed, &self.untracked) else {
            return ReviewStep::Waiting;
        };
        let prev_path = self.current().map(|f| f.path.clone());
        let mut merged = Vec::with_capacity(changed.len() + untracked.len());
        merged.extend(changed.iter().cloned());
        merged.extend(untracked.iter().cloned());
        merged.sort_by(|a, b| a.path.cmp(&b.path));
        self.files = merged;
        self.loaded = true;
        self.error = None;
        if self.files.is_empty() {
            self.selected = 0;
            self.diff = None;
            self.shown_mark = None;
            self.cursor = None;
            self.reveal_cursor = RevealCursor::None;
            self.enter_at_end = None;
            if prev_path.is_some() {
                self.reveal = true;
                self.scroll.reset();
            }
            return ReviewStep::Updated;
        }
        if let Some(ref path) = prev_path
            && let Some(idx) = self.files.iter().position(|f| f.path == *path)
        {
            self.selected = idx;
        } else {
            self.selected = self.selected.min(self.files.len() - 1);
        }
        if prev_path.as_deref() != self.current().map(|f| f.path.as_str()) {
            self.reveal = true;
            self.scroll.reset();
            self.cursor = None;
            self.reveal_cursor = RevealCursor::None;
            self.enter_at_end = None;
        }
        ReviewStep::Load(self.files[self.selected].clone())
    }
}

type DiffAnchors<'a> = HashMap<(bool, u32), ((usize, usize), &'a str)>;

fn anchor_key(side: NoteSide, line: u32) -> (bool, u32) {
    (matches!(side, NoteSide::New), line)
}

fn diff_anchors(diff: &FileDiff) -> DiffAnchors<'_> {
    let mut anchors = HashMap::new();
    for (h, hunk) in diff.hunks.iter().enumerate() {
        for (l, line) in hunk.lines.iter().enumerate() {
            if let Some((side, num)) = note_anchor(line) {
                anchors
                    .entry(anchor_key(side, num))
                    .or_insert(((h, l), line.text.as_str()));
            }
        }
    }
    anchors
}

fn importance_label(importance: Importance) -> &'static str {
    match importance {
        Importance::Important => "importante",
        Importance::Minor => "menor",
    }
}

pub(crate) fn place_notes(diff: &FileDiff, path: &str, notes: &[ReviewNote]) -> Vec<RowNote> {
    let mut matching: Vec<&ReviewNote> = notes.iter().filter(|note| note.path == path).collect();
    if matching.is_empty() {
        return Vec::new();
    }
    matching.sort_by_key(|note| (note.line, note.id));

    let anchors = diff_anchors(diff);

    let mut placed = Vec::with_capacity(matching.len());
    for note in matching {
        let found = anchors.get(&anchor_key(note.side, note.line)).copied();
        let sent = note.sent.is_some();
        let minor = !sent && note.reviewer == Some(Importance::Minor);
        match (sent, found) {
            (false, Some((pos, line_text))) => {
                let changed = !quote_matches(line_text, &note.quote);
                let label = match (note.reviewer, changed) {
                    (None, false) => "Comentario".to_string(),
                    (None, true) => "Comentario · la línea cambió".to_string(),
                    (Some(imp), false) => format!("Revisor · {}", importance_label(imp)),
                    (Some(imp), true) => {
                        format!("Revisor · {} · la línea cambió", importance_label(imp))
                    }
                };
                placed.push(RowNote {
                    at: Some(pos),
                    label,
                    text: note.text.clone(),
                    sent: false,
                    minor,
                });
            }
            (false, None) => {
                let label = match note.reviewer {
                    None => format!(
                        "Comentario en la línea {} · ya no está en el diff",
                        note.line
                    ),
                    Some(imp) => {
                        format!("Revisor · {} · línea {}", importance_label(imp), note.line)
                    }
                };
                placed.push(RowNote {
                    at: None,
                    label,
                    text: note.text.clone(),
                    sent: false,
                    minor,
                });
            }
            (true, Some((pos, line_text))) if quote_matches(line_text, &note.quote) => {
                let label = match note.reviewer {
                    None => "Enviado al agente".to_string(),
                    Some(imp) => {
                        format!("Revisor · {} · enviado al agente", importance_label(imp))
                    }
                };
                placed.push(RowNote {
                    at: Some(pos),
                    label,
                    text: note.text.clone(),
                    sent: true,
                    minor: false,
                });
            }
            (true, _) => {}
        }
    }
    placed
}

fn quote_matches(line_text: &str, quote: &str) -> bool {
    line_text
        .chars()
        .take(QUOTE_COMPARE_CHARS)
        .eq(quote.chars().take(QUOTE_COMPARE_CHARS))
}

pub(crate) fn row_line(row: &VisualRow) -> Option<(usize, usize)> {
    match row.kind {
        RowKind::Context | RowKind::Added | RowKind::Removed => {
            row.line.map(|line| (row.hunk, line))
        }
        RowKind::Hunk
        | RowKind::Note
        | RowKind::Comment
        | RowKind::CommentMinor
        | RowKind::CommentSent => None,
    }
}

fn first_line(diff: &FileDiff) -> Option<(usize, usize)> {
    diff.hunks
        .iter()
        .enumerate()
        .find_map(|(h, hunk)| (!hunk.lines.is_empty()).then_some((h, 0)))
}

fn last_line(diff: &FileDiff) -> Option<(usize, usize)> {
    diff.hunks
        .iter()
        .enumerate()
        .rev()
        .find_map(|(h, hunk)| hunk.lines.len().checked_sub(1).map(|l| (h, l)))
}

fn editor_line(diff: &FileDiff, cursor: Option<(usize, usize)>) -> Option<u32> {
    let (h, l) = cursor?;
    let hunk = diff.hunks.get(h)?;
    let line = hunk.lines.get(l)?;
    line.new_line
        .or_else(|| hunk.lines[l + 1..].iter().find_map(|line| line.new_line))
        .or_else(|| hunk.lines[..l].iter().rev().find_map(|line| line.new_line))
        .or_else(|| Some(hunk.new_start.max(1)))
}

fn is_change_line(kind: LineKind) -> bool {
    matches!(kind, LineKind::Added | LineKind::Removed)
}

fn is_change_start(lines: &[DiffLine], index: usize) -> bool {
    is_change_line(lines[index].kind) && (index == 0 || !is_change_line(lines[index - 1].kind))
}

fn change_target(
    diff: &FileDiff,
    cursor: Option<(usize, usize)>,
    forward: bool,
) -> Option<(usize, usize)> {
    if forward {
        for (h, hunk) in diff.hunks.iter().enumerate() {
            for l in 0..hunk.lines.len() {
                if is_change_start(&hunk.lines, l) && cursor.is_none_or(|pos| (h, l) > pos) {
                    return Some((h, l));
                }
            }
        }
    } else {
        for (h, hunk) in diff.hunks.iter().enumerate().rev() {
            for l in (0..hunk.lines.len()).rev() {
                if is_change_start(&hunk.lines, l) && cursor.is_none_or(|pos| (h, l) < pos) {
                    return Some((h, l));
                }
            }
        }
    }
    None
}

fn initial_cursor(diff: &FileDiff) -> Option<(usize, usize)> {
    change_target(diff, None, true).or_else(|| first_line(diff))
}

fn last_change_cursor(diff: &FileDiff) -> Option<(usize, usize)> {
    change_target(diff, None, false).or_else(|| last_line(diff))
}

fn clamp_cursor(diff: &FileDiff, (h, l): (usize, usize)) -> Option<(usize, usize)> {
    if let Some(hunk) = diff.hunks.get(h)
        && let Some(last) = hunk.lines.len().checked_sub(1)
    {
        return Some((h, l.min(last)));
    }
    if h >= diff.hunks.len() {
        return last_line(diff);
    }
    (0..h)
        .rev()
        .find_map(|idx| {
            diff.hunks[idx]
                .lines
                .len()
                .checked_sub(1)
                .map(|last| (idx, last))
        })
        .or_else(|| {
            ((h + 1)..diff.hunks.len())
                .find_map(|idx| (!diff.hunks[idx].lines.is_empty()).then_some((idx, 0)))
        })
}

fn same_kind(a: &ReviewCmd, b: &ReviewCmd) -> bool {
    matches!(
        (a, b),
        (ReviewCmd::Changed, ReviewCmd::Changed)
            | (ReviewCmd::Untracked, ReviewCmd::Untracked)
            | (ReviewCmd::File(_), ReviewCmd::File(_))
    )
}

fn error_detail(result: &StepResult) -> &str {
    if result.timed_out {
        return "tiempo agotado";
    }
    result
        .stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("error desconocido")
}

pub(crate) fn review_base(task: &Task, default_base: &str) -> Option<String> {
    if !task.use_worktree {
        return None;
    }
    let base = task.base.trim();
    Some(if base.is_empty() { default_base } else { base }.to_string())
}

pub(crate) fn review_target_alive(session: &Session, target: ReviewTarget) -> bool {
    match target {
        ReviewTarget::Task(id) => session.task(id).is_some_and(|task| !task.is_closed()),
        ReviewTarget::Project(id) => session.workspaces.iter().any(|w| w.id == id),
    }
}

fn write_diff_attributes(user: &Path, target: &Path) -> Option<String> {
    let target_str = target.to_str()?.to_string();
    let user_rules = match std::fs::read_to_string(user) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return None,
    };
    let content = diff_attributes(&user_rules);
    if std::fs::read_to_string(target).ok().as_deref() == Some(content.as_str()) {
        return Some(target_str);
    }
    let parent = target.parent()?;
    let name = target.file_name()?.to_string_lossy();
    let tmp = parent.join(format!(".{name}.tmp-{}", std::process::id()));
    if std::fs::write(&tmp, &content).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    if std::fs::rename(&tmp, target).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    Some(target_str)
}

fn prepare_diff_attributes() -> Option<String> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    let user = config_home.join("git").join("attributes");
    let target = diff_attributes_file();
    write_diff_attributes(&user, &target)
}

impl App {
    fn show_review(&mut self, target: ReviewTarget, workdir: PathBuf, base: Option<String>) {
        if let Some(prev) = self.review.as_mut() {
            for cmd_id in prev.cancel_all() {
                self.reactor.cancel_command(cmd_id);
            }
        }
        self.session.open_screen(MainScreen::Review(target));
        let mut review = ReviewState::new(target, workdir, base);
        review.attributes = prepare_diff_attributes();
        if let Some(seen) = self.review_seen.get(&target) {
            review.seen = seen.clone();
        }
        self.review = Some(review);
        self.notes_confirm = None;
        self.sync_review_notes();
        self.refresh_review();
        self.after_layout_change();
    }

    pub(crate) fn open_review(&mut self, id: TaskId) {
        let workdir = match self.task_active_workdir(id) {
            Ok(dir) => dir,
            Err(reason) => {
                self.toast(reason);
                return;
            }
        };
        let Some(base) = self
            .session
            .task(id)
            .map(|task| review_base(task, &self.config.tasks.base))
        else {
            return;
        };
        self.show_review(ReviewTarget::Task(id), workdir, base);
    }

    pub(crate) fn open_project_review(&mut self, index: usize) {
        let Some((id, root)) = self
            .session
            .workspaces
            .get(index)
            .map(|ws| (ws.id, ws.root.clone()))
        else {
            return;
        };
        if !root.is_dir() {
            self.toast(PROJECT_DIR_MISSING);
            return;
        }
        self.show_review(ReviewTarget::Project(id), root, None);
    }

    pub(crate) fn open_target_review(&mut self, target: ReviewTarget) {
        match target {
            ReviewTarget::Task(id) => self.open_review(id),
            ReviewTarget::Project(id) => {
                if let Some(index) = self.session.workspaces.iter().position(|w| w.id == id) {
                    self.open_project_review(index);
                }
            }
        }
    }

    pub(crate) fn sync_review_notes(&mut self) {
        let Some(target) = self.review.as_ref().map(|review| review.target) else {
            return;
        };
        let notes = target
            .task()
            .and_then(|task_id| self.session.task(task_id))
            .map(|task| task.notes.clone())
            .unwrap_or_default();
        if let Some(review) = self.review.as_mut() {
            review.set_notes(notes);
        }
        self.needs_redraw = true;
    }

    pub(crate) fn refresh_review(&mut self) {
        if self.review.is_none() {
            return;
        }
        self.run_review_command(ReviewCmd::Changed);
        self.run_review_command(ReviewCmd::Untracked);
    }

    fn run_review_command(&mut self, cmd: ReviewCmd) {
        if self.review.is_none() {
            return;
        }
        let cmd_id = self.next_command_id();
        let Some((args, workdir, replaced)) = self.review.as_mut().map(|review| {
            let args = review.args(&cmd);
            let workdir = review.workdir.clone();
            if let ReviewCmd::File(ref file) = cmd {
                let meta = std::fs::symlink_metadata(workdir.join(&file.path)).ok();
                let mark = file_mark(file, meta.as_ref());
                review.loading_mark = Some((file.path.clone(), mark));
            }
            let replaced = review.begin(cmd_id, cmd);
            (args, workdir, replaced)
        }) else {
            return;
        };
        for old_id in replaced {
            self.reactor.cancel_command(old_id);
        }
        let mut env = git_env(&self.launches.effective_path());
        env.push(("GIT_OPTIONAL_LOCKS".to_string(), "0".to_string()));
        self.reactor.run_command(
            cmd_id,
            CommandSpec {
                program: "git".to_string(),
                args,
                cwd: Some(workdir),
                env,
                timeout: Some(REVIEW_TIMEOUT),
            },
        );
    }

    pub(crate) fn review_command_done(&mut self, id: u64, result: StepResult, truncated: bool) {
        let Some((step, list_merged)) = self.review.as_mut().map(|review| {
            let is_list_cmd = matches!(
                review.in_flight.get(&id),
                Some(ReviewCmd::Changed | ReviewCmd::Untracked)
            );
            let step = review.finish(id, result, truncated);
            let list_merged = is_list_cmd
                && review.changed.is_some()
                && review.untracked.is_some()
                && !matches!(step, ReviewStep::Ignored | ReviewStep::Waiting);
            (step, list_merged)
        }) else {
            return;
        };
        if list_merged {
            let update = self.review.as_mut().and_then(|review| {
                let workdir = review.workdir.clone();
                let changed = prune_seen(&mut review.seen, &review.files, |file| {
                    let meta = std::fs::symlink_metadata(workdir.join(&file.path)).ok();
                    file_mark(file, meta.as_ref())
                });
                changed.then(|| (review.target, review.seen.clone()))
            });
            if let Some((target, seen)) = update {
                if seen.is_empty() {
                    self.review_seen.remove(&target);
                } else {
                    self.review_seen.insert(target, seen);
                }
            }
        }
        match step {
            ReviewStep::Ignored | ReviewStep::Waiting => {}
            ReviewStep::Updated => {
                self.needs_redraw = true;
            }
            ReviewStep::Load(file) => {
                self.run_review_command(ReviewCmd::File(file));
                self.needs_redraw = true;
            }
        }
    }

    pub(crate) fn review_toggle_seen(&mut self) {
        let Some(outcome) = self.review.as_mut().and_then(|review| {
            let path = review.current()?.path.clone();
            if review.seen.remove(&path).is_some() {
                return Some(Ok((review.target, review.seen.clone(), None)));
            }
            let Some(mark) = review.seen_mark().cloned() else {
                return Some(Err(()));
            };
            review.seen.insert(path, mark);
            let next_unseen = ((review.selected + 1)..review.files.len())
                .find(|&idx| !review.is_seen(&review.files[idx].path));
            Some(Ok((review.target, review.seen.clone(), next_unseen)))
        }) else {
            return;
        };
        let Ok((target, seen_copy, next_unseen)) = outcome else {
            self.toast("Espera a que cargue el archivo");
            return;
        };
        if seen_copy.is_empty() {
            self.review_seen.remove(&target);
        } else {
            self.review_seen.insert(target, seen_copy);
        }
        if let Some(index) = next_unseen {
            self.review_select(index);
        }
        self.needs_redraw = true;
    }

    pub(crate) fn review_select(&mut self, index: usize) {
        if let Some(file) = self.review.as_mut().and_then(|review| review.select(index)) {
            self.run_review_command(ReviewCmd::File(file));
            self.needs_redraw = true;
        }
    }

    pub(crate) fn review_move(&mut self, delta: isize) {
        if let Some(file) = self
            .review
            .as_mut()
            .and_then(|review| review.move_selection(delta))
        {
            self.run_review_command(ReviewCmd::File(file));
            self.needs_redraw = true;
        }
    }

    pub(crate) fn review_change(&mut self, forward: bool) {
        let Some(step) = self
            .review
            .as_mut()
            .map(|review| review.move_change(forward))
        else {
            return;
        };
        match step {
            ChangeMove::Moved => {
                self.needs_redraw = true;
            }
            ChangeMove::Load(file) => {
                self.run_review_command(ReviewCmd::File(file));
                self.needs_redraw = true;
            }
            ChangeMove::End => {
                self.toast(if forward {
                    "No hay más cambios"
                } else {
                    "No hay cambios antes"
                });
            }
            ChangeMove::Loading => {}
        }
    }

    pub(crate) fn close_screen(&mut self) {
        self.notes_confirm = None;
        if self.session.close_screen() {
            self.after_layout_change();
        }
    }

    pub(crate) fn open_review_file(&mut self) {
        let Some((relative, kind, line)) = self.review.as_ref().and_then(|review| {
            let file = review.current()?;
            let line = review
                .current_diff()
                .and_then(|diff| editor_line(diff, review.cursor()));
            Some((file.path.clone(), file.kind, line))
        }) else {
            return;
        };
        if kind == ChangeKind::Deleted {
            self.toast("El archivo se borró en estos cambios");
            return;
        }
        let place = match self.file_place() {
            Ok(place) => place,
            Err(msg) => {
                self.toast(msg);
                return;
            }
        };
        let file = place.root.join(&relative);
        self.recent_files.add(&place.root, &relative);
        self.open_in_editor(OpenRequest { place, file, line });
    }

    pub(crate) fn prune_review(&mut self) {
        if let Some(target) = self.session.screen.map(MainScreen::target)
            && !review_target_alive(&self.session, target)
        {
            self.session.close_screen();
        }
        self.review_seen
            .retain(|&target, _| review_target_alive(&self.session, target));
        if self.review.as_ref().map(|r| r.target) != self.session.review() {
            if let Some(review) = self.review.as_mut() {
                for cmd_id in review.cancel_all() {
                    self.reactor.cancel_command(cmd_id);
                }
            }
            self.review = None;
            self.notes_confirm = None;
        }
        if self.review.as_ref().and_then(|r| r.target.task())
            != self.note_editor.as_ref().map(|e| e.task)
        {
            self.note_editor = None;
        }
    }

    pub(crate) fn pane_in_target(&self, pane: PaneId, target: ReviewTarget) -> bool {
        match target {
            ReviewTarget::Task(task_id) => self
                .session
                .task(task_id)
                .is_some_and(|task| task.tabs.iter().any(|tab| tab.tree.contains(pane))),
            ReviewTarget::Project(ws_id) => self.session.locate(pane).is_some_and(|loc| {
                let ws = &self.session.workspaces[loc.workspace];
                ws.id == ws_id
                    && match loc.ctx {
                        PaneCtx::Principal => true,
                        PaneCtx::Task(ki) => ws
                            .tasks
                            .get(ki)
                            .and_then(|task| task.workdir(&ws.root))
                            .is_some_and(|dir| dir == ws.root.as_path()),
                    }
            }),
        }
    }

    pub(crate) fn review_pane_settled(&mut self, pane: PaneId) {
        if self
            .review
            .as_ref()
            .is_some_and(|review| self.pane_in_target(pane, review.target))
        {
            self.refresh_review();
        }
    }

    pub(crate) fn review_input(&mut self, mods: u8, key: Option<&str>, text: Option<&str>) {
        let Some(action) = review_key(mods, key, text) else {
            if let Some(review) = self.review.as_mut() {
                review.pending_delete = None;
            }
            self.notes_confirm = None;
            return;
        };
        if action != ReviewKey::DeleteNote
            && let Some(review) = self.review.as_mut()
        {
            review.pending_delete = None;
        }
        if action != ReviewKey::Send {
            self.notes_confirm = None;
        }
        match action {
            ReviewKey::Close => self.close_screen(),
            ReviewKey::File(delta) => self.review_move(delta),
            ReviewKey::Change(delta) => self.review_change(delta > 0),
            ReviewKey::ToggleSeen => self.review_toggle_seen(),
            ReviewKey::OpenEditor => self.open_review_file(),
            ReviewKey::Rows(delta) => {
                if self
                    .review
                    .as_mut()
                    .is_some_and(|review| review.move_cursor(delta))
                {
                    self.needs_redraw = true;
                }
            }
            ReviewKey::Page(delta) => {
                if self
                    .review
                    .as_mut()
                    .is_some_and(|review| review.page_cursor(delta))
                {
                    self.needs_redraw = true;
                }
            }
            ReviewKey::Top => {
                if self.review.as_mut().is_some_and(|review| {
                    let moved = review.cursor_to_edge(false);
                    let scrolled = review.scroll.to(0);
                    moved || scrolled
                }) {
                    self.needs_redraw = true;
                }
            }
            ReviewKey::Bottom => {
                if self
                    .review
                    .as_mut()
                    .is_some_and(|review| review.cursor_to_edge(true))
                {
                    self.needs_redraw = true;
                }
            }
            ReviewKey::Refresh => {
                self.refresh_review();
                self.refresh_git();
            }
            ReviewKey::Commits => {
                let Some(workdir) = self.review.as_ref().map(|review| review.workdir.clone())
                else {
                    return;
                };
                let base = self
                    .git_status(&workdir)
                    .filter(|status| status.ahead.is_some())
                    .map(|status| {
                        status
                            .upstream
                            .clone()
                            .unwrap_or_else(|| self.config.tasks.base.clone())
                    });
                let Some(toggle) = self
                    .review
                    .as_mut()
                    .map(|review| review.toggle_commits(base))
                else {
                    return;
                };
                match toggle {
                    CommitsToggle::Fixed => self.toast("Ya se ven los commits de la tarea"),
                    CommitsToggle::NoBase => {
                        self.toast("No hay una rama remota con la que comparar");
                    }
                    CommitsToggle::On | CommitsToggle::Off => {
                        self.refresh_review();
                        self.needs_redraw = true;
                    }
                }
            }
            ReviewKey::Comment => {
                if self
                    .review
                    .as_ref()
                    .is_some_and(|review| review.target.task().is_none())
                {
                    self.toast(NO_TASK_TOAST);
                } else {
                    self.open_note_editor();
                }
            }
            ReviewKey::DeleteNote => {
                if self
                    .review
                    .as_ref()
                    .is_some_and(|review| review.target.task().is_none())
                {
                    self.toast(NO_TASK_TOAST);
                } else {
                    self.review_delete_note();
                }
            }
            ReviewKey::Send => {
                if let Some(review) = self.review.as_ref() {
                    match review.target.task() {
                        Some(task) => self.request_send_notes(task),
                        None => self.toast(NO_TASK_TOAST),
                    }
                }
            }
            ReviewKey::Merge => {
                if let Some(review) = self.review.as_ref() {
                    match review.target.task() {
                        Some(task) => self.request_merge(task, "M otra vez"),
                        None => self.toast(NO_TASK_TOAST),
                    }
                }
            }
        }
    }

    fn review_delete_note(&mut self) {
        let Some((task_id, path, cursor)) = self.review.as_ref().and_then(|review| {
            let task_id = review.target.task()?;
            let file = review.current()?;
            let cursor = review.cursor_line().and_then(note_anchor);
            Some((task_id, file.path.clone(), cursor))
        }) else {
            if let Some(review) = self.review.as_mut() {
                review.pending_delete = None;
            }
            return;
        };
        let step = {
            let Some(task) = self.session.task(task_id) else {
                return;
            };
            let pending = task.pending_notes();
            let Some(review) = self.review.as_mut() else {
                return;
            };
            let target = delete_note_target(&pending, &path, review.current_diff(), cursor);
            step_note_delete(&mut review.pending_delete, target)
        };
        match step {
            NoteDeleteStep::None => {}
            NoteDeleteStep::Confirm {
                off_diff_line: Some(line),
                ..
            } => {
                self.toast(format!(
                    "Pulsa otra vez para borrar el comentario de la línea {line}"
                ));
            }
            NoteDeleteStep::Confirm {
                off_diff_line: None,
                ..
            } => {
                self.toast("Pulsa otra vez para borrar el comentario");
            }
            NoteDeleteStep::Delete(id) => {
                if self
                    .session
                    .task_mut(task_id)
                    .is_some_and(|task| task.remove_note(id))
                {
                    self.sync_review_notes();
                    self.schedule_save();
                    self.needs_redraw = true;
                }
            }
        }
    }

    pub(crate) fn review_wheel(&mut self, over_list: bool, rows: f32) {
        let changed = self.review.as_mut().is_some_and(|review| {
            if over_list {
                review.list_scroll.by(rows)
            } else {
                review.scroll.by(rows)
            }
        });
        if changed {
            self.needs_redraw = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok_result(stdout: &str) -> StepResult {
        StepResult {
            code: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
            timed_out: false,
            cancelled: false,
        }
    }

    fn changed_raw(paths: &[&str]) -> String {
        let mut out = String::new();
        for path in paths {
            out.push_str(":100644 100644 0000000 1111111 M\0");
            out.push_str(path);
            out.push('\0');
        }
        for path in paths {
            out.push_str("1\t0\t");
            out.push_str(path);
            out.push('\0');
        }
        out
    }

    fn untracked_raw(paths: &[&str]) -> String {
        let mut out = String::new();
        for path in paths {
            out.push_str(path);
            out.push('\0');
        }
        out
    }

    fn make_file(path: &str, kind: ChangeKind) -> ChangedFile {
        ChangedFile {
            path: path.to_string(),
            old_path: None,
            kind,
            added: None,
            removed: None,
            binary: false,
        }
    }

    fn make_state(base: Option<&str>) -> ReviewState {
        ReviewState::new(
            ReviewTarget::Task(TaskId(1)),
            PathBuf::from("/tmp/repo"),
            base.map(str::to_string),
        )
    }

    #[test]
    fn argumentos_con_base_y_sin_base() {
        let modified = make_file("src/main.rs", ChangeKind::Modified);
        let untracked = make_file("nuevo.txt", ChangeKind::Untracked);

        let con_base = make_state(Some("origin/main"));
        assert_eq!(
            con_base.args(&ReviewCmd::Changed),
            changed_files_args(DiffTarget::MergeBase("origin/main"))
        );
        assert_eq!(con_base.args(&ReviewCmd::Untracked), untracked_files_args());
        assert_eq!(
            con_base.args(&ReviewCmd::File(modified.clone())),
            file_diff_args(DiffTarget::MergeBase("origin/main"), &modified)
        );
        assert_eq!(
            con_base.args(&ReviewCmd::File(untracked.clone())),
            file_diff_args(DiffTarget::MergeBase("origin/main"), &untracked)
        );

        let sin_base = make_state(None);
        assert_eq!(
            sin_base.args(&ReviewCmd::Changed),
            changed_files_args(DiffTarget::Head)
        );
        assert_eq!(
            sin_base.args(&ReviewCmd::File(modified.clone())),
            file_diff_args(DiffTarget::Head, &modified)
        );
    }

    #[test]
    fn las_dos_listas_en_ambos_ordenes() {
        let mut primero_changed = make_state(Some("main"));
        assert!(primero_changed.begin(1, ReviewCmd::Changed).is_empty());
        assert!(primero_changed.begin(2, ReviewCmd::Untracked).is_empty());
        assert!(primero_changed.has_command(1));
        assert!(primero_changed.has_command(2));

        assert_eq!(
            primero_changed.finish(1, ok_result(&changed_raw(&["z.rs"])), false),
            ReviewStep::Waiting
        );
        assert!(!primero_changed.loaded);
        let step = primero_changed.finish(2, ok_result(&untracked_raw(&["a.rs"])), false);
        assert_eq!(
            step,
            ReviewStep::Load(make_file("a.rs", ChangeKind::Untracked))
        );
        assert!(primero_changed.loaded);
        assert_eq!(
            primero_changed
                .files
                .iter()
                .map(|f| f.path.as_str())
                .collect::<Vec<_>>(),
            vec!["a.rs", "z.rs"]
        );

        let mut primero_untracked = make_state(Some("main"));
        primero_untracked.begin(10, ReviewCmd::Changed);
        primero_untracked.begin(11, ReviewCmd::Untracked);
        assert_eq!(
            primero_untracked.finish(11, ok_result(&untracked_raw(&["a.rs"])), false),
            ReviewStep::Waiting
        );
        let step = primero_untracked.finish(10, ok_result(&changed_raw(&["z.rs"])), false);
        assert_eq!(
            step,
            ReviewStep::Load(make_file("a.rs", ChangeKind::Untracked))
        );
        assert_eq!(primero_untracked.files, primero_changed.files);
    }

    #[test]
    fn seleccion_conservada_al_actualizar_y_recortada_si_desaparece() {
        let mut state = make_state(None);
        state.begin(1, ReviewCmd::Changed);
        state.begin(2, ReviewCmd::Untracked);
        state.finish(1, ok_result(&changed_raw(&["b.rs", "c.rs"])), false);
        state.finish(2, ok_result(&untracked_raw(&["d.rs"])), false);

        let chosen = state.select(1).unwrap();
        assert_eq!(chosen.path, "c.rs");
        assert_eq!(state.selected, 1);

        state.begin(3, ReviewCmd::Changed);
        state.begin(4, ReviewCmd::Untracked);
        state.finish(3, ok_result(&changed_raw(&["a.rs", "b.rs", "c.rs"])), false);
        let step = state.finish(4, ok_result(&untracked_raw(&["d.rs"])), false);
        assert_eq!(state.selected, 2);
        assert_eq!(state.current().unwrap().path, "c.rs");
        assert!(matches!(step, ReviewStep::Load(ref f) if f.path == "c.rs"));

        state.select(3).unwrap();
        assert_eq!(state.current().unwrap().path, "d.rs");

        state.begin(5, ReviewCmd::Changed);
        state.begin(6, ReviewCmd::Untracked);
        state.finish(5, ok_result(&changed_raw(&["a.rs", "b.rs"])), false);
        let step = state.finish(6, ok_result(""), false);
        assert_eq!(state.selected, 1);
        assert_eq!(state.current().unwrap().path, "b.rs");
        assert!(matches!(step, ReviewStep::Load(ref f) if f.path == "b.rs"));
    }

    #[test]
    fn lista_vacia_limpia_diff_y_actualiza() {
        let mut state = make_state(None);
        state.begin(1, ReviewCmd::Changed);
        state.begin(2, ReviewCmd::Untracked);
        state.finish(1, ok_result(&changed_raw(&["a.rs"])), false);
        let ReviewStep::Load(file) = state.finish(2, ok_result(""), false) else {
            panic!("se esperaba Load");
        };
        state.begin(3, ReviewCmd::File(file));
        state.finish(3, ok_result("@@ -1 +1 @@\n-a\n+b\n"), false);
        assert!(state.diff.is_some());

        state.begin(4, ReviewCmd::Changed);
        state.begin(5, ReviewCmd::Untracked);
        assert_eq!(state.finish(4, ok_result(""), false), ReviewStep::Waiting);
        assert_eq!(state.finish(5, ok_result(""), false), ReviewStep::Updated);
        assert!(state.loaded);
        assert!(state.files.is_empty());
        assert_eq!(state.selected, 0);
        assert!(state.diff.is_none());
        assert!(state.current().is_none());
    }

    #[test]
    fn respuesta_vieja_de_archivo_ignorada_tras_elegir_otro() {
        let mut state = make_state(None);
        let primero = make_file("a.rs", ChangeKind::Modified);
        let segundo = make_file("b.rs", ChangeKind::Modified);

        assert!(state.begin(1, ReviewCmd::File(primero)).is_empty());
        assert_eq!(state.begin(2, ReviewCmd::File(segundo)), vec![1]);
        assert!(!state.has_command(1));
        assert!(state.has_command(2));

        assert_eq!(
            state.finish(1, ok_result("@@ -1 +1 @@\n-viejo\n+a\n"), false),
            ReviewStep::Ignored
        );
        assert!(state.diff.is_none());

        assert_eq!(
            state.finish(2, ok_result("@@ -1 +1 @@\n-viejo\n+b\n"), false),
            ReviewStep::Updated
        );
        let (path, diff) = state.diff.as_ref().unwrap();
        assert_eq!(path, "b.rs");
        assert_eq!(diff.hunks.len(), 1);
    }

    #[test]
    fn archivo_sin_seguimiento_codigo_uno_aceptado_y_modificado_rechazado() {
        let mut state = make_state(None);
        let untracked = make_file("nuevo.rs", ChangeKind::Untracked);
        state.begin(1, ReviewCmd::File(untracked));
        let paso = state.finish(
            1,
            StepResult {
                code: Some(1),
                stdout: "@@ -0,0 +1 @@\n+hola\n".to_string(),
                stderr: String::new(),
                timed_out: false,
                cancelled: false,
            },
            false,
        );
        assert_eq!(paso, ReviewStep::Updated);
        assert!(state.error.is_none());
        let (path, diff) = state.diff.as_ref().unwrap();
        assert_eq!(path, "nuevo.rs");
        assert_eq!(diff.hunks.len(), 1);

        let modified = make_file("editado.rs", ChangeKind::Modified);
        state.begin(2, ReviewCmd::File(modified));
        let paso = state.finish(
            2,
            StepResult {
                code: Some(1),
                stdout: String::new(),
                stderr: "fallo al leer diff\n".to_string(),
                timed_out: false,
                cancelled: false,
            },
            false,
        );
        assert_eq!(paso, ReviewStep::Updated);
        assert_eq!(
            state.error.as_deref(),
            Some("No se pudo leer el diff: fallo al leer diff")
        );
    }

    #[test]
    fn error_de_lista_y_tiempo_agotado() {
        let mut state = make_state(Some("main"));
        state.begin(1, ReviewCmd::Changed);
        let paso = state.finish(
            1,
            StepResult {
                code: Some(128),
                stdout: String::new(),
                stderr: "\n  fatal: bad revision 'main'\nsegunda línea\n".to_string(),
                timed_out: false,
                cancelled: false,
            },
            false,
        );
        assert_eq!(paso, ReviewStep::Updated);
        assert_eq!(
            state.error.as_deref(),
            Some("No se pudieron leer los cambios: fatal: bad revision 'main'")
        );

        state.begin(2, ReviewCmd::Untracked);
        let paso = state.finish(
            2,
            StepResult {
                code: None,
                stdout: String::new(),
                stderr: "algo".to_string(),
                timed_out: true,
                cancelled: false,
            },
            false,
        );
        assert_eq!(paso, ReviewStep::Updated);
        assert_eq!(
            state.error.as_deref(),
            Some("No se pudieron leer los cambios: tiempo agotado")
        );
    }

    #[test]
    fn movimiento_en_los_extremos() {
        let mut state = make_state(None);
        assert!(state.move_selection(1).is_none());
        assert!(state.move_selection(-1).is_none());
        assert!(state.select(0).is_none());

        state.begin(1, ReviewCmd::Changed);
        state.begin(2, ReviewCmd::Untracked);
        state.finish(1, ok_result(&changed_raw(&["a.rs", "b.rs", "c.rs"])), false);
        state.finish(2, ok_result(""), false);

        assert!(state.move_selection(-1).is_none());
        assert_eq!(state.selected, 0);
        assert!(state.select(0).is_none());
        assert!(state.select(10).is_none());

        assert_eq!(state.move_selection(1).unwrap().path, "b.rs");
        assert_eq!(state.move_selection(10).unwrap().path, "c.rs");
        assert!(state.move_selection(1).is_none());
        assert_eq!(state.selected, 2);

        assert_eq!(state.move_selection(-10).unwrap().path, "a.rs");
        assert_eq!(state.move_selection(-1), None);
        assert_eq!(state.selected, 0);
    }

    #[test]
    fn base_de_revision_segun_worktree_y_base() {
        let mut sin_worktree = Task::new(TaskId(1), "t".into(), String::new(), 0);
        sin_worktree.use_worktree = false;
        sin_worktree.base = "origin/develop".into();
        assert_eq!(review_base(&sin_worktree, "origin/main"), None);

        let mut con_base = Task::new(TaskId(2), "t".into(), String::new(), 0);
        con_base.use_worktree = true;
        con_base.base = "  origin/develop  ".into();
        assert_eq!(
            review_base(&con_base, "origin/main").as_deref(),
            Some("origin/develop")
        );

        let mut base_en_blanco = Task::new(TaskId(3), "t".into(), String::new(), 0);
        base_en_blanco.use_worktree = true;
        base_en_blanco.base = "   ".into();
        assert_eq!(
            review_base(&base_en_blanco, "origin/main").as_deref(),
            Some("origin/main")
        );
    }

    #[test]
    fn cancel_all_devuelve_ids_e_ignora_respuestas_posteriores() {
        let mut state = make_state(Some("main"));
        state.begin(1, ReviewCmd::Changed);
        state.begin(2, ReviewCmd::Untracked);
        state.begin(3, ReviewCmd::File(make_file("a.rs", ChangeKind::Modified)));

        let mut ids = state.cancel_all();
        ids.sort_unstable();
        assert_eq!(ids, vec![1, 2, 3]);
        assert!(!state.has_command(1));
        assert!(!state.has_command(2));
        assert!(!state.has_command(3));
        assert!(state.cancel_all().is_empty());

        assert_eq!(
            state.finish(1, ok_result(&changed_raw(&["a.rs"])), false),
            ReviewStep::Ignored
        );
        assert_eq!(
            state.finish(2, ok_result(&untracked_raw(&["b.rs"])), false),
            ReviewStep::Ignored
        );
        assert_eq!(
            state.finish(3, ok_result("@@ -1 +1 @@\n-a\n+b\n"), false),
            ReviewStep::Ignored
        );
    }

    #[test]
    fn current_diff_es_none_si_corresponde_a_otro_archivo() {
        let mut state = make_state(None);
        assert!(state.current_diff().is_none());

        state.begin(1, ReviewCmd::Changed);
        state.begin(2, ReviewCmd::Untracked);
        state.finish(1, ok_result(&changed_raw(&["a.rs", "b.rs"])), false);
        let ReviewStep::Load(primero) = state.finish(2, ok_result(""), false) else {
            panic!("se esperaba Load");
        };
        assert!(state.current_diff().is_none());

        state.begin(3, ReviewCmd::File(primero));
        state.finish(3, ok_result("@@ -1 +1 @@\n-viejo\n+nuevo\n"), false);
        assert!(state.current_diff().is_some());

        let segundo = state.select(1).unwrap();
        assert_eq!(segundo.path, "b.rs");
        assert!(state.current_diff().is_none());

        state.begin(4, ReviewCmd::File(segundo));
        state.finish(4, ok_result("@@ -1 +1 @@\n-x\n+y\n"), false);
        assert!(state.current_diff().is_some());
    }

    #[test]
    fn prepare_rows_recalcula_con_cols_o_diff_nuevo_y_vacia_si_no_corresponde() {
        let mut state = make_state(None);
        assert_eq!(state.digits(), 3);
        assert!(state.rows().is_empty());

        state.begin(1, ReviewCmd::Changed);
        state.begin(2, ReviewCmd::Untracked);
        state.finish(1, ok_result(&changed_raw(&["a.rs", "b.rs"])), false);
        let ReviewStep::Load(primero) = state.finish(2, ok_result(""), false) else {
            panic!("se esperaba Load");
        };

        state.begin(3, ReviewCmd::File(primero.clone()));
        state.finish(3, ok_result("@@ -1,1 +1,1 @@\n+0123456789abcdef\n"), false);
        state.prepare_rows(8);
        assert_eq!(state.rows().len(), 4);
        assert_eq!(state.digits(), 3);

        state.prepare_rows(20);
        assert_eq!(state.rows().len(), 2);
        assert_eq!(state.digits(), 3);

        state.begin(4, ReviewCmd::File(primero));
        state.finish(
            4,
            ok_result("@@ -1200,1 +1200,2 @@\n+linea uno\n+linea dos\n"),
            false,
        );
        state.prepare_rows(20);
        assert_eq!(state.rows().len(), 3);
        assert_eq!(state.digits(), 4);

        state.select(1).unwrap();
        state.prepare_rows(20);
        assert!(state.rows().is_empty());
    }

    #[test]
    fn actualizar_mismo_archivo_conserva_desplazamiento_y_cambiar_lo_reinicia() {
        let mut state = make_state(None);
        state.begin(1, ReviewCmd::Changed);
        state.begin(2, ReviewCmd::Untracked);
        state.finish(1, ok_result(&changed_raw(&["b.rs", "c.rs"])), false);
        state.finish(2, ok_result(""), false);

        let elegido = state.select(1).unwrap();
        assert_eq!(elegido.path, "c.rs");
        state.begin(3, ReviewCmd::File(elegido.clone()));
        state.finish(3, ok_result("@@ -1 +1 @@\n-a\n+b\n"), false);

        state.scroll.window(20, 5);
        state.scroll.to(6);
        assert_eq!(state.scroll.top(), 6);

        state.begin(4, ReviewCmd::Changed);
        state.begin(5, ReviewCmd::Untracked);
        state.finish(4, ok_result(&changed_raw(&["a.rs", "b.rs", "c.rs"])), false);
        let ReviewStep::Load(actualizado) = state.finish(5, ok_result(""), false) else {
            panic!("se esperaba Load");
        };
        assert_eq!(actualizado.path, "c.rs");
        assert_eq!(state.selected, 2);
        assert_eq!(state.scroll.top(), 6);

        state.begin(6, ReviewCmd::File(actualizado));
        state.finish(6, ok_result("@@ -1 +1 @@\n-a\n+c\n"), false);
        assert_eq!(state.scroll.top(), 6);

        state.select(0).unwrap();
        assert_eq!(state.scroll.top(), 0);

        state.scroll.window(20, 5);
        state.scroll.to(4);
        assert_eq!(state.scroll.top(), 4);

        state.begin(7, ReviewCmd::Changed);
        state.begin(8, ReviewCmd::Untracked);
        state.finish(7, ok_result(&changed_raw(&["b.rs", "c.rs"])), false);
        state.finish(8, ok_result(""), false);
        assert_eq!(state.current().unwrap().path, "b.rs");
        assert_eq!(state.scroll.top(), 0);
    }

    #[test]
    fn list_window_revela_hacia_abajo_y_arriba_sin_revertir_desplazamiento_manual() {
        let mut state = make_state(None);
        state.begin(1, ReviewCmd::Changed);
        state.begin(2, ReviewCmd::Untracked);
        state.finish(
            1,
            ok_result(&changed_raw(&[
                "a.rs", "b.rs", "c.rs", "d.rs", "e.rs", "f.rs", "g.rs", "h.rs",
            ])),
            false,
        );
        state.finish(2, ok_result(""), false);

        assert_eq!(state.list_window(3), 0..3);

        state.select(5).unwrap();
        assert_eq!(state.list_window(3), 3..6);

        state.select(1).unwrap();
        assert_eq!(state.list_window(3), 1..4);

        assert!(state.list_scroll.by(4.0));
        assert_eq!(state.list_window(3), 5..8);
        assert_eq!(state.list_window(3), 5..8);

        state.select(0).unwrap();
        assert_eq!(state.list_window(0), 5..5);
        assert_eq!(state.list_window(3), 0..3);
    }

    #[test]
    fn totales_suma_lineas_y_trata_binarios_como_cero() {
        let mut state = make_state(None);
        assert_eq!(state.totals(), (0, 0));

        state.files = vec![
            ChangedFile {
                path: "a.rs".to_string(),
                old_path: None,
                kind: ChangeKind::Modified,
                added: Some(12),
                removed: Some(3),
                binary: false,
            },
            ChangedFile {
                path: "imagen.png".to_string(),
                old_path: None,
                kind: ChangeKind::Added,
                added: None,
                removed: None,
                binary: true,
            },
            ChangedFile {
                path: "nuevo.txt".to_string(),
                old_path: None,
                kind: ChangeKind::Untracked,
                added: None,
                removed: None,
                binary: false,
            },
            ChangedFile {
                path: "b.rs".to_string(),
                old_path: None,
                kind: ChangeKind::Modified,
                added: Some(5),
                removed: Some(7),
                binary: false,
            },
        ];

        assert_eq!(state.totals(), (17, 10));
    }

    #[test]
    fn teclas_del_visor_de_diffs() {
        assert_eq!(review_key(0, Some("escape"), None), Some(ReviewKey::Close));
        assert_eq!(review_key(0, Some("up"), None), Some(ReviewKey::Rows(-1)));
        assert_eq!(review_key(0, Some("down"), None), Some(ReviewKey::Rows(1)));
        assert_eq!(review_key(0, Some("left"), None), Some(ReviewKey::File(-1)));
        assert_eq!(review_key(0, Some("right"), None), Some(ReviewKey::File(1)));
        assert_eq!(
            review_key(0, Some("pageup"), None),
            Some(ReviewKey::Page(-1))
        );
        assert_eq!(
            review_key(0, Some("pagedown"), None),
            Some(ReviewKey::Page(1))
        );
        assert_eq!(review_key(0, Some("home"), None), Some(ReviewKey::Top));
        assert_eq!(review_key(0, Some("end"), None), Some(ReviewKey::Bottom));
        assert_eq!(
            review_key(0, Some("space"), Some(" ")),
            Some(ReviewKey::Page(1))
        );
        assert_eq!(
            review_key(keys::MOD_SHIFT, Some("space"), Some(" ")),
            Some(ReviewKey::Page(-1))
        );

        assert_eq!(review_key(0, Some("q"), Some("q")), Some(ReviewKey::Close));
        assert_eq!(
            review_key(0, Some("k"), Some("k")),
            Some(ReviewKey::Rows(-1))
        );
        assert_eq!(
            review_key(0, Some("j"), Some("j")),
            Some(ReviewKey::Rows(1))
        );
        assert_eq!(
            review_key(0, Some("p"), Some("p")),
            Some(ReviewKey::Change(-1))
        );
        assert_eq!(
            review_key(0, Some("n"), Some("n")),
            Some(ReviewKey::Change(1))
        );
        assert_eq!(review_key(0, Some("g"), Some("g")), Some(ReviewKey::Top));
        assert_eq!(
            review_key(keys::MOD_SHIFT, Some("g"), Some("G")),
            Some(ReviewKey::Bottom)
        );
        assert_eq!(
            review_key(0, Some("r"), Some("r")),
            Some(ReviewKey::Refresh)
        );

        for mods in [keys::MOD_CMD, keys::MOD_CTRL, keys::MOD_ALT] {
            assert_eq!(review_key(mods, Some("escape"), None), None);
            assert_eq!(review_key(mods, Some("space"), Some(" ")), None);
            assert_eq!(review_key(mods, Some("j"), Some("j")), None);
            assert_eq!(
                review_key(mods | keys::MOD_SHIFT, Some("g"), Some("G")),
                None
            );
        }

        assert_eq!(review_key(keys::MOD_SHIFT, Some("up"), None), None);
        assert_eq!(review_key(0, Some("x"), Some("x")), None);
        assert_eq!(review_key(0, None, None), None);
    }

    fn load_single_diff(paths: &[&str], diff_raw: &str) -> ReviewState {
        let mut state = make_state(None);
        state.begin(1, ReviewCmd::Changed);
        state.begin(2, ReviewCmd::Untracked);
        state.finish(1, ok_result(&changed_raw(paths)), false);
        let ReviewStep::Load(file) = state.finish(2, ok_result(""), false) else {
            panic!("se esperaba Load");
        };
        state.begin(3, ReviewCmd::File(file));
        state.finish(3, ok_result(diff_raw), false);
        state
    }

    #[test]
    fn cursor_inicial_en_primera_cambiada_y_sin_cambios_marcados() {
        let con_cambios =
            load_single_diff(&["a.rs"], "@@ -1,4 +1,4 @@\n ctx1\n ctx2\n-vieja\n+nueva\n");
        assert_eq!(con_cambios.cursor(), Some((0, 2)));
        assert_eq!(con_cambios.cursor_line().unwrap().text, "vieja");
        assert_eq!(con_cambios.cursor_line().unwrap().kind, LineKind::Removed);

        let solo_contexto = load_single_diff(&["a.rs"], "@@ -1,2 +1,2 @@\n uno\n dos\n");
        assert_eq!(solo_contexto.cursor(), Some((0, 0)));
        assert_eq!(solo_contexto.cursor_line().unwrap().text, "uno");

        let sin_lineas = load_single_diff(&["a.rs"], "");
        assert_eq!(sin_lineas.cursor(), None);
        assert_eq!(sin_lineas.cursor_line(), None);
    }

    #[test]
    fn cursor_cruza_fragmentos_extremos_y_pagina() {
        let mut state = load_single_diff(
            &["a.rs"],
            "@@ -1,2 +1,2 @@\n uno\n+dos\n@@ -10,3 +10,3 @@\n tres\n-cuatro\n cinco\n",
        );
        assert_eq!(state.cursor(), Some((0, 1)));

        assert!(!state.move_cursor(0));
        assert!(state.move_cursor(1));
        assert_eq!(state.cursor(), Some((1, 0)));
        assert_eq!(state.cursor_line().unwrap().text, "tres");

        assert!(state.move_cursor(-1));
        assert_eq!(state.cursor(), Some((0, 1)));

        assert!(state.move_cursor(-5));
        assert_eq!(state.cursor(), Some((0, 0)));
        assert!(!state.move_cursor(-1));

        assert!(state.move_cursor(10));
        assert_eq!(state.cursor(), Some((1, 2)));
        assert!(!state.move_cursor(1));

        assert!(state.cursor_to_edge(false));
        assert_eq!(state.cursor(), Some((0, 0)));
        assert!(!state.cursor_to_edge(false));

        assert!(state.cursor_to_edge(true));
        assert_eq!(state.cursor(), Some((1, 2)));
        assert!(!state.cursor_to_edge(true));

        state.prepare_rows(40);
        state.cursor_to_edge(false);
        state.scroll.to(0);
        assert_eq!(state.diff_window(3), 0..3);
        assert!(state.page_cursor(1));
        assert_eq!(state.cursor(), Some((0, 1)));
        assert!(state.page_cursor(1));
        assert_eq!(state.cursor(), Some((1, 0)));
        assert!(state.page_cursor(1));
        assert_eq!(state.cursor(), Some((1, 2)));
        assert!(!state.page_cursor(1));
    }

    #[test]
    fn cursor_se_conserva_y_recorta_al_actualizar() {
        let mut state = load_single_diff(
            &["a.rs"],
            "@@ -1,3 +1,3 @@\n uno\n+dos\n tres\n@@ -10,2 +10,2 @@\n cuatro\n+cinco\n",
        );
        let file = state.current().unwrap().clone();
        assert!(state.cursor_to_edge(true));
        assert_eq!(state.cursor(), Some((1, 1)));

        state.begin(10, ReviewCmd::File(file.clone()));
        state.finish(
            10,
            ok_result("@@ -1,3 +1,3 @@\n uno\n+dos\n tres\n@@ -10,2 +10,2 @@\n cuatro\n+seis\n"),
            false,
        );
        assert_eq!(state.cursor(), Some((1, 1)));
        assert_eq!(state.cursor_line().unwrap().text, "seis");

        state.begin(11, ReviewCmd::File(file.clone()));
        state.finish(
            11,
            ok_result("@@ -1,3 +1,3 @@\n uno\n+dos\n tres\n@@ -10,1 +10,1 @@\n cuatro\n"),
            false,
        );
        assert_eq!(state.cursor(), Some((1, 0)));

        state.begin(12, ReviewCmd::File(file.clone()));
        state.finish(12, ok_result("@@ -1,2 +1,2 @@\n uno\n+dos\n"), false);
        assert_eq!(state.cursor(), Some((0, 1)));

        state.begin(13, ReviewCmd::File(file));
        state.finish(13, ok_result(""), false);
        assert_eq!(state.cursor(), None);
        assert_eq!(state.cursor_line(), None);
    }

    #[test]
    fn cursor_se_reinicia_al_cambiar_de_archivo() {
        let mut state = load_single_diff(&["a.rs", "b.rs"], "@@ -1,3 +1,3 @@\n uno\n+dos\n tres\n");
        assert_eq!(state.cursor(), Some((0, 1)));
        assert!(state.move_cursor(1));
        assert_eq!(state.cursor(), Some((0, 2)));

        let segundo = state.select(1).unwrap();
        assert_eq!(segundo.path, "b.rs");
        assert_eq!(state.cursor(), None);
        assert_eq!(state.cursor_line(), None);

        state.begin(10, ReviewCmd::File(segundo));
        state.finish(10, ok_result("@@ -1,2 +1,2 @@\n ctx\n-quitada\n"), false);
        assert_eq!(state.cursor(), Some((0, 1)));
        assert_eq!(state.cursor_line().unwrap().text, "quitada");

        state.begin(11, ReviewCmd::Changed);
        state.begin(12, ReviewCmd::Untracked);
        state.finish(11, ok_result(&changed_raw(&["a.rs"])), false);
        state.finish(12, ok_result(""), false);
        assert_eq!(state.current().unwrap().path, "a.rs");
        assert_eq!(state.cursor(), None);
    }

    #[test]
    fn fila_de_encabezado_y_nota_no_son_seleccionables() {
        let mut state = load_single_diff(
            &["a.rs"],
            "@@ -1,2 +1,2 @@ fn prueba()\n ctx\n-vieja\n\\ No newline at end of file\n",
        );
        state.prepare_rows(40);
        assert_eq!(state.rows().len(), 4);
        assert_eq!(state.cursor(), Some((0, 1)));

        assert!(!state.cursor_to_row(0));
        assert_eq!(state.cursor(), Some((0, 1)));

        assert!(!state.cursor_to_row(3));
        assert_eq!(state.cursor(), Some((0, 1)));

        assert!(!state.cursor_to_row(99));
        assert_eq!(state.cursor(), Some((0, 1)));

        assert!(state.cursor_to_row(1));
        assert_eq!(state.cursor(), Some((0, 0)));
        assert!(!state.cursor_to_row(1));
    }

    #[test]
    fn diff_window_muestra_cursor_hacia_abajo_y_arriba_y_respeta_la_rueda() {
        let mut state = load_single_diff(
            &["a.rs"],
            "@@ -1,7 +1,7 @@\n l0\n+l1\n l2\n l3\n l4\n l5\n l6\n",
        );
        state.prepare_rows(40);
        assert_eq!(state.rows().len(), 8);
        assert_eq!(state.cursor(), Some((0, 1)));

        assert_eq!(state.diff_window(3), 0..3);

        assert!(state.move_cursor(4));
        assert_eq!(state.cursor(), Some((0, 5)));
        assert_eq!(state.diff_window(3), 4..7);

        assert!(state.move_cursor(-4));
        assert_eq!(state.cursor(), Some((0, 1)));
        assert_eq!(state.diff_window(3), 2..5);

        assert!(state.scroll.by(3.0));
        assert_eq!(state.diff_window(3), 5..8);
        assert_eq!(state.diff_window(3), 5..8);
    }

    #[test]
    fn diff_window_con_linea_partida_en_varias_filas() {
        let mut state = load_single_diff(
            &["a.rs"],
            "@@ -1,4 +1,4 @@\n+uno\n dos\n 0123456789abcdef\n fin\n",
        );
        state.prepare_rows(8);
        assert_eq!(state.rows().len(), 7);
        assert_eq!(state.cursor(), Some((0, 0)));

        assert_eq!(state.diff_window(4), 0..4);

        assert!(state.move_cursor(2));
        assert_eq!(state.cursor(), Some((0, 2)));
        assert_eq!(state.diff_window(4), 2..6);

        state.scroll.to(0);
        assert_eq!(state.diff_window(2), 0..2);
        assert!(state.move_cursor(-1));
        assert!(state.move_cursor(1));
        assert_eq!(state.diff_window(2), 3..5);

        assert!(state.cursor_to_row(1));
        assert_eq!(state.cursor(), Some((0, 0)));
        assert!(state.cursor_to_row(5));
        assert_eq!(state.cursor(), Some((0, 2)));
    }

    #[test]
    fn diff_window_con_diff_cortado_muestra_el_aviso_al_ir_al_final() {
        let mut state = make_state(None);
        state.begin(1, ReviewCmd::Changed);
        state.begin(2, ReviewCmd::Untracked);
        state.finish(1, ok_result(&changed_raw(&["a.rs"])), false);
        let ReviewStep::Load(file) = state.finish(2, ok_result(""), false) else {
            panic!("se esperaba Load");
        };
        state.begin(3, ReviewCmd::File(file));
        state.finish(
            3,
            ok_result("@@ -1,6 +1,6 @@\n+l0\n l1\n l2\n l3\n l4\n l5\n"),
            true,
        );
        state.prepare_rows(80);
        assert_eq!(state.rows().len(), 8);
        assert_eq!(state.rows().last().unwrap().kind, RowKind::Note);

        assert_eq!(state.diff_window(4), 0..4);
        assert!(state.cursor_to_edge(true));
        let window = state.diff_window(4);
        assert_eq!(window, 4..8);
        assert!(window.contains(&(state.rows().len() - 1)));
    }

    #[test]
    fn diff_window_incluye_comentario_al_mover_el_cursor_a_su_linea() {
        let mut state = load_single_diff(&["a.rs"], "@@ -1,5 +1,5 @@\n+l0\n l1\n l2\n l3\n l4\n");
        state.set_notes(vec![make_note(
            1,
            "a.rs",
            NoteSide::New,
            3,
            "l2",
            "revisar esto",
            None,
        )]);
        state.prepare_rows(80);
        assert_eq!(state.rows().len(), 8);
        assert_eq!(state.rows()[4].kind, RowKind::Comment);
        assert_eq!(state.rows()[5].kind, RowKind::Comment);

        assert_eq!(state.diff_window(4), 0..4);
        assert!(state.move_cursor(2));
        assert_eq!(state.cursor(), Some((0, 2)));
        assert_eq!(state.diff_window(4), 2..6);
    }

    #[test]
    fn diff_window_con_comentario_mas_alto_que_la_capacidad_empieza_en_la_linea() {
        let mut state = load_single_diff(&["a.rs"], "@@ -1,5 +1,5 @@\n+l0\n l1\n l2\n l3\n l4\n");
        state.set_notes(vec![make_note(
            1,
            "a.rs",
            NoteSide::New,
            3,
            "l2",
            "uno\ndos\ntres\ncuatro",
            None,
        )]);
        state.prepare_rows(80);
        assert_eq!(state.rows().len(), 11);
        assert_eq!(row_line(&state.rows()[3]), Some((0, 2)));
        assert!(
            state.rows()[4..9]
                .iter()
                .all(|row| row.kind == RowKind::Comment)
        );

        assert_eq!(state.diff_window(4), 0..4);
        assert!(state.move_cursor(2));
        assert_eq!(state.cursor(), Some((0, 2)));
        assert_eq!(state.diff_window(4), 3..7);
    }

    #[test]
    fn teclas_de_comentarios_en_el_visor() {
        assert_eq!(review_key(0, Some("enter"), None), Some(ReviewKey::Comment));
        assert_eq!(
            review_key(0, Some("c"), Some("c")),
            Some(ReviewKey::Comment)
        );
        assert_eq!(
            review_key(0, Some("backspace"), None),
            Some(ReviewKey::DeleteNote)
        );
        assert_eq!(
            review_key(0, Some("d"), Some("d")),
            Some(ReviewKey::DeleteNote)
        );
        assert_eq!(review_key(0, Some("s"), Some("s")), Some(ReviewKey::Send));

        assert_eq!(review_key(keys::MOD_SHIFT, Some("enter"), None), None);
        assert_eq!(review_key(keys::MOD_SHIFT, Some("backspace"), None), None);
        assert_eq!(review_key(keys::MOD_SHIFT, Some("c"), Some("C")), None);
        assert_eq!(review_key(keys::MOD_SHIFT, Some("d"), Some("D")), None);
        assert_eq!(review_key(keys::MOD_SHIFT, Some("s"), Some("S")), None);

        for mods in [keys::MOD_CMD, keys::MOD_CTRL, keys::MOD_ALT] {
            assert_eq!(review_key(mods, Some("enter"), None), None);
            assert_eq!(review_key(mods, Some("backspace"), None), None);
            assert_eq!(review_key(mods, Some("c"), Some("c")), None);
            assert_eq!(review_key(mods, Some("d"), Some("d")), None);
            assert_eq!(review_key(mods, Some("s"), Some("s")), None);
        }
    }

    fn make_note(
        id: u64,
        path: &str,
        side: NoteSide,
        line: u32,
        quote: &str,
        text: &str,
        sent: Option<u64>,
    ) -> ReviewNote {
        ReviewNote {
            id,
            path: path.to_string(),
            side,
            line,
            quote: quote.to_string(),
            text: text.to_string(),
            created: 0,
            sent,
            reviewer: None,
        }
    }

    #[test]
    fn place_notes_cubre_los_cinco_casos_y_filtra_por_ruta() {
        let larga = format!("{}EXTRA", "a".repeat(300));
        let diff_raw = format!("@@ -1,3 +1,3 @@\n-vieja\n+{larga}\n cambio\n");
        let diff = parse_file_diff(&diff_raw, false);

        let cita_300 = "a".repeat(300);
        let notes = vec![
            make_note(
                5,
                "src/otra.rs",
                NoteSide::New,
                1,
                &cita_300,
                "de otro archivo",
                None,
            ),
            make_note(
                4,
                "src/a.rs",
                NoteSide::New,
                2,
                "texto distinto",
                "pendiente modificada",
                None,
            ),
            make_note(
                3,
                "src/a.rs",
                NoteSide::New,
                99,
                "ausente",
                "pendiente sin linea",
                None,
            ),
            make_note(
                2,
                "src/a.rs",
                NoteSide::New,
                1,
                &cita_300,
                "pendiente igual",
                None,
            ),
            make_note(
                1,
                "src/a.rs",
                NoteSide::Old,
                1,
                "vieja",
                "enviado igual",
                Some(10),
            ),
            make_note(
                6,
                "src/a.rs",
                NoteSide::New,
                2,
                "vieja cita",
                "enviado distinto",
                Some(11),
            ),
            make_note(
                7,
                "src/a.rs",
                NoteSide::New,
                50,
                "ausente",
                "enviado sin linea",
                Some(12),
            ),
        ];

        let placed = place_notes(&diff, "src/a.rs", &notes);
        assert_eq!(
            placed,
            vec![
                RowNote {
                    at: Some((0, 0)),
                    label: "Enviado al agente".to_string(),
                    text: "enviado igual".to_string(),
                    sent: true,
                    minor: false,
                },
                RowNote {
                    at: Some((0, 1)),
                    label: "Comentario".to_string(),
                    text: "pendiente igual".to_string(),
                    sent: false,
                    minor: false,
                },
                RowNote {
                    at: Some((0, 2)),
                    label: "Comentario · la línea cambió".to_string(),
                    text: "pendiente modificada".to_string(),
                    sent: false,
                    minor: false,
                },
                RowNote {
                    at: None,
                    label: "Comentario en la línea 99 · ya no está en el diff".to_string(),
                    text: "pendiente sin linea".to_string(),
                    sent: false,
                    minor: false,
                },
            ]
        );
    }

    #[test]
    fn place_notes_etiquetas_y_minor_del_revisor() {
        let diff = parse_file_diff("@@ -1,3 +1,3 @@\n-vieja\n+uno\n+dos\n tres\n", false);
        let mut imp_en_linea = make_note(1, "src/a.rs", NoteSide::New, 1, "uno", "imp ok", None);
        imp_en_linea.reviewer = Some(Importance::Important);

        let mut men_en_linea = make_note(2, "src/a.rs", NoteSide::New, 1, "uno", "men ok", None);
        men_en_linea.reviewer = Some(Importance::Minor);

        let mut imp_cambio = make_note(3, "src/a.rs", NoteSide::New, 2, "otra", "imp cambio", None);
        imp_cambio.reviewer = Some(Importance::Important);

        let mut men_cambio = make_note(4, "src/a.rs", NoteSide::New, 2, "otra", "men cambio", None);
        men_cambio.reviewer = Some(Importance::Minor);

        let mut imp_fuera = make_note(
            5,
            "src/a.rs",
            NoteSide::New,
            42,
            "ausente",
            "imp fuera",
            None,
        );
        imp_fuera.reviewer = Some(Importance::Important);

        let mut men_fuera = make_note(
            6,
            "src/a.rs",
            NoteSide::New,
            43,
            "ausente",
            "men fuera",
            None,
        );
        men_fuera.reviewer = Some(Importance::Minor);

        let mut imp_enviado = make_note(
            7,
            "src/a.rs",
            NoteSide::New,
            3,
            "tres",
            "imp enviado",
            Some(10),
        );
        imp_enviado.reviewer = Some(Importance::Important);

        let mut men_enviado = make_note(
            8,
            "src/a.rs",
            NoteSide::New,
            3,
            "tres",
            "men enviado",
            Some(11),
        );
        men_enviado.reviewer = Some(Importance::Minor);

        let mut enviado_cambio = make_note(
            9,
            "src/a.rs",
            NoteSide::New,
            2,
            "distinta",
            "oculto 1",
            Some(12),
        );
        enviado_cambio.reviewer = Some(Importance::Important);

        let mut enviado_fuera = make_note(
            10,
            "src/a.rs",
            NoteSide::New,
            99,
            "ausente",
            "oculto 2",
            Some(13),
        );
        enviado_fuera.reviewer = Some(Importance::Minor);

        let notes = vec![
            imp_en_linea,
            men_en_linea,
            imp_cambio,
            men_cambio,
            imp_fuera,
            men_fuera,
            imp_enviado,
            men_enviado,
            enviado_cambio,
            enviado_fuera,
        ];

        let placed = place_notes(&diff, "src/a.rs", &notes);
        assert_eq!(
            placed,
            vec![
                RowNote {
                    at: Some((0, 1)),
                    label: "Revisor · importante".to_string(),
                    text: "imp ok".to_string(),
                    sent: false,
                    minor: false,
                },
                RowNote {
                    at: Some((0, 1)),
                    label: "Revisor · menor".to_string(),
                    text: "men ok".to_string(),
                    sent: false,
                    minor: true,
                },
                RowNote {
                    at: Some((0, 2)),
                    label: "Revisor · importante · la línea cambió".to_string(),
                    text: "imp cambio".to_string(),
                    sent: false,
                    minor: false,
                },
                RowNote {
                    at: Some((0, 2)),
                    label: "Revisor · menor · la línea cambió".to_string(),
                    text: "men cambio".to_string(),
                    sent: false,
                    minor: true,
                },
                RowNote {
                    at: Some((0, 3)),
                    label: "Revisor · importante · enviado al agente".to_string(),
                    text: "imp enviado".to_string(),
                    sent: true,
                    minor: false,
                },
                RowNote {
                    at: Some((0, 3)),
                    label: "Revisor · menor · enviado al agente".to_string(),
                    text: "men enviado".to_string(),
                    sent: true,
                    minor: false,
                },
                RowNote {
                    at: None,
                    label: "Revisor · importante · línea 42".to_string(),
                    text: "imp fuera".to_string(),
                    sent: false,
                    minor: false,
                },
                RowNote {
                    at: None,
                    label: "Revisor · menor · línea 43".to_string(),
                    text: "men fuera".to_string(),
                    sent: false,
                    minor: true,
                },
            ]
        );
    }

    #[test]
    fn pending_count_y_pending_total_y_filas_de_comentario_no_seleccionables() {
        let mut state = load_single_diff(&["a.rs", "b.rs"], "@@ -1,2 +1,2 @@\n uno\n+dos\n");
        state.set_notes(vec![
            make_note(1, "a.rs", NoteSide::New, 2, "dos", "revisar", None),
            make_note(2, "a.rs", NoteSide::New, 1, "uno", "enviado", Some(5)),
            make_note(3, "b.rs", NoteSide::New, 1, "x", "otro archivo", None),
        ]);

        assert_eq!(state.pending_count("a.rs"), 1);
        assert_eq!(state.pending_count("b.rs"), 1);
        assert_eq!(state.pending_count("c.rs"), 0);
        assert_eq!(state.pending_total(), 2);

        state.prepare_rows(40);
        let comment_row = state
            .rows()
            .iter()
            .position(|row| row.kind == RowKind::Comment)
            .unwrap();
        let sent_row = state
            .rows()
            .iter()
            .position(|row| row.kind == RowKind::CommentSent)
            .unwrap();
        assert_eq!(row_line(&state.rows()[comment_row]), None);
        assert_eq!(row_line(&state.rows()[sent_row]), None);
        assert!(!state.cursor_to_row(comment_row));
        assert!(!state.cursor_to_row(sent_row));
    }

    #[test]
    fn borrado_de_comentario_en_dos_pasos() {
        let diff = parse_file_diff("@@ -10,1 +10,1 @@\n-vieja\n+nueva\n", false);
        let mut task = Task::new(TaskId(1), "t".into(), String::new(), 0);
        let id1 = task
            .add_note(
                "src/a.rs".into(),
                NoteSide::New,
                10,
                "a".into(),
                "primero".into(),
                1,
            )
            .unwrap();
        let id2 = task
            .add_note(
                "src/a.rs".into(),
                NoteSide::New,
                10,
                "a".into(),
                "segundo".into(),
                2,
            )
            .unwrap();
        let id_old = task
            .add_note(
                "src/a.rs".into(),
                NoteSide::Old,
                10,
                "vieja".into(),
                "en vieja".into(),
                3,
            )
            .unwrap();
        let pending = task.pending_notes();
        let mut pending_delete = None;

        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&pending, "src/a.rs", Some(&diff), Some((NoteSide::New, 99))),
            ),
            NoteDeleteStep::None
        );
        assert_eq!(pending_delete, None);

        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&pending, "src/a.rs", Some(&diff), Some((NoteSide::New, 10))),
            ),
            NoteDeleteStep::Confirm {
                id: id2,
                off_diff_line: None,
            }
        );
        assert_eq!(pending_delete, Some(id2));

        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&pending, "src/a.rs", Some(&diff), Some((NoteSide::Old, 10))),
            ),
            NoteDeleteStep::Confirm {
                id: id_old,
                off_diff_line: None,
            }
        );
        assert_eq!(pending_delete, Some(id_old));

        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&pending, "src/a.rs", Some(&diff), Some((NoteSide::Old, 10))),
            ),
            NoteDeleteStep::Delete(id_old)
        );
        assert_eq!(pending_delete, None);

        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&pending, "src/a.rs", Some(&diff), Some((NoteSide::New, 10))),
            ),
            NoteDeleteStep::Confirm {
                id: id2,
                off_diff_line: None,
            }
        );
        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&pending, "src/b.rs", Some(&diff), Some((NoteSide::New, 10))),
            ),
            NoteDeleteStep::None
        );
        assert_eq!(pending_delete, None);

        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&pending, "src/a.rs", Some(&diff), Some((NoteSide::New, 10))),
            ),
            NoteDeleteStep::Confirm {
                id: id2,
                off_diff_line: None,
            }
        );
        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&pending, "src/a.rs", Some(&diff), Some((NoteSide::New, 10))),
            ),
            NoteDeleteStep::Delete(id2)
        );
        assert_eq!(pending_delete, None);
        assert_ne!(id1, id2);
    }

    #[test]
    fn borrado_fuera_del_diff_del_ultimo_al_primero_sin_cursor_y_sin_tocar_enviados() {
        let diff = parse_file_diff("@@ -1,2 +1,2 @@\n uno\n+dos\n", false);
        let en_linea = make_note(1, "src/a.rs", NoteSide::New, 2, "dos", "en linea", None);
        let fuera_10 = make_note(2, "src/a.rs", NoteSide::New, 10, "a", "fuera 10", None);
        let fuera_20_a = make_note(3, "src/a.rs", NoteSide::New, 20, "b", "fuera 20 a", None);
        let fuera_20_b = make_note(4, "src/a.rs", NoteSide::New, 20, "b", "fuera 20 b", None);
        let enviado_cursor = make_note(5, "src/a.rs", NoteSide::New, 1, "uno", "enviado", Some(9));
        let enviado_fuera = make_note(6, "src/a.rs", NoteSide::New, 99, "z", "enviado", Some(9));
        let otro_archivo = make_note(7, "src/b.rs", NoteSide::New, 50, "x", "otro", None);

        let mut notes = vec![
            &en_linea,
            &fuera_10,
            &fuera_20_a,
            &fuera_20_b,
            &enviado_cursor,
            &enviado_fuera,
            &otro_archivo,
        ];
        let mut pending_delete = None;

        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&notes, "src/a.rs", Some(&diff), Some((NoteSide::New, 2))),
            ),
            NoteDeleteStep::Confirm {
                id: 1,
                off_diff_line: None,
            }
        );

        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&notes, "src/a.rs", Some(&diff), Some((NoteSide::New, 1))),
            ),
            NoteDeleteStep::Confirm {
                id: 4,
                off_diff_line: Some(20),
            }
        );
        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&notes, "src/a.rs", Some(&diff), Some((NoteSide::New, 1))),
            ),
            NoteDeleteStep::Delete(4)
        );
        notes.retain(|n| n.id != 4);

        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&notes, "src/a.rs", Some(&diff), Some((NoteSide::New, 1))),
            ),
            NoteDeleteStep::Confirm {
                id: 3,
                off_diff_line: Some(20),
            }
        );
        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&notes, "src/a.rs", Some(&diff), Some((NoteSide::New, 1))),
            ),
            NoteDeleteStep::Delete(3)
        );
        notes.retain(|n| n.id != 3);

        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&notes, "src/a.rs", None, None),
            ),
            NoteDeleteStep::Confirm {
                id: 2,
                off_diff_line: Some(10),
            }
        );
        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&notes, "src/a.rs", None, None),
            ),
            NoteDeleteStep::Delete(2)
        );
        notes.retain(|n| n.id != 2);

        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&notes, "src/a.rs", Some(&diff), Some((NoteSide::New, 1))),
            ),
            NoteDeleteStep::None
        );
        assert_eq!(pending_delete, None);

        notes.retain(|n| n.id != 1);
        assert_eq!(
            step_note_delete(
                &mut pending_delete,
                delete_note_target(&notes, "src/a.rs", None, None),
            ),
            NoteDeleteStep::None
        );
    }

    fn make_file_counts(
        path: &str,
        kind: ChangeKind,
        added: Option<u32>,
        removed: Option<u32>,
    ) -> ChangedFile {
        ChangedFile {
            path: path.to_string(),
            old_path: None,
            kind,
            added,
            removed,
            binary: false,
        }
    }

    fn make_mark(
        kind: ChangeKind,
        added: Option<u32>,
        removed: Option<u32>,
        len: Option<u64>,
        modified: Option<SystemTime>,
    ) -> FileMark {
        FileMark {
            kind,
            added,
            removed,
            len,
            modified,
        }
    }

    #[test]
    fn tecla_marcar_como_visto() {
        assert_eq!(
            review_key(0, Some("m"), Some("m")),
            Some(ReviewKey::ToggleSeen)
        );
        assert_eq!(
            review_key(keys::MOD_SHIFT, Some("m"), Some("M")),
            Some(ReviewKey::Merge)
        );
        for mods in [keys::MOD_CMD, keys::MOD_CTRL, keys::MOD_ALT] {
            assert_eq!(review_key(mods, Some("m"), Some("m")), None);
            assert_eq!(
                review_key(mods | keys::MOD_SHIFT, Some("m"), Some("M")),
                None
            );
        }
        let pos_archivo = REVIEW_KEYS
            .iter()
            .position(|(teclas, _)| *teclas == "←→")
            .unwrap();
        assert_eq!(
            REVIEW_KEYS[pos_archivo - 1],
            ("n  p", "Cambio siguiente o anterior")
        );
        assert_eq!(
            REVIEW_KEYS[pos_archivo],
            ("←→", "Archivo anterior o siguiente")
        );
        assert_eq!(
            REVIEW_KEYS[pos_archivo + 1],
            ("m", "Marcar el archivo como visto y pasar al siguiente")
        );
        assert!(REVIEW_KEYS.contains(&("M", "Aprobar y mergear el PR")));
    }

    #[test]
    fn prune_seen_conserva_sin_cambios_y_no_consulta_los_no_vistos() {
        let t1 = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let files = vec![
            make_file_counts("a.rs", ChangeKind::Modified, Some(3), Some(1)),
            make_file_counts("b.rs", ChangeKind::Added, Some(5), Some(0)),
            make_file_counts("c.rs", ChangeKind::Modified, Some(2), Some(2)),
        ];
        let mut seen = SeenFiles::new();
        seen.insert(
            "a.rs".to_string(),
            make_mark(ChangeKind::Modified, Some(3), Some(1), Some(42), Some(t1)),
        );

        let consultados = std::cell::RefCell::new(Vec::new());
        let quito = prune_seen(&mut seen, &files, |file| {
            consultados.borrow_mut().push(file.path.clone());
            make_mark(file.kind, file.added, file.removed, Some(42), Some(t1))
        });

        assert!(!quito);
        assert!(seen.contains_key("a.rs"));
        assert_eq!(consultados.into_inner(), vec!["a.rs".to_string()]);
    }

    #[test]
    fn prune_seen_quita_por_cantidad_fecha_o_ausencia() {
        let t1 = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let t2 = SystemTime::UNIX_EPOCH + Duration::from_secs(200);
        let files = vec![
            make_file_counts("igual.rs", ChangeKind::Modified, Some(1), Some(1)),
            make_file_counts("cantidad.rs", ChangeKind::Modified, Some(4), Some(1)),
            make_file_counts("fecha.rs", ChangeKind::Modified, Some(2), Some(0)),
            make_file_counts("no_visto.rs", ChangeKind::Modified, Some(9), Some(0)),
        ];
        let mut seen = SeenFiles::new();
        seen.insert(
            "igual.rs".to_string(),
            make_mark(ChangeKind::Modified, Some(1), Some(1), Some(10), Some(t1)),
        );
        seen.insert(
            "cantidad.rs".to_string(),
            make_mark(ChangeKind::Modified, Some(2), Some(1), Some(10), Some(t1)),
        );
        seen.insert(
            "fecha.rs".to_string(),
            make_mark(ChangeKind::Modified, Some(2), Some(0), Some(10), Some(t1)),
        );
        seen.insert(
            "borrado.rs".to_string(),
            make_mark(ChangeKind::Modified, Some(1), Some(0), Some(10), Some(t1)),
        );

        let consultados = std::cell::RefCell::new(Vec::new());
        let quito = prune_seen(&mut seen, &files, |file| {
            consultados.borrow_mut().push(file.path.clone());
            let fecha = if file.path == "fecha.rs" { t2 } else { t1 };
            make_mark(file.kind, file.added, file.removed, Some(10), Some(fecha))
        });

        assert!(quito);
        assert_eq!(seen.len(), 1);
        assert!(seen.contains_key("igual.rs"));
        assert!(!seen.contains_key("cantidad.rs"));
        assert!(!seen.contains_key("fecha.rs"));
        assert!(!seen.contains_key("borrado.rs"));
        let mut consultados = consultados.into_inner();
        consultados.sort();
        assert_eq!(consultados, vec!["cantidad.rs", "fecha.rs", "igual.rs"]);
    }

    #[test]
    fn marca_de_visto_usa_la_carga_mostrada_y_no_una_posterior_en_curso() {
        let t1 = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let t2 = SystemTime::UNIX_EPOCH + Duration::from_secs(200);
        let mut state = make_state(None);
        state.begin(1, ReviewCmd::Changed);
        state.begin(2, ReviewCmd::Untracked);
        state.finish(1, ok_result(&changed_raw(&["a.rs", "b.rs"])), false);
        let ReviewStep::Load(primero) = state.finish(2, ok_result(""), false) else {
            panic!("se esperaba Load");
        };
        assert_eq!(state.seen_mark(), None);

        let marca_v1 = make_mark(
            primero.kind,
            primero.added,
            primero.removed,
            Some(10),
            Some(t1),
        );
        state.loading_mark = Some((primero.path.clone(), marca_v1.clone()));
        state.begin(3, ReviewCmd::File(primero.clone()));
        assert_eq!(state.seen_mark(), None);

        state.finish(3, ok_result("@@ -1 +1 @@\n-uno\n+dos\n"), false);
        assert_eq!(state.seen_mark(), Some(&marca_v1));

        let marca_v2 = make_mark(
            primero.kind,
            primero.added,
            primero.removed,
            Some(25),
            Some(t2),
        );
        state.loading_mark = Some((primero.path.clone(), marca_v2.clone()));
        state.begin(4, ReviewCmd::File(primero));
        assert_eq!(state.seen_mark(), Some(&marca_v1));

        state.finish(4, ok_result("@@ -1 +1 @@\n-uno\n+tres\n"), false);
        assert_eq!(state.seen_mark(), Some(&marca_v2));

        state.select(1).unwrap();
        assert_eq!(state.seen_mark(), None);

        state.begin(5, ReviewCmd::Changed);
        state.begin(6, ReviewCmd::Untracked);
        state.finish(5, ok_result(""), false);
        state.finish(6, ok_result(""), false);
        assert_eq!(state.shown_mark, None);
        assert_eq!(state.seen_mark(), None);
    }

    #[test]
    fn toggle_commits_en_sus_cuatro_casos() {
        let mut fija = load_single_diff(&["a.rs"], "@@ -1,3 +1,3 @@\n uno\n+dos\n tres\n");
        fija.base = Some("origin/main".to_string());
        fija.own_base = true;
        fija.scroll.window(20, 5);
        fija.scroll.to(4);
        assert_eq!(fija.cursor(), Some((0, 1)));
        assert_eq!(
            fija.toggle_commits(Some("origin/dev".to_string())),
            CommitsToggle::Fixed
        );
        assert_eq!(fija.base.as_deref(), Some("origin/main"));
        assert_eq!(fija.cursor(), Some((0, 1)));
        assert_eq!(fija.scroll.top(), 4);

        let mut proyecto = load_single_diff(&["a.rs"], "@@ -1,3 +1,3 @@\n uno\n+dos\n tres\n");
        proyecto.scroll.window(20, 5);
        proyecto.scroll.to(3);
        assert_eq!(proyecto.cursor(), Some((0, 1)));
        assert_eq!(proyecto.toggle_commits(None), CommitsToggle::NoBase);
        assert_eq!(proyecto.base, None);
        assert_eq!(proyecto.cursor(), Some((0, 1)));
        assert_eq!(proyecto.scroll.top(), 3);

        assert_eq!(
            proyecto.toggle_commits(Some("origin/main".to_string())),
            CommitsToggle::On
        );
        assert_eq!(proyecto.base.as_deref(), Some("origin/main"));
        assert_eq!(proyecto.cursor(), None);
        assert_eq!(proyecto.scroll.top(), 0);

        proyecto.scroll.window(20, 5);
        proyecto.scroll.to(5);
        proyecto.cursor = Some((0, 2));
        assert_eq!(proyecto.toggle_commits(None), CommitsToggle::Off);
        assert_eq!(proyecto.base, None);
        assert_eq!(proyecto.cursor(), None);
        assert_eq!(proyecto.scroll.top(), 0);
    }

    #[test]
    fn tecla_commits_sin_subir() {
        assert_eq!(
            review_key(0, Some("b"), Some("b")),
            Some(ReviewKey::Commits)
        );
        assert_eq!(review_key(keys::MOD_SHIFT, Some("b"), Some("B")), None);
        for mods in [keys::MOD_CMD, keys::MOD_CTRL, keys::MOD_ALT] {
            assert_eq!(review_key(mods, Some("b"), Some("b")), None);
        }
        let pos_refresh = REVIEW_KEYS
            .iter()
            .position(|(teclas, _)| *teclas == "r")
            .unwrap();
        assert_eq!(
            REVIEW_KEYS[pos_refresh + 1],
            ("b", "Sumar o quitar los commits sin subir")
        );
    }

    #[test]
    fn change_target_varios_grupos_y_fragmentos() {
        let diff = parse_file_diff(
            concat!(
                "@@ -1,8 +1,9 @@\n",
                " ctx0\n",
                "-quitar1\n",
                "+agregar1\n",
                "+agregar2\n",
                " ctx4\n",
                "+solo_agregar\n",
                " ctx6\n",
                "@@ -20,4 +21,4 @@\n",
                "-hunk2_a\n",
                "-hunk2_b\n",
                " ctx2\n",
                "+hunk2_c\n",
            ),
            false,
        );

        assert_eq!(change_target(&diff, None, true), Some((0, 1)));
        assert_eq!(change_target(&diff, None, false), Some((1, 3)));

        assert_eq!(change_target(&diff, Some((0, 0)), true), Some((0, 1)));
        assert_eq!(change_target(&diff, Some((0, 0)), false), None);

        assert_eq!(change_target(&diff, Some((0, 1)), true), Some((0, 5)));
        assert_eq!(change_target(&diff, Some((0, 1)), false), None);

        assert_eq!(change_target(&diff, Some((0, 2)), true), Some((0, 5)));
        assert_eq!(change_target(&diff, Some((0, 2)), false), Some((0, 1)));
        assert_eq!(change_target(&diff, Some((0, 3)), false), Some((0, 1)));

        assert_eq!(change_target(&diff, Some((0, 4)), true), Some((0, 5)));
        assert_eq!(change_target(&diff, Some((0, 4)), false), Some((0, 1)));

        assert_eq!(change_target(&diff, Some((0, 5)), true), Some((1, 0)));
        assert_eq!(change_target(&diff, Some((0, 5)), false), Some((0, 1)));

        assert_eq!(change_target(&diff, Some((1, 0)), true), Some((1, 3)));
        assert_eq!(change_target(&diff, Some((1, 0)), false), Some((0, 5)));

        assert_eq!(change_target(&diff, Some((1, 1)), true), Some((1, 3)));
        assert_eq!(change_target(&diff, Some((1, 1)), false), Some((1, 0)));

        assert_eq!(change_target(&diff, Some((1, 3)), true), None);
        assert_eq!(change_target(&diff, Some((1, 3)), false), Some((1, 0)));
    }

    #[test]
    fn change_target_sin_cambios_y_diff_vacio() {
        let solo_contexto = parse_file_diff("@@ -1,3 +1,3 @@\n a\n b\n c\n", false);
        assert_eq!(change_target(&solo_contexto, None, true), None);
        assert_eq!(change_target(&solo_contexto, None, false), None);
        assert_eq!(change_target(&solo_contexto, Some((0, 1)), true), None);
        assert_eq!(change_target(&solo_contexto, Some((0, 1)), false), None);

        let vacio = parse_file_diff("", false);
        assert_eq!(change_target(&vacio, None, true), None);
        assert_eq!(change_target(&vacio, None, false), None);
        assert_eq!(change_target(&vacio, Some((0, 0)), true), None);
        assert_eq!(change_target(&vacio, Some((0, 0)), false), None);
    }

    #[test]
    fn move_change_dentro_del_archivo_y_entre_archivos() {
        let diff_a = "@@ -1,5 +1,5 @@\n ctx\n-a1\n+a2\n ctx\n+a3\n";
        let diff_b = "@@ -1,5 +1,5 @@\n ctx\n+b1\n ctx\n-b2\n+b3\n";
        let mut state = load_single_diff(&["a.rs", "b.rs"], diff_a);
        assert_eq!(state.cursor(), Some((0, 1)));

        assert_eq!(state.move_change(false), ChangeMove::End);
        assert_eq!(state.cursor(), Some((0, 1)));

        assert_eq!(state.move_change(true), ChangeMove::Moved);
        assert_eq!(state.cursor(), Some((0, 4)));

        let ChangeMove::Load(file_b) = state.move_change(true) else {
            panic!("se esperaba Load");
        };
        assert_eq!(file_b.path, "b.rs");
        assert_eq!(state.selected, 1);

        state.begin(10, ReviewCmd::File(file_b));
        assert_eq!(state.move_change(true), ChangeMove::Loading);
        assert_eq!(state.move_change(false), ChangeMove::Loading);
        assert_eq!(state.selected, 1);

        state.finish(10, ok_result(diff_b), false);
        assert_eq!(state.cursor(), Some((0, 1)));

        assert_eq!(state.move_change(true), ChangeMove::Moved);
        assert_eq!(state.cursor(), Some((0, 3)));

        assert_eq!(state.move_change(true), ChangeMove::End);
        assert_eq!(state.cursor(), Some((0, 3)));

        assert_eq!(state.move_change(false), ChangeMove::Moved);
        assert_eq!(state.cursor(), Some((0, 1)));

        let ChangeMove::Load(file_a) = state.move_change(false) else {
            panic!("se esperaba Load");
        };
        assert_eq!(file_a.path, "a.rs");
        assert_eq!(state.selected, 0);

        state.begin(11, ReviewCmd::File(file_a));
        state.finish(11, ok_result(diff_a), false);
        assert_eq!(state.cursor(), Some((0, 4)));
    }

    #[test]
    fn move_change_entrar_por_el_final_se_descarta_al_elegir_otro_o_actualizar() {
        let diff_a = "@@ -1,5 +1,5 @@\n ctx\n+a1\n ctx\n+a2\n";
        let diff_b = "@@ -1,3 +1,3 @@\n ctx\n+b1\n ctx\n";
        let diff_c = "@@ -1,5 +1,5 @@\n ctx\n+c1\n ctx\n+c2\n";

        let mut state = load_single_diff(&["a.rs", "b.rs", "c.rs"], diff_a);
        let file_b = state.select(1).unwrap();
        state.begin(10, ReviewCmd::File(file_b));
        state.finish(10, ok_result(diff_b), false);

        let ChangeMove::Load(file_a) = state.move_change(false) else {
            panic!("se esperaba Load");
        };
        assert_eq!(file_a.path, "a.rs");
        state.begin(11, ReviewCmd::File(file_a));

        let file_c = state.select(2).unwrap();
        state.begin(12, ReviewCmd::File(file_c.clone()));
        state.finish(12, ok_result(diff_c), false);
        assert_eq!(state.cursor(), Some((0, 1)));

        let file_a_manual = state.select(0).unwrap();
        state.begin(13, ReviewCmd::File(file_a_manual.clone()));
        state.finish(13, ok_result(diff_a), false);
        assert_eq!(state.cursor(), Some((0, 1)));

        state.enter_at_end = Some(file_a_manual.path.clone());
        state.begin(14, ReviewCmd::File(file_a_manual));
        state.finish(14, ok_result(diff_a), false);
        assert_eq!(state.cursor(), Some((0, 1)));
    }

    #[test]
    fn move_change_en_extremos_sin_archivos_con_binario_y_con_error() {
        let mut vacio = make_state(None);
        assert_eq!(vacio.move_change(true), ChangeMove::End);
        assert_eq!(vacio.move_change(false), ChangeMove::End);

        let mut state = load_single_diff(
            &["a.rs", "binario.png", "error.rs", "z.rs"],
            "@@ -1,2 +1,2 @@\n ctx\n+uno\n",
        );

        let ChangeMove::Load(binario) = state.move_change(true) else {
            panic!("se esperaba Load");
        };
        assert_eq!(binario.path, "binario.png");
        state.begin(10, ReviewCmd::File(binario));
        state.finish(
            10,
            ok_result("Binary files a/binario.png and b/binario.png differ\n"),
            false,
        );
        assert!(state.current_diff().unwrap().binary);

        let ChangeMove::Load(con_error) = state.move_change(true) else {
            panic!("se esperaba Load");
        };
        assert_eq!(con_error.path, "error.rs");
        state.begin(11, ReviewCmd::File(con_error));
        state.finish(
            11,
            StepResult {
                code: Some(128),
                stdout: String::new(),
                stderr: "fallo\n".to_string(),
                timed_out: false,
                cancelled: false,
            },
            false,
        );
        assert!(state.current_diff().is_none());

        let ChangeMove::Load(ultimo) = state.move_change(true) else {
            panic!("se esperaba Load");
        };
        assert_eq!(ultimo.path, "z.rs");
        state.begin(12, ReviewCmd::File(ultimo));
        state.finish(12, ok_result("@@ -1,2 +1,2 @@\n ctx\n+fin\n"), false);
        assert_eq!(state.cursor(), Some((0, 1)));
        assert_eq!(state.move_change(true), ChangeMove::End);
    }

    #[test]
    fn diff_window_al_saltar_cambio_visible_abajo_arriba_y_mas_alto() {
        let diff_raw = concat!(
            "@@ -1,26 +1,26 @@\n",
            " c00\n",
            "+cambio1\n",
            " c02\n",
            "+cambio2\n",
            " c04\n",
            " c05\n",
            " c06\n",
            " c07\n",
            " c08\n",
            " c09\n",
            "+cambio3_a\n",
            "+cambio3_b\n",
            " c12\n",
            " c13\n",
            " c14\n",
            " c15\n",
            " c16\n",
            "+alto_1\n",
            "+alto_2\n",
            "+alto_3\n",
            "+alto_4\n",
            "+alto_5\n",
            "+alto_6\n",
            "+alto_7\n",
            " c24\n",
            " c25\n",
        );
        let mut state = load_single_diff(&["a.rs"], diff_raw);
        state.prepare_rows(80);
        assert_eq!(state.cursor(), Some((0, 1)));
        assert_eq!(state.diff_window(6), 0..6);

        assert_eq!(state.move_change(true), ChangeMove::Moved);
        assert_eq!(state.cursor(), Some((0, 3)));
        assert_eq!(state.diff_window(6), 0..6);

        assert_eq!(state.move_change(true), ChangeMove::Moved);
        assert_eq!(state.cursor(), Some((0, 10)));
        assert_eq!(state.diff_window(6), 8..14);

        assert_eq!(state.move_change(true), ChangeMove::Moved);
        assert_eq!(state.cursor(), Some((0, 17)));
        assert_eq!(state.diff_window(6), 15..21);

        assert_eq!(state.move_change(false), ChangeMove::Moved);
        assert_eq!(state.cursor(), Some((0, 10)));
        assert_eq!(state.diff_window(6), 8..14);

        assert_eq!(state.move_change(false), ChangeMove::Moved);
        assert_eq!(state.cursor(), Some((0, 3)));
        assert_eq!(state.diff_window(6), 1..7);

        assert_eq!(state.move_change(false), ChangeMove::Moved);
        assert_eq!(state.cursor(), Some((0, 1)));
        assert_eq!(state.diff_window(6), 1..7);
    }

    #[test]
    fn argumentos_con_y_sin_atributos_y_archivo_sin_seguimiento() {
        let tracked = make_file("src/main.rs", ChangeKind::Modified);
        let untracked = make_file("nuevo.rs", ChangeKind::Untracked);

        let sin_atributos = make_state(Some("origin/main"));
        assert_eq!(sin_atributos.attributes, None);
        assert_eq!(
            sin_atributos.args(&ReviewCmd::File(tracked.clone())),
            file_diff_args(DiffTarget::MergeBase("origin/main"), &tracked)
        );
        assert_eq!(
            sin_atributos.args(&ReviewCmd::File(untracked.clone())),
            file_diff_args(DiffTarget::MergeBase("origin/main"), &untracked)
        );

        let mut con_atributos = make_state(Some("origin/main"));
        con_atributos.attributes = Some("/tmp/diff-attributes".to_string());

        let mut esperado = function_name_args("/tmp/diff-attributes");
        esperado.extend(file_diff_args(
            DiffTarget::MergeBase("origin/main"),
            &tracked,
        ));
        assert_eq!(con_atributos.args(&ReviewCmd::File(tracked)), esperado);
        assert_eq!(
            con_atributos.args(&ReviewCmd::File(untracked.clone())),
            file_diff_args(DiffTarget::MergeBase("origin/main"), &untracked)
        );
        assert_eq!(
            con_atributos.args(&ReviewCmd::Changed),
            changed_files_args(DiffTarget::MergeBase("origin/main"))
        );
        assert_eq!(
            con_atributos.args(&ReviewCmd::Untracked),
            untracked_files_args()
        );
    }

    #[test]
    fn write_diff_attributes_crea_conserva_y_agrega_reglas_de_la_persona() {
        let dir = std::env::temp_dir().join(format!("hw-review-diff-attrs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let user = dir.join("user-attributes");
        let target = dir.join("diff-attributes");

        let path = write_diff_attributes(&user, &target).unwrap();
        assert_eq!(path, target.to_str().unwrap());
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            diff_attributes("")
        );

        let fecha_inicial = std::fs::metadata(&target).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(write_diff_attributes(&user, &target), Some(path.clone()));
        let fecha_despues = std::fs::metadata(&target).unwrap().modified().unwrap();
        assert_eq!(fecha_inicial, fecha_despues);

        let reglas = "*.custom diff=custom\n";
        std::fs::write(&user, reglas).unwrap();
        assert_eq!(write_diff_attributes(&user, &target), Some(path));
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            diff_attributes(reglas)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_diff_attributes_devuelve_none_si_no_existe_la_carpeta() {
        let dir = std::env::temp_dir().join(format!(
            "hw-review-diff-attrs-inexistente-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let user = dir.join("user-attributes");
        let target = dir.join("no-existe").join("diff-attributes");
        assert_eq!(write_diff_attributes(&user, &target), None);
        assert!(!target.exists());
    }

    #[test]
    fn editor_line_resuelve_agregada_contexto_borrada_archivo_nuevo_y_sin_cursor() {
        let diff = parse_file_diff(
            "@@ -10,6 +10,5 @@\n ctx1\n-borrada1\n-borrada2\n+agregada\n ctx2\n-borrada_fin\n",
            false,
        );
        assert_eq!(editor_line(&diff, Some((0, 0))), Some(10));
        assert_eq!(editor_line(&diff, Some((0, 1))), Some(11));
        assert_eq!(editor_line(&diff, Some((0, 2))), Some(11));
        assert_eq!(editor_line(&diff, Some((0, 3))), Some(11));
        assert_eq!(editor_line(&diff, Some((0, 4))), Some(12));
        assert_eq!(editor_line(&diff, Some((0, 5))), Some(12));
        assert_eq!(editor_line(&diff, None), None);
        assert_eq!(editor_line(&diff, Some((1, 0))), None);
        assert_eq!(editor_line(&diff, Some((0, 99))), None);

        let solo_borradas = parse_file_diff("@@ -5,2 +4,0 @@\n-uno\n-dos\n", false);
        assert_eq!(editor_line(&solo_borradas, Some((0, 0))), Some(4));
        assert_eq!(editor_line(&solo_borradas, Some((0, 1))), Some(4));

        let borradas_inicio = parse_file_diff("@@ -1,2 +0,0 @@\n-uno\n-dos\n", false);
        assert_eq!(editor_line(&borradas_inicio, Some((0, 0))), Some(1));

        let archivo_nuevo = parse_file_diff("@@ -0,0 +1,3 @@\n+uno\n+dos\n+tres\n", false);
        assert_eq!(editor_line(&archivo_nuevo, Some((0, 0))), Some(1));
        assert_eq!(editor_line(&archivo_nuevo, Some((0, 2))), Some(3));
        assert_eq!(editor_line(&archivo_nuevo, None), None);
    }

    #[test]
    fn tecla_e_abre_en_el_editor_solo_sin_modificadores() {
        assert_eq!(
            review_key(0, Some("e"), Some("e")),
            Some(ReviewKey::OpenEditor)
        );
        assert_eq!(review_key(keys::MOD_SHIFT, Some("e"), Some("E")), None);
        for mods in [keys::MOD_CMD, keys::MOD_CTRL, keys::MOD_ALT] {
            assert_eq!(review_key(mods, Some("e"), Some("e")), None);
        }
    }
}
