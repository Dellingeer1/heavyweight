use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::git::parse_count;
use hw_core::git_status::{self, GitStatus};
use hw_core::{MainScreen, PaneCtx, PaneId, TabId, Task, TaskId, WorkspaceId, WorkspaceView};
use hw_term::CommandSpec;

use crate::App;
use crate::task_launch::{StepResult, git_env};

const GIT_STATUS_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitTarget {
    pub dir: PathBuf,
    pub base: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GitStep {
    Status,
    Unpushed(GitStatus),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GitDone {
    Ignored,
    Count {
        target: GitTarget,
        status: GitStatus,
    },
    Finished {
        changed: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GitView {
    pub dashboard: bool,
    pub screen: Option<MainScreen>,
    pub workspace: Option<WorkspaceId>,
    pub view: Option<WorkspaceView>,
    pub tab: Option<TabId>,
}

#[derive(Default)]
pub(crate) struct GitStates {
    known: HashMap<PathBuf, GitStatus>,
    queue: VecDeque<GitTarget>,
    in_flight: Option<(u64, GitTarget, GitStep)>,
    view: Option<GitView>,
}

impl GitStates {
    pub(crate) fn get(&self, dir: &Path) -> Option<&GitStatus> {
        self.known.get(dir)
    }

    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.in_flight
            .as_ref()
            .is_some_and(|(cmd_id, _, _)| *cmd_id == id)
    }

    pub(crate) fn enqueue(&mut self, target: GitTarget) -> bool {
        if self.queue.iter().any(|queued| queued.dir == target.dir) {
            return false;
        }
        self.queue.push_back(target);
        true
    }

    pub(crate) fn next(&mut self) -> Option<GitTarget> {
        if self.in_flight.is_some() {
            return None;
        }
        self.queue.pop_front()
    }

    fn begin(&mut self, id: u64, target: GitTarget, step: GitStep) {
        self.in_flight = Some((id, target, step));
    }

    pub(crate) fn retain(&mut self, dirs: &HashSet<PathBuf>) {
        self.known.retain(|dir, _| dirs.contains(dir));
        self.queue.retain(|target| dirs.contains(&target.dir));
    }

    pub(crate) fn enter_view(&mut self, view: GitView) -> bool {
        if self.view == Some(view) {
            return false;
        }
        self.view = Some(view);
        true
    }

    pub(crate) fn finish(&mut self, id: u64, result: &StepResult) -> GitDone {
        if !self.has_command(id) {
            return GitDone::Ignored;
        }
        let Some((_, target, step)) = self.in_flight.take() else {
            return GitDone::Ignored;
        };
        match step {
            GitStep::Status => {
                if result.timed_out || result.cancelled {
                    return GitDone::Finished { changed: false };
                }
                if !result.ok() {
                    let changed = self.known.remove(&target.dir).is_some();
                    return GitDone::Finished { changed };
                }
                let Some(status) = git_status::parse_status(&result.stdout) else {
                    return GitDone::Finished { changed: false };
                };
                if status.needs_unpushed_count() && !target.base.trim().is_empty() {
                    return GitDone::Count { target, status };
                }
                let changed = self.store(target.dir, status);
                GitDone::Finished { changed }
            }
            GitStep::Unpushed(mut status) => {
                status.ahead = if result.ok() {
                    parse_count(&result.stdout)
                } else {
                    None
                };
                let changed = self.store(target.dir, status);
                GitDone::Finished { changed }
            }
        }
    }

    fn store(&mut self, dir: PathBuf, status: GitStatus) -> bool {
        if self.known.get(&dir) == Some(&status) {
            return false;
        }
        self.known.insert(dir, status);
        true
    }
}

fn task_base(task: &Task, default_base: &str) -> String {
    let base = task.base.trim();
    if base.is_empty() {
        default_base.trim().to_string()
    } else {
        base.to_string()
    }
}

impl App {
    pub(crate) fn git_status(&self, dir: &Path) -> Option<&GitStatus> {
        self.git_states.get(dir)
    }

    pub(crate) fn task_git(&self, task: &Task, root: &Path) -> Option<&GitStatus> {
        if task.is_closed() || self.task_list.is_missing(task.id) {
            return None;
        }
        self.git_status(task.workdir(root)?)
    }

    fn task_git_target(&self, id: TaskId, default_base: &str) -> Option<GitTarget> {
        for ws in &self.session.workspaces {
            if let Some(task) = ws.tasks.iter().find(|task| task.id == id) {
                if task.is_closed() {
                    return None;
                }
                let dir = task.workdir(&ws.root)?.to_path_buf();
                return Some(GitTarget {
                    dir,
                    base: task_base(task, default_base),
                });
            }
        }
        None
    }

    pub(crate) fn refresh_git(&mut self) {
        let default_base = self.config.tasks.base.trim().to_string();
        let mut live_dirs = HashSet::new();
        for ws in &self.session.workspaces {
            live_dirs.insert(ws.root.clone());
            for task in &ws.tasks {
                if !task.is_closed()
                    && let Some(dir) = task.workdir(&ws.root)
                {
                    live_dirs.insert(dir.to_path_buf());
                }
            }
        }
        self.git_states.retain(&live_dirs);

        let mut seen = HashSet::new();
        let mut targets = Vec::new();
        if let Some(ws) = self.session.active_workspace()
            && seen.insert(ws.root.clone())
        {
            targets.push(GitTarget {
                dir: ws.root.clone(),
                base: default_base.clone(),
            });
        }
        for ws in &self.session.workspaces {
            if seen.insert(ws.root.clone()) {
                targets.push(GitTarget {
                    dir: ws.root.clone(),
                    base: default_base.clone(),
                });
            }
        }

        let mut task_ids = Vec::new();
        if self.in_task_list() {
            for (task, _) in self.visible_tasks() {
                task_ids.push(task.id);
            }
        }
        if let Some(id) = self.viewed_task() {
            task_ids.push(id);
        }
        if let Some(id) = self
            .session
            .screen
            .and_then(|screen| screen.target().task())
        {
            task_ids.push(id);
        }
        for id in task_ids {
            if let Some(target) = self.task_git_target(id, &default_base)
                && seen.insert(target.dir.clone())
            {
                targets.push(target);
            }
        }

        for target in targets {
            self.git_states.enqueue(target);
        }
        self.run_next_git();
    }

    pub(crate) fn refresh_git_on_view_change(&mut self) {
        let active = self.session.active_workspace();
        let view = GitView {
            dashboard: self.session.dashboard,
            screen: self.session.screen,
            workspace: active.map(|ws| ws.id),
            view: active.map(|ws| ws.view),
            tab: active.and_then(|ws| ws.active_tab()).map(|tab| tab.id),
        };
        if self.git_states.enter_view(view) {
            self.refresh_git();
        }
    }

    pub(crate) fn refresh_task_git(&mut self, id: TaskId) {
        let default_base = self.config.tasks.base.trim().to_string();
        if let Some(target) = self.task_git_target(id, &default_base) {
            self.git_states.enqueue(target);
        }
        if let Some(root) = self.task_project_root(id) {
            self.git_states.enqueue(GitTarget {
                dir: root,
                base: default_base,
            });
        }
        self.run_next_git();
    }

    pub(crate) fn refresh_pane_git(&mut self, pane: PaneId) {
        if let Some(task_id) = self.task_of_pane(pane) {
            self.refresh_task_git(task_id);
            return;
        }
        if let Some(loc) = self.session.locate(pane)
            && loc.ctx == PaneCtx::Principal
            && let Some(ws) = self.session.workspaces.get(loc.workspace)
        {
            self.git_states.enqueue(GitTarget {
                dir: ws.root.clone(),
                base: self.config.tasks.base.trim().to_string(),
            });
            self.run_next_git();
        }
    }

    pub(crate) fn run_next_git(&mut self) {
        let Some(target) = self.git_states.next() else {
            return;
        };
        self.run_git_step(target, GitStep::Status);
    }

    fn run_git_step(&mut self, target: GitTarget, step: GitStep) {
        let args = match &step {
            GitStep::Status => git_status::status_args(),
            GitStep::Unpushed(_) => git_status::unpushed_args(target.base.trim()),
        };
        let cmd_id = self.next_command_id();
        let cwd = target.dir.clone();
        self.git_states.begin(cmd_id, target, step);
        let mut env = git_env(&self.launches.effective_path());
        env.push(("GIT_OPTIONAL_LOCKS".to_string(), "0".to_string()));
        self.reactor.run_command(
            cmd_id,
            CommandSpec {
                program: "git".to_string(),
                args,
                cwd: Some(cwd),
                env,
                timeout: Some(GIT_STATUS_TIMEOUT),
            },
        );
    }

    pub(crate) fn git_command_done(&mut self, id: u64, result: StepResult) {
        match self.git_states.finish(id, &result) {
            GitDone::Ignored => {}
            GitDone::Count { target, status } => {
                self.run_git_step(target, GitStep::Unpushed(status));
            }
            GitDone::Finished { changed } => {
                if changed {
                    self.needs_redraw = true;
                }
                self.run_next_git();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use hw_core::ReviewTarget;

    use super::*;

    fn target(dir: &str, base: &str) -> GitTarget {
        GitTarget {
            dir: PathBuf::from(dir),
            base: base.to_string(),
        }
    }

    fn ok_result(stdout: &str) -> StepResult {
        StepResult {
            code: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
            timed_out: false,
            cancelled: false,
        }
    }

    fn err_result(code: i32, stderr: &str) -> StepResult {
        StepResult {
            code: Some(code),
            stdout: String::new(),
            stderr: stderr.to_string(),
            timed_out: false,
            cancelled: false,
        }
    }

    fn status_con_upstream(changed: bool) -> String {
        let mut out = concat!(
            "# branch.oid 8bd2ae3b21859009cc72088d7e4ed917ba127269\n",
            "# branch.head main\n",
            "# branch.upstream origin/main\n",
            "# branch.ab +1 -0\n",
        )
        .to_string();
        if changed {
            out.push_str("? nuevo.txt\n");
        }
        out
    }

    fn status_sin_upstream() -> &'static str {
        concat!(
            "# branch.oid abcdef1234567890abcdef1234567890abcdef12\n",
            "# branch.head feat/nueva\n",
            "? cambio.rs\n",
        )
    }

    #[test]
    fn enqueue_no_duplica_en_cola() {
        let mut st = GitStates::default();
        assert!(st.enqueue(target("/tmp/repo", "origin/main")));
        assert!(!st.enqueue(target("/tmp/repo", "origin/main")));
        assert!(!st.enqueue(target("/tmp/repo", "origin/dev")));
        assert!(st.enqueue(target("/tmp/otro", "origin/main")));
        assert_eq!(st.queue.len(), 2);
    }

    #[test]
    fn enqueue_permite_reencolar_carpeta_en_curso() {
        let mut st = GitStates::default();
        let t = target("/tmp/repo", "origin/main");
        st.begin(1, t.clone(), GitStep::Status);
        assert!(st.has_command(1));
        assert!(st.enqueue(t.clone()));
        assert!(!st.enqueue(t));
        assert_eq!(st.queue.len(), 1);
    }

    #[test]
    fn next_no_entrega_nada_con_comando_en_curso() {
        let mut st = GitStates::default();
        let t1 = target("/tmp/uno", "origin/main");
        let t2 = target("/tmp/dos", "origin/main");
        st.enqueue(t1.clone());
        st.enqueue(t2.clone());

        let primero = st.next().unwrap();
        assert_eq!(primero, t1);
        st.begin(10, primero, GitStep::Status);

        assert_eq!(st.next(), None);
        assert_eq!(st.queue.len(), 1);
    }

    #[test]
    fn finish_guarda_estado_y_reporta_si_cambio() {
        let mut st = GitStates::default();
        let dir = PathBuf::from("/tmp/repo");
        let t = target("/tmp/repo", "origin/main");

        st.begin(1, t.clone(), GitStep::Status);
        assert_eq!(
            st.finish(1, &ok_result(&status_con_upstream(false))),
            GitDone::Finished { changed: true }
        );
        let guardado = st.get(&dir).unwrap();
        assert_eq!(guardado.branch.as_deref(), Some("main"));
        assert_eq!(guardado.ahead, Some(1));
        assert_eq!(guardado.changed, 0);

        st.begin(2, t.clone(), GitStep::Status);
        assert_eq!(
            st.finish(2, &ok_result(&status_con_upstream(false))),
            GitDone::Finished { changed: false }
        );

        st.begin(3, t, GitStep::Status);
        assert_eq!(
            st.finish(3, &ok_result(&status_con_upstream(true))),
            GitDone::Finished { changed: true }
        );
        assert_eq!(st.get(&dir).unwrap().changed, 1);
    }

    #[test]
    fn finish_quita_carpeta_que_deja_de_ser_repo() {
        let mut st = GitStates::default();
        let dir = PathBuf::from("/tmp/repo");
        let t = target("/tmp/repo", "origin/main");

        st.begin(1, t.clone(), GitStep::Status);
        assert_eq!(
            st.finish(1, &err_result(128, "fatal: not a git repository")),
            GitDone::Finished { changed: false }
        );
        assert_eq!(st.get(&dir), None);

        st.begin(2, t.clone(), GitStep::Status);
        st.finish(2, &ok_result(&status_con_upstream(false)));
        assert!(st.get(&dir).is_some());

        st.begin(3, t, GitStep::Status);
        assert_eq!(
            st.finish(3, &err_result(128, "fatal: not a git repository")),
            GitDone::Finished { changed: true }
        );
        assert_eq!(st.get(&dir), None);
    }

    #[test]
    fn finish_conserva_estado_anterior_con_tiempo_agotado_o_cancelado() {
        let mut st = GitStates::default();
        let dir = PathBuf::from("/tmp/repo");
        let t = target("/tmp/repo", "origin/main");

        st.begin(1, t.clone(), GitStep::Status);
        st.finish(1, &ok_result(&status_con_upstream(false)));
        let previo = st.get(&dir).cloned().unwrap();

        let timed_out = StepResult {
            code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: true,
            cancelled: false,
        };
        st.begin(2, t.clone(), GitStep::Status);
        assert_eq!(
            st.finish(2, &timed_out),
            GitDone::Finished { changed: false }
        );
        assert_eq!(st.get(&dir), Some(&previo));

        let cancelled = StepResult {
            code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: false,
            cancelled: true,
        };
        st.begin(3, t, GitStep::Status);
        assert_eq!(
            st.finish(3, &cancelled),
            GitDone::Finished { changed: false }
        );
        assert_eq!(st.get(&dir), Some(&previo));
    }

    #[test]
    fn finish_rama_sin_upstream_pide_contar_y_guarda_resultado() {
        let mut st = GitStates::default();
        let dir = PathBuf::from("/tmp/repo");
        let t = target("/tmp/repo", "origin/main");

        st.begin(1, t.clone(), GitStep::Status);
        let done = st.finish(1, &ok_result(status_sin_upstream()));
        let GitDone::Count {
            target: count_target,
            status,
        } = done
        else {
            panic!("se esperaba GitDone::Count");
        };
        assert_eq!(count_target, t);
        assert_eq!(st.get(&dir), None);

        st.begin(2, count_target, GitStep::Unpushed(status));
        assert_eq!(
            st.finish(2, &ok_result("4\n")),
            GitDone::Finished { changed: true }
        );
        let guardado = st.get(&dir).unwrap();
        assert_eq!(guardado.branch.as_deref(), Some("feat/nueva"));
        assert_eq!(guardado.ahead, Some(4));
        assert_eq!(guardado.changed, 1);
    }

    #[test]
    fn finish_conteo_fallido_deja_ahead_en_none() {
        let mut st = GitStates::default();
        let dir = PathBuf::from("/tmp/repo");
        let t = target("/tmp/repo", "origin/main");

        st.begin(1, t, GitStep::Status);
        let GitDone::Count { target, status } = st.finish(1, &ok_result(status_sin_upstream()))
        else {
            panic!("se esperaba GitDone::Count");
        };

        st.begin(2, target, GitStep::Unpushed(status));
        assert_eq!(
            st.finish(2, &err_result(128, "unknown revision")),
            GitDone::Finished { changed: true }
        );
        let guardado = st.get(&dir).unwrap();
        assert_eq!(guardado.branch.as_deref(), Some("feat/nueva"));
        assert_eq!(guardado.ahead, None);
        assert_eq!(guardado.changed, 1);
    }

    #[test]
    fn finish_base_vacia_no_pide_contar() {
        let mut st = GitStates::default();
        let dir = PathBuf::from("/tmp/repo");
        let t = target("/tmp/repo", "");

        st.begin(1, t, GitStep::Status);
        assert_eq!(
            st.finish(1, &ok_result(status_sin_upstream())),
            GitDone::Finished { changed: true }
        );
        let guardado = st.get(&dir).unwrap();
        assert_eq!(guardado.branch.as_deref(), Some("feat/nueva"));
        assert_eq!(guardado.ahead, None);
        assert_eq!(guardado.changed, 1);
    }

    #[test]
    fn finish_ignora_id_desconocido() {
        let mut st = GitStates::default();
        let t = target("/tmp/repo", "origin/main");

        assert_eq!(st.finish(99, &ok_result("")), GitDone::Ignored);

        st.begin(1, t, GitStep::Status);
        assert_eq!(st.finish(2, &ok_result("")), GitDone::Ignored);
        assert!(st.has_command(1));
    }

    #[test]
    fn retain_limpia_conocidos_y_cola() {
        let mut st = GitStates::default();
        let uno = PathBuf::from("/tmp/uno");
        let dos = PathBuf::from("/tmp/dos");
        let tres = PathBuf::from("/tmp/tres");

        for (id, dir) in [(1, &uno), (2, &dos), (3, &tres)] {
            st.begin(
                id,
                GitTarget {
                    dir: dir.clone(),
                    base: "origin/main".into(),
                },
                GitStep::Status,
            );
            st.finish(id, &ok_result(&status_con_upstream(false)));
            st.enqueue(GitTarget {
                dir: dir.clone(),
                base: "origin/main".into(),
            });
        }

        let keep = HashSet::from([uno.clone(), tres.clone()]);
        st.retain(&keep);

        assert!(st.get(&uno).is_some());
        assert!(st.get(&dos).is_none());
        assert!(st.get(&tres).is_some());
        let queued: Vec<PathBuf> = st.queue.iter().map(|t| t.dir.clone()).collect();
        assert_eq!(queued, vec![uno, tres]);
    }

    #[test]
    fn enter_view_detecta_cambio_de_vista() {
        let mut st = GitStates::default();
        let vista_a = GitView {
            dashboard: false,
            screen: None,
            workspace: Some(WorkspaceId(1)),
            view: Some(WorkspaceView::List),
            tab: None,
        };
        let vista_b = GitView {
            tab: Some(TabId(5)),
            ..vista_a
        };

        assert!(st.enter_view(vista_a));
        assert!(!st.enter_view(vista_a));
        assert!(st.enter_view(vista_b));
        assert!(!st.enter_view(vista_b));

        let target = ReviewTarget::Project(WorkspaceId(1));
        let con_visor = GitView {
            screen: Some(MainScreen::Review(target)),
            ..vista_b
        };
        let con_arbol = GitView {
            screen: Some(MainScreen::Files(target)),
            ..vista_b
        };
        assert!(st.enter_view(con_visor));
        assert!(st.enter_view(con_arbol));
        assert!(!st.enter_view(con_arbol));
    }
}
