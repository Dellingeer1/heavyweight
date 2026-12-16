use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use hw_core::diff::{FileDiff, parse_file_diff};
use hw_core::git::{
    ChangeKind, ChangedFile, DiffTarget, changed_files_args, file_diff_args, parse_changed_files,
    parse_untracked_files, untracked_files_args,
};
use hw_core::{PaneId, Task, TaskId};
use hw_term::CommandSpec;

use crate::App;
use crate::task_launch::{StepResult, git_env};

const REVIEW_TIMEOUT: Duration = Duration::from_secs(30);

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

    pub(crate) fn select(&mut self, index: usize) -> Option<ChangedFile> {
        if index >= self.files.len() || index == self.selected {
            return None;
        }
        self.selected = index;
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
            return ReviewStep::Updated;
        }
        if let Some(path) = prev_path
            && let Some(idx) = self.files.iter().position(|f| f.path == path)
        {
            self.selected = idx;
        } else {
            self.selected = self.selected.min(self.files.len() - 1);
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
}
