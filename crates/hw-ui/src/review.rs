use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use hw_core::diff::{FileDiff, parse_file_diff};
use hw_core::git::{
    ChangeKind, ChangedFile, DiffTarget, changed_files_args, file_diff_args, parse_changed_files,
    parse_untracked_files, untracked_files_args,
};
use hw_core::{PaneId, Task, TaskId};
use hw_term::CommandSpec;

use crate::review_rows::{RowScroll, VisualRow, number_digits, visual_rows};
use crate::task_launch::{StepResult, git_env};
use crate::{App, keys};

const REVIEW_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) const REVIEW_KEYS: &[(&str, &str)] = &[
    ("↑↓  jk", "Desplazar el diff"),
    ("←→  pn", "Archivo anterior o siguiente"),
    ("Espacio  ⇧Espacio", "Página siguiente o anterior"),
    ("g  G", "Ir al inicio o al final"),
    ("r", "Actualizar los cambios"),
    ("Esc  q", "Cerrar el visor"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReviewKey {
    Close,
    File(isize),
    Rows(isize),
    Page(isize),
    Top,
    Bottom,
    Refresh,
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
        Some("p") => Some(ReviewKey::File(-1)),
        Some("n") => Some(ReviewKey::File(1)),
        Some("g") => Some(ReviewKey::Top),
        Some("G") => Some(ReviewKey::Bottom),
        Some("r") => Some(ReviewKey::Refresh),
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

pub(crate) struct ReviewState {
    pub task: TaskId,
    pub workdir: PathBuf,
    pub base: Option<String>,
    pub files: Vec<ChangedFile>,
    pub selected: usize,
    pub diff: Option<(String, FileDiff)>,
    pub loaded: bool,
    pub error: Option<String>,
    pub scroll: RowScroll,
    pub list_scroll: RowScroll,
    reveal: bool,
    rows: Vec<VisualRow>,
    rows_cols: Option<usize>,
    digits: usize,
    in_flight: HashMap<u64, ReviewCmd>,
    changed: Option<Vec<ChangedFile>>,
    untracked: Option<Vec<ChangedFile>>,
}

impl ReviewState {
    pub(crate) fn new(task: TaskId, workdir: PathBuf, base: Option<String>) -> Self {
        Self {
            task,
            workdir,
            base,
            files: Vec::new(),
            selected: 0,
            diff: None,
            loaded: false,
            error: None,
            scroll: RowScroll::default(),
            list_scroll: RowScroll::default(),
            reveal: true,
            rows: Vec::new(),
            rows_cols: None,
            digits: 3,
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
            ReviewCmd::File(file) => file_diff_args(target, file),
        }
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

    pub(crate) fn current_diff(&self) -> Option<&FileDiff> {
        let selected = self.current()?;
        let (path, diff) = self.diff.as_ref()?;
        (path == &selected.path).then_some(diff)
    }

    pub(crate) fn prepare_rows(&mut self, cols: usize) {
        let Some(diff) = self.current_diff() else {
            self.rows.clear();
            self.rows_cols = None;
            return;
        };
        if self.rows_cols == Some(cols) {
            return;
        }
        let rows = visual_rows(diff, cols);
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
                let accepted = r.ok()
                    || (file.kind == ChangeKind::Untracked
                        && r.code == Some(1)
                        && !r.timed_out
                        && !r.cancelled);
                if accepted {
                    self.diff = Some((file.path, parse_file_diff(&r.stdout, truncated)));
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
        }
        ReviewStep::Load(self.files[self.selected].clone())
    }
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

impl App {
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
        if let Some(prev) = self.review.as_mut() {
            for cmd_id in prev.cancel_all() {
                self.reactor.cancel_command(cmd_id);
            }
        }
        self.session.open_review(id);
        self.review = Some(ReviewState::new(id, workdir, base));
        self.refresh_review();
        self.after_layout_change();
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
        let Some(step) = self
            .review
            .as_mut()
            .map(|review| review.finish(id, result, truncated))
        else {
            return;
        };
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

    pub(crate) fn close_review(&mut self) {
        if self.session.close_review() {
            self.after_layout_change();
        }
    }

    pub(crate) fn prune_review(&mut self) {
        if let Some(id) = self.session.review
            && self.session.task(id).is_none_or(Task::is_closed)
        {
            self.session.close_review();
        }
        if self.review.as_ref().map(|r| r.task) != self.session.review {
            if let Some(review) = self.review.as_mut() {
                for cmd_id in review.cancel_all() {
                    self.reactor.cancel_command(cmd_id);
                }
            }
            self.review = None;
        }
    }

    pub(crate) fn review_pane_settled(&mut self, pane: PaneId) {
        let Some(task_id) = self.review.as_ref().map(|r| r.task) else {
            return;
        };
        let in_task = self
            .session
            .task(task_id)
            .is_some_and(|task| task.tabs.iter().any(|tab| tab.tree.contains(pane)));
        if in_task {
            self.refresh_review();
        }
    }

    pub(crate) fn review_input(&mut self, mods: u8, key: Option<&str>, text: Option<&str>) {
        let Some(action) = review_key(mods, key, text) else {
            return;
        };
        match action {
            ReviewKey::Close => self.close_review(),
            ReviewKey::File(delta) => self.review_move(delta),
            ReviewKey::Rows(delta) => {
                if self
                    .review
                    .as_mut()
                    .is_some_and(|review| review.scroll.by(delta as f32))
                {
                    self.needs_redraw = true;
                }
            }
            ReviewKey::Page(delta) => {
                if self.review.as_mut().is_some_and(|review| {
                    let step = review.scroll.page() as f32;
                    review.scroll.by(delta as f32 * step)
                }) {
                    self.needs_redraw = true;
                }
            }
            ReviewKey::Top => {
                if self
                    .review
                    .as_mut()
                    .is_some_and(|review| review.scroll.to(0))
                {
                    self.needs_redraw = true;
                }
            }
            ReviewKey::Bottom => {
                if self
                    .review
                    .as_mut()
                    .is_some_and(|review| review.scroll.to(usize::MAX))
                {
                    self.needs_redraw = true;
                }
            }
            ReviewKey::Refresh => self.refresh_review(),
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
            TaskId(1),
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
        assert_eq!(state.rows().len(), 3);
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
            Some(ReviewKey::File(-1))
        );
        assert_eq!(
            review_key(0, Some("n"), Some("n")),
            Some(ReviewKey::File(1))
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
}
