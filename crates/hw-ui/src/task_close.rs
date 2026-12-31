use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hw_core::ipc::Response;
use hw_core::{
    AgentStatus, PaneId, PrInfo, PrPhase, Task, TaskId, TaskOutcome, TaskStatus, WorkspaceView, git,
};
use hw_term::CommandSpec;

use crate::App;
use crate::close_guard::PendingClose;
use crate::task_launch::{StepResult, git_env};
use crate::task_list::{main_tab_agent_status, neighbor_after_removal, worktree_to_check};
use crate::task_modal::unix_now;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrStep {
    Status,
    Ahead,
    Push,
    RemoteUrl,
    GhCreate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PrDone {
    Created { number: u64, url: String },
    Updated { number: u64, url: String },
    OpenCompare(String),
    PushedOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PrNext {
    Run(PrStep),
    Done(PrDone),
    Fail(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrContext {
    pub base: String,
    pub branch: String,
    pub remote_url: Option<String>,
    pub by_agent: bool,
    pub existing: Option<(u64, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseKind {
    Close,
    Discard,
}

impl CloseKind {
    pub(crate) fn repeat_key(self) -> &'static str {
        match self {
            Self::Close => "c otra vez",
            Self::Discard => "x otra vez",
        }
    }

    fn outcome(self) -> TaskOutcome {
        match self {
            Self::Close => TaskOutcome::Done,
            Self::Discard => TaskOutcome::Discarded,
        }
    }
}

pub(crate) const REPEAT_CLICK: &str = "Pulsa otra vez";
pub(crate) const ALREADY_FINISHED: &str = "La tarea ya está terminada";

pub(crate) fn error_detail(r: &StepResult) -> &str {
    if r.timed_out {
        return "tiempo agotado";
    }
    r.stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("error desconocido")
}

pub(crate) fn pr_next(step: PrStep, r: &StepResult, ctx: &PrContext) -> PrNext {
    match step {
        PrStep::Status => {
            if !r.ok() {
                PrNext::Fail("No se pudo leer el estado del worktree".to_string())
            } else if git::has_changes(&r.stdout) {
                let msg = if ctx.by_agent {
                    "Hay cambios sin commitear: haz commit antes de abrir el PR"
                } else {
                    "Hay cambios sin commitear: pide al agente que los commitee"
                };
                PrNext::Fail(msg.to_string())
            } else {
                PrNext::Run(PrStep::Ahead)
            }
        }
        PrStep::Ahead => {
            if r.ok() && git::parse_count(&r.stdout).is_some_and(|n| n > 0) {
                PrNext::Run(PrStep::Push)
            } else {
                PrNext::Fail(format!(
                    "La rama no tiene commits nuevos respecto de {}",
                    ctx.base
                ))
            }
        }
        PrStep::Push => {
            if r.ok() {
                if let Some((number, url)) = &ctx.existing {
                    PrNext::Done(PrDone::Updated {
                        number: *number,
                        url: url.clone(),
                    })
                } else {
                    PrNext::Run(PrStep::RemoteUrl)
                }
            } else {
                PrNext::Fail(format!("No se pudo hacer push: {}", error_detail(r)))
            }
        }
        PrStep::RemoteUrl => {
            if r.ok() && git::github_repo(&r.stdout).is_some() {
                PrNext::Run(PrStep::GhCreate)
            } else {
                PrNext::Done(PrDone::PushedOnly)
            }
        }
        PrStep::GhCreate => {
            if r.ok()
                && let Some((number, url)) = git::parse_pr_url(&r.stdout)
            {
                return PrNext::Done(PrDone::Created { number, url });
            }
            if let Some((number, url)) = git::parse_existing_pr_url(&r.stderr) {
                return PrNext::Done(PrDone::Created { number, url });
            }
            match ctx.remote_url.as_deref().and_then(git::github_repo) {
                Some((owner, repo)) => PrNext::Done(PrDone::OpenCompare(git::compare_url(
                    &owner,
                    &repo,
                    base_branch(&ctx.base),
                    &ctx.branch,
                ))),
                None => PrNext::Done(PrDone::PushedOnly),
            }
        }
    }
}

pub(crate) fn pr_body(description: &str) -> String {
    let trimmed = description.trim();
    if trimmed.is_empty() {
        "Tarea creada con Heavyweight.".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn base_branch(base: &str) -> &str {
    let trimmed = base.trim();
    match trimmed.split_once('/') {
        Some((remote, branch)) if !remote.is_empty() && !branch.is_empty() => branch,
        _ => trimmed,
    }
}

pub(crate) fn close_args(kind: CloseKind, worktree: &Path) -> Vec<String> {
    let force = matches!(kind, CloseKind::Discard);
    git::worktree_remove_args(worktree, force)
}

fn close_env(path: &str) -> Vec<(String, String)> {
    let mut env = git_env(path);
    env.push(("LANGUAGE".to_string(), "en".to_string()));
    env
}

const DIRTY_WORKTREE: &str = "El worktree tiene cambios sin commitear: haz commit antes de terminar, o descarta la tarea con x";

pub(crate) fn close_outcome(kind: CloseKind, r: &StepResult) -> Result<(), String> {
    if r.ok() || git::worktree_missing_error(&r.stderr) {
        return Ok(());
    }
    if kind == CloseKind::Close && git::worktree_dirty_error(&r.stderr) {
        return Err(DIRTY_WORKTREE.to_string());
    }
    Err(format!(
        "No se pudo quitar el worktree: {}",
        error_detail(r)
    ))
}

pub(crate) const CLOSE_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) fn close_block_reason(task: &Task, kind: CloseKind, busy: bool) -> Option<&'static str> {
    if task.is_closed() {
        return Some(ALREADY_FINISHED);
    }
    if kind == CloseKind::Discard && !task.has_workdir() {
        return Some(if task.status == TaskStatus::Pending {
            "Usa ⌫ para borrar una tarea pendiente"
        } else {
            "Solo se pueden descartar tareas lanzadas"
        });
    }
    if busy {
        return Some("La tarea tiene una operación en curso");
    }
    None
}

pub(crate) fn close_done_message(kind: CloseKind, title: &str) -> String {
    match kind {
        CloseKind::Close => format!("Tarea terminada: {title}"),
        CloseKind::Discard => format!("Tarea descartada: {title}"),
    }
}

pub(crate) const NO_ACTIVE_WORKTREE: &str = "La tarea no tiene un worktree activo";
pub(crate) const NO_PROJECT_DIR: &str = "No existe la carpeta del proyecto";
const PR_NEEDS_WORKTREE: &str =
    "Sin worktree no hay rama propia: haz el push y el PR desde su terminal";

pub(crate) fn no_workdir_message(task: &Task) -> &'static str {
    if task.use_worktree {
        NO_ACTIVE_WORKTREE
    } else {
        NO_PROJECT_DIR
    }
}

pub(crate) fn active_workdir(
    task: &Task,
    project_root: &Path,
    closing: bool,
    is_dir: impl FnOnce(&Path) -> bool,
) -> Option<PathBuf> {
    if task.status == TaskStatus::Closed || closing {
        return None;
    }
    let dir = task.workdir(project_root)?;
    is_dir(dir).then(|| dir.to_path_buf())
}

pub(crate) fn confirm_message(
    kind: CloseKind,
    task: &Task,
    main_agent: Option<AgentStatus>,
    merged: bool,
    repeat: &str,
) -> String {
    let title = &task.title;
    let removes_worktree = task.use_worktree && task.worktree.is_some();
    let base = match (kind, removes_worktree, merged) {
        (CloseKind::Close, true, true) => {
            format!(
                "{repeat} para terminar «{title}» (quita el worktree y la rama local, ya mergeada)"
            )
        }
        (CloseKind::Close, true, false) => {
            format!("{repeat} para terminar «{title}» (quita el worktree y conserva la rama)")
        }
        (CloseKind::Close, false, _) => format!("{repeat} para terminar «{title}»"),
        (CloseKind::Discard, true, _) => {
            format!("{repeat} para descartar «{title}» (quita el worktree y sus cambios)")
        }
        (CloseKind::Discard, false, _) => {
            format!("{repeat} para descartar «{title}» (no toca los archivos del proyecto)")
        }
    };
    match main_agent {
        Some(AgentStatus::Working) => format!("El agente está trabajando: {base}"),
        Some(AgentStatus::Blocked) => format!("El agente necesita input: {base}"),
        Some(AgentStatus::Idle | AgentStatus::DoneUnseen) | None => base,
    }
}

pub(crate) fn pr_step_timeout(step: PrStep) -> Duration {
    match step {
        PrStep::Status => Duration::from_secs(15),
        PrStep::Ahead => Duration::from_secs(15),
        PrStep::Push => Duration::from_secs(120),
        PrStep::RemoteUrl => Duration::from_secs(10),
        PrStep::GhCreate => Duration::from_secs(60),
    }
}

pub(crate) fn pr_step_command(
    step: PrStep,
    base: &str,
    remote: &str,
    branch: &str,
    title: &str,
    description: &str,
    draft: bool,
) -> (&'static str, Vec<String>) {
    match step {
        PrStep::Status => ("git", git::status_porcelain_args()),
        PrStep::Ahead => ("git", git::ahead_count_args(base)),
        PrStep::Push => ("git", git::push_args(remote, branch)),
        PrStep::RemoteUrl => ("git", git::remote_url_args(remote)),
        PrStep::GhCreate => (
            "gh",
            git::gh_pr_create_args(
                base_branch(base),
                branch,
                title,
                &pr_body(description),
                draft,
            ),
        ),
    }
}

pub(crate) fn can_start_pr(task: &Task, in_progress: bool) -> bool {
    task.status == TaskStatus::Active
        && task.worktree.is_some()
        && task.branch.as_deref().is_some_and(|b| !b.is_empty())
        && !in_progress
}

pub(crate) fn can_request_pr(task: &Task, busy: bool) -> Result<(), &'static str> {
    if !task.is_launched() {
        return Err("la tarea no está en curso");
    }
    if !task.use_worktree
        || task.worktree.is_none()
        || task.branch.as_deref().is_none_or(str::is_empty)
    {
        return Err("la tarea no tiene rama propia: haz el push y el PR desde la terminal");
    }
    if busy {
        return Err("la tarea tiene una operación en curso; vuelve a intentarlo");
    }
    Ok(())
}

fn text_or(value: Option<String>, fallback: &str) -> String {
    value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

struct TaskPrState {
    worktree: PathBuf,
    branch: String,
    base: String,
    remote: String,
    title: String,
    description: String,
    remote_url: Option<String>,
    draft: bool,
    existing: Option<PrInfo>,
    client: Option<u64>,
}

#[derive(Default)]
pub(crate) struct PrOps {
    in_flight: HashMap<u64, (TaskId, PrStep)>,
    tasks: HashMap<TaskId, TaskPrState>,
}

impl PrOps {
    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.in_flight.contains_key(&id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseCmd {
    Remove(CloseKind),
    Prune,
    DeleteBranch,
}

#[derive(Default)]
pub(crate) struct CloseOps {
    in_flight: HashMap<u64, (TaskId, CloseCmd)>,
    tasks: HashMap<TaskId, String>,
}

impl CloseOps {
    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.in_flight.contains_key(&id)
    }

    pub(crate) fn is_closing(&self, id: TaskId) -> bool {
        self.tasks.contains_key(&id)
    }
}

impl App {
    pub(crate) fn is_closing(&self, id: TaskId) -> bool {
        self.close_ops.is_closing(id)
    }

    pub(crate) fn task_active_workdir(&mut self, id: TaskId) -> Result<PathBuf, &'static str> {
        let (Some(task), Some(root)) = (self.session.task(id), self.task_project_root(id)) else {
            return Err(NO_ACTIVE_WORKTREE);
        };
        let closing = self.is_closing(id);
        let launching = self.is_launching(id);
        let markable = worktree_to_check(task, launching || closing).is_some();
        let dir =
            active_workdir(task, &root, closing, Path::is_dir).ok_or(no_workdir_message(task));
        if markable {
            if dir.is_err() {
                self.task_list.mark_missing(id);
            } else {
                self.task_list.clear_missing(id);
            }
        }
        dir
    }

    pub(crate) fn viewed_task_workdir_problem(&mut self) -> Option<&'static str> {
        if self.session.dashboard {
            return None;
        }
        let id = self.session.active_workspace().and_then(|ws| {
            let WorkspaceView::Task(id) = ws.view else {
                return None;
            };
            ws.tasks
                .iter()
                .any(|t| t.id == id && t.has_workdir())
                .then_some(id)
        })?;
        self.task_active_workdir(id).err()
    }

    pub(crate) fn task_busy(&self, id: TaskId) -> bool {
        self.is_closing(id)
            || self.is_creating_pr(id)
            || self.is_launching(id)
            || self.merge_ops.is_merging(id)
    }

    pub(crate) fn task_project_root(&self, id: TaskId) -> Option<PathBuf> {
        self.session
            .workspaces
            .iter()
            .find(|w| w.tasks.iter().any(|t| t.id == id))
            .map(|w| w.root.clone())
    }

    fn task_panes(&self, id: TaskId) -> Vec<PaneId> {
        self.session
            .task(id)
            .map(|task| task.tabs.iter().flat_map(|t| t.tree.leaves()).collect())
            .unwrap_or_default()
    }

    pub(crate) fn kill_task_panes(&mut self, id: TaskId) -> bool {
        let panes = self.task_panes(id);
        for &pane in &panes {
            self.kill_pane(pane);
        }
        !panes.is_empty()
    }

    pub(crate) fn main_agent_status(&self, task: &Task) -> Option<AgentStatus> {
        main_tab_agent_status(task, |p| {
            self.panes
                .get(&p)
                .and_then(|pu| pu.agent.as_ref())
                .map(|a| a.status())
        })
    }

    pub(crate) fn viewed_task(&self) -> Option<TaskId> {
        if self.session.dashboard {
            return None;
        }
        match self.session.active_workspace()?.view {
            WorkspaceView::Task(id) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn finish_armed(&self, id: TaskId) -> bool {
        self.close_guard
            .is_armed(PendingClose::Task(id), Instant::now())
    }

    pub(crate) fn request_finish_task(&mut self, id: TaskId, repeat: &str) {
        let busy = self.task_busy(id);
        let Some(task) = self.session.task(id) else {
            return;
        };
        if let Some(reason) = close_block_reason(task, CloseKind::Close, busy) {
            self.toast(reason);
            return;
        }
        let merged = self
            .pr_states
            .get(id)
            .is_some_and(|s| s.phase == PrPhase::Merged);
        let message = confirm_message(
            CloseKind::Close,
            task,
            self.main_agent_status(task),
            merged,
            repeat,
        );
        if self
            .close_guard
            .confirm(PendingClose::Task(id), Instant::now())
        {
            self.toast = None;
            self.close_task(id, CloseKind::Close);
        } else {
            self.toast(message);
        }
    }

    pub(crate) fn close_task(&mut self, id: TaskId, kind: CloseKind) -> bool {
        let busy = self.task_busy(id);
        let Some(task) = self.session.task(id) else {
            return false;
        };
        if close_block_reason(task, kind, busy).is_some() {
            return false;
        }
        let title = task.title.clone();
        let worktree = task.worktree.clone().filter(|_| task.use_worktree);
        let Some(worktree) = worktree else {
            self.finish_close(id, kind);
            self.toast(close_done_message(kind, &title));
            return true;
        };
        let Some(root) = self.task_project_root(id) else {
            return false;
        };
        self.close_ops.tasks.insert(id, title);
        self.cancel_verification(id);
        self.forget_review(id);
        if kind == CloseKind::Discard && self.kill_task_panes(id) {
            self.update_badge();
            self.after_layout_change();
            self.schedule_save();
        }
        self.run_close_command(
            id,
            CloseCmd::Remove(kind),
            close_args(kind, &worktree),
            root,
        );
        self.needs_redraw = true;
        true
    }

    fn run_close_command(
        &mut self,
        task_id: TaskId,
        cmd: CloseCmd,
        args: Vec<String>,
        root: PathBuf,
    ) {
        let cmd_id = self.next_command_id();
        self.close_ops.in_flight.insert(cmd_id, (task_id, cmd));
        self.reactor.run_command(
            cmd_id,
            CommandSpec {
                program: "git".to_string(),
                args,
                cwd: Some(root),
                env: close_env(&self.launches.effective_path()),
                timeout: Some(CLOSE_TIMEOUT),
            },
        );
    }

    pub(crate) fn close_command_done(
        &mut self,
        id: u64,
        code: Option<i32>,
        stdout: String,
        stderr: String,
        timed_out: bool,
        cancelled: bool,
    ) -> bool {
        let Some((task_id, cmd)) = self.close_ops.in_flight.remove(&id) else {
            return false;
        };
        let result = StepResult {
            code,
            stdout,
            stderr,
            timed_out,
            cancelled,
        };
        let kind = match cmd {
            CloseCmd::Remove(kind) => kind,
            CloseCmd::Prune => {
                if result.ok() {
                    log::info!("git worktree prune terminado");
                } else {
                    log::warn!("git worktree prune falló: {}", error_detail(&result));
                }
                return true;
            }
            CloseCmd::DeleteBranch => {
                if result.ok() {
                    log::info!("rama local borrada para tarea {}", task_id.0);
                } else {
                    log::warn!(
                        "no se pudo borrar la rama local de la tarea {}: {}",
                        task_id.0,
                        error_detail(&result)
                    );
                }
                return true;
            }
        };
        let Some(title) = self.close_ops.tasks.remove(&task_id) else {
            return true;
        };
        self.needs_redraw = true;
        let Some(root) = self.task_project_root(task_id) else {
            return true;
        };
        match close_outcome(kind, &result) {
            Ok(()) => {
                if !result.ok() && git::worktree_missing_error(&result.stderr) {
                    self.run_close_command(
                        task_id,
                        CloseCmd::Prune,
                        git::worktree_prune_args(),
                        root.clone(),
                    );
                }
                let delete_branch = if kind == CloseKind::Close {
                    self.pr_states
                        .get(task_id)
                        .filter(|s| s.phase == PrPhase::Merged && !s.head.is_empty())
                        .zip(
                            self.session
                                .task(task_id)
                                .and_then(|t| t.branch.as_deref())
                                .filter(|b| !b.is_empty()),
                        )
                        .map(|(s, b)| git::delete_branch_args(b, &s.head))
                } else {
                    None
                };
                self.finish_close(task_id, kind);
                if let Some(args) = delete_branch {
                    self.run_close_command(task_id, CloseCmd::DeleteBranch, args, root);
                }
                self.toast(close_done_message(kind, &title));
            }
            Err(msg) => self.toast(msg),
        }
        true
    }

    fn finish_close(&mut self, id: TaskId, kind: CloseKind) {
        self.task_list.clear_missing(id);
        if self.task_list.selected == Some(id) {
            let ids: Vec<TaskId> = self
                .visible_tasks()
                .into_iter()
                .map(|(t, _)| t.id)
                .collect();
            self.task_list.select(neighbor_after_removal(&ids, id));
        }
        self.stop_ci(id);
        self.kill_task_panes(id);
        if let Some(ws) = self
            .session
            .workspaces
            .iter_mut()
            .find(|w| w.tasks.iter().any(|t| t.id == id))
        {
            if ws.view == WorkspaceView::Task(id) {
                ws.view = WorkspaceView::List;
            }
            if ws.prev_view == WorkspaceView::Task(id) {
                ws.prev_view = WorkspaceView::Principal;
            }
        }
        if let Some(task) = self.session.task_mut(id) {
            task.status = TaskStatus::Closed;
            task.finished = Some(unix_now());
            task.outcome = Some(kind.outcome());
            task.clear_ready();
            task.tabs.clear();
            task.active_tab = 0;
            task.main_tab = None;
            task.refine_tab = None;
        }
        self.places.forget_task(id);
        self.pr_states.forget(id);
        self.forget_verification(id);
        self.update_badge();
        self.after_layout_change();
        self.schedule_save();
        self.refresh_git();
    }

    pub(crate) fn is_creating_pr(&self, id: TaskId) -> bool {
        self.pr_ops.tasks.contains_key(&id)
    }

    pub(crate) fn create_pr(&mut self, id: TaskId) -> bool {
        let busy = self.task_busy(id);
        let Some(task) = self.session.task(id) else {
            return false;
        };
        if !can_start_pr(task, busy) {
            if !task.use_worktree && task.is_launched() {
                self.toast(PR_NEEDS_WORKTREE);
            }
            return false;
        }
        let (Some(worktree), Some(branch)) = (task.worktree.clone(), task.branch.clone()) else {
            return false;
        };
        let state = TaskPrState {
            worktree,
            branch,
            base: self.config.tasks.base.clone(),
            remote: self.config.tasks.remote.clone(),
            title: task.title.clone(),
            description: task.description.clone(),
            remote_url: None,
            draft: false,
            existing: None,
            client: None,
        };
        self.pr_ops.tasks.insert(id, state);
        self.toast("Creando el PR…");
        self.run_pr_step(id, PrStep::Status);
        true
    }

    pub(crate) fn request_pr(
        &mut self,
        id: TaskId,
        title: Option<String>,
        body: Option<String>,
        client: u64,
    ) -> Result<(), &'static str> {
        let busy = self.task_busy(id);
        let task = self.session.task(id).ok_or("la tarea ya no existe")?;
        can_request_pr(task, busy)?;
        let (Some(worktree), Some(branch)) = (task.worktree.clone(), task.branch.clone()) else {
            return Err("la tarea no tiene rama propia: haz el push y el PR desde la terminal");
        };
        let state = TaskPrState {
            worktree,
            branch,
            base: self.config.tasks.base.clone(),
            remote: self.config.tasks.remote.clone(),
            title: text_or(title, &task.title),
            description: text_or(body, &task.description),
            remote_url: None,
            draft: true,
            existing: task.pr.clone(),
            client: Some(client),
        };
        self.pr_ops.tasks.insert(id, state);
        self.needs_redraw = true;
        self.run_pr_step(id, PrStep::Status);
        Ok(())
    }

    fn pr_result(&mut self, client: Option<u64>, message: String, response: Response) {
        match client {
            Some(client) => self.reactor.ipc_reply(client, response),
            None => self.toast(message),
        }
        self.needs_redraw = true;
    }

    fn drop_pr(&mut self, task_id: TaskId) {
        if let Some(client) = self.pr_ops.tasks.remove(&task_id).and_then(|s| s.client) {
            self.reactor
                .ipc_reply(client, Response::error("la tarea ya no existe"));
        }
        self.needs_redraw = true;
    }

    fn run_pr_step(&mut self, task_id: TaskId, step: PrStep) {
        if self.session.task(task_id).is_none() {
            self.drop_pr(task_id);
            return;
        }
        let Some((program, args, worktree)) = self.pr_ops.tasks.get(&task_id).map(|state| {
            let (program, args) = pr_step_command(
                step,
                &state.base,
                &state.remote,
                &state.branch,
                &state.title,
                &state.description,
                state.draft,
            );
            (program, args, state.worktree.clone())
        }) else {
            return;
        };
        let login_path = self.launches.effective_path();
        let cmd_id = self.next_command_id();
        self.pr_ops.in_flight.insert(cmd_id, (task_id, step));
        self.reactor.run_command(
            cmd_id,
            CommandSpec {
                program: program.to_string(),
                args,
                cwd: Some(worktree),
                env: git_env(&login_path),
                timeout: Some(pr_step_timeout(step)),
            },
        );
    }

    pub(crate) fn pr_command_done(
        &mut self,
        id: u64,
        code: Option<i32>,
        stdout: String,
        stderr: String,
        timed_out: bool,
        cancelled: bool,
    ) -> bool {
        let Some((task_id, step)) = self.pr_ops.in_flight.remove(&id) else {
            return false;
        };
        if self.session.task(task_id).is_none() {
            self.drop_pr(task_id);
            return true;
        }
        let result = StepResult {
            code,
            stdout,
            stderr,
            timed_out,
            cancelled,
        };
        if step == PrStep::RemoteUrl && result.ok() {
            let trimmed = result.stdout.trim();
            if !trimmed.is_empty()
                && let Some(state) = self.pr_ops.tasks.get_mut(&task_id)
            {
                state.remote_url = Some(trimmed.to_string());
            }
        }
        let Some(ctx) = self.pr_ops.tasks.get(&task_id).map(|state| PrContext {
            base: state.base.clone(),
            branch: state.branch.clone(),
            remote_url: state.remote_url.clone(),
            by_agent: state.draft,
            existing: state
                .existing
                .as_ref()
                .map(|pr| (pr.number, pr.url.clone())),
        }) else {
            return true;
        };
        match pr_next(step, &result, &ctx) {
            PrNext::Run(next_step) => self.run_pr_step(task_id, next_step),
            PrNext::Fail(msg) => {
                let client = self.pr_ops.tasks.remove(&task_id).and_then(|s| s.client);
                self.pr_result(client, msg.clone(), Response::error(msg));
            }
            PrNext::Done(done) => {
                let Some(state) = self.pr_ops.tasks.remove(&task_id) else {
                    return true;
                };
                match done {
                    PrDone::Created { number, url } => {
                        let mut task_title = None;
                        if let Some(task) = self.session.task_mut(task_id) {
                            task.status = TaskStatus::WithPr;
                            task.pr = Some(PrInfo {
                                number,
                                url: url.clone(),
                            });
                            task_title = Some(task.title.clone());
                        }
                        self.schedule_save();
                        self.pr_result(
                            state.client,
                            format!("PR #{number} creado"),
                            Response::Pr {
                                ok: true,
                                number,
                                url,
                                updated: false,
                            },
                        );
                        if state.client.is_some()
                            && let Some(title) = task_title
                        {
                            self.toast(format!("PR #{number} en borrador: {title}"));
                        }
                        self.watch_new_ci(task_id);
                        self.recheck_pr(task_id);
                        self.refresh_task_git(task_id);
                    }
                    PrDone::Updated { number, url } => {
                        self.pr_result(
                            state.client,
                            format!("Rama subida al PR #{number}"),
                            Response::Pr {
                                ok: true,
                                number,
                                url,
                                updated: true,
                            },
                        );
                        self.watch_new_ci(task_id);
                        self.recheck_pr(task_id);
                        self.refresh_task_git(task_id);
                    }
                    PrDone::OpenCompare(url) => {
                        if state.client.is_none() {
                            crate::macos::open_url(&url);
                        }
                        self.pr_result(
                            state.client,
                            "Abre la página de GitHub para crear el PR".to_string(),
                            Response::error(format!(
                                "rama {} subida, pero gh no pudo abrir el PR: {}",
                                state.branch,
                                error_detail(&result)
                            )),
                        );
                    }
                    PrDone::PushedOnly => {
                        self.pr_result(
                            state.client,
                            format!("Rama {} subida; crea el PR en tu servidor", state.branch),
                            Response::error(format!(
                                "rama {} subida, pero el remoto no es de GitHub: el PR se crea en tu servidor",
                                state.branch
                            )),
                        );
                    }
                }
            }
        }
        true
    }

    pub(crate) fn open_task_pr(&mut self, id: TaskId) {
        let url = self
            .session
            .task(id)
            .and_then(|task| task.pr.as_ref())
            .map(|pr| pr.url.clone());
        match url {
            Some(url) => crate::macos::open_url(&url),
            None => self.toast("La tarea no tiene PR"),
        }
    }

    pub(crate) fn open_task_link(&mut self, id: TaskId) {
        let url = self
            .session
            .task(id)
            .and_then(|task| task.link.as_deref())
            .and_then(hw_core::task::valid_link);
        match url {
            Some(url) => crate::macos::open_url(&url),
            None => self.toast("La tarea no tiene enlace"),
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

    fn failed_result(code: Option<i32>, stderr: &str) -> StepResult {
        StepResult {
            code,
            stdout: String::new(),
            stderr: stderr.to_string(),
            timed_out: false,
            cancelled: false,
        }
    }

    fn sample_ctx() -> PrContext {
        PrContext {
            base: "origin/main".to_string(),
            branch: "hw/arreglar-bug".to_string(),
            remote_url: Some("git@github.com:acme/heavyweight.git".to_string()),
            by_agent: false,
            existing: None,
        }
    }

    #[test]
    fn pr_next_status_fallo_cambios_y_limpio() {
        let ctx = sample_ctx();

        assert_eq!(
            pr_next(PrStep::Status, &failed_result(Some(128), "fatal"), &ctx),
            PrNext::Fail("No se pudo leer el estado del worktree".to_string())
        );
        assert_eq!(
            pr_next(PrStep::Status, &ok_result(" M src/lib.rs\n"), &ctx),
            PrNext::Fail("Hay cambios sin commitear: pide al agente que los commitee".to_string())
        );
        let ctx_agente = PrContext {
            by_agent: true,
            ..sample_ctx()
        };
        assert_eq!(
            pr_next(PrStep::Status, &ok_result(" M src/lib.rs\n"), &ctx_agente),
            PrNext::Fail("Hay cambios sin commitear: haz commit antes de abrir el PR".to_string())
        );
        assert_eq!(
            pr_next(PrStep::Status, &ok_result(""), &ctx),
            PrNext::Run(PrStep::Ahead)
        );
    }

    #[test]
    fn pr_next_ahead_fallo_cero_invalido_y_positivo() {
        let ctx = sample_ctx();
        let expected_fail =
            PrNext::Fail("La rama no tiene commits nuevos respecto de origin/main".to_string());

        assert_eq!(
            pr_next(PrStep::Ahead, &failed_result(Some(128), "bad rev"), &ctx),
            expected_fail
        );
        assert_eq!(
            pr_next(PrStep::Ahead, &ok_result("0\n"), &ctx),
            expected_fail
        );
        assert_eq!(
            pr_next(PrStep::Ahead, &ok_result("abc\n"), &ctx),
            expected_fail
        );
        assert_eq!(
            pr_next(PrStep::Ahead, &ok_result("3\n"), &ctx),
            PrNext::Run(PrStep::Push)
        );
    }

    #[test]
    fn pr_next_push_fallo_timeout_y_ok() {
        let ctx = sample_ctx();

        assert_eq!(
            pr_next(
                PrStep::Push,
                &failed_result(Some(1), "\n  remote: permission denied  \nlinea 2\n"),
                &ctx,
            ),
            PrNext::Fail("No se pudo hacer push: remote: permission denied".to_string())
        );
        assert_eq!(
            pr_next(PrStep::Push, &failed_result(Some(1), "   \n"), &ctx),
            PrNext::Fail("No se pudo hacer push: error desconocido".to_string())
        );
        assert_eq!(
            pr_next(
                PrStep::Push,
                &StepResult {
                    timed_out: true,
                    ..ok_result("")
                },
                &ctx,
            ),
            PrNext::Fail("No se pudo hacer push: tiempo agotado".to_string())
        );
        assert_eq!(
            pr_next(PrStep::Push, &ok_result(""), &ctx),
            PrNext::Run(PrStep::RemoteUrl)
        );
        let ctx_con_pr = PrContext {
            existing: Some((
                42,
                "https://github.com/acme/heavyweight/pull/42".to_string(),
            )),
            ..sample_ctx()
        };
        assert_eq!(
            pr_next(PrStep::Push, &ok_result(""), &ctx_con_pr),
            PrNext::Done(PrDone::Updated {
                number: 42,
                url: "https://github.com/acme/heavyweight/pull/42".to_string(),
            })
        );
    }

    #[test]
    fn pr_next_remote_url_github_vs_otro_o_fallo() {
        let ctx = sample_ctx();

        assert_eq!(
            pr_next(
                PrStep::RemoteUrl,
                &ok_result("git@github.com:acme/heavyweight.git\n"),
                &ctx,
            ),
            PrNext::Run(PrStep::GhCreate)
        );
        assert_eq!(
            pr_next(
                PrStep::RemoteUrl,
                &ok_result("git@gitlab.com:acme/heavyweight.git\n"),
                &ctx,
            ),
            PrNext::Done(PrDone::PushedOnly)
        );
        assert_eq!(
            pr_next(
                PrStep::RemoteUrl,
                &failed_result(Some(2), "No such remote"),
                &ctx,
            ),
            PrNext::Done(PrDone::PushedOnly)
        );
    }

    #[test]
    fn pr_next_gh_create_creado_existente_y_fallbacks_a_compare() {
        let ctx = sample_ctx();
        let expected_compare = PrNext::Done(PrDone::OpenCompare(
            "https://github.com/acme/heavyweight/compare/main...hw/arreglar-bug?expand=1"
                .to_string(),
        ));

        assert_eq!(
            pr_next(
                PrStep::GhCreate,
                &ok_result("https://github.com/acme/heavyweight/pull/42\n"),
                &ctx,
            ),
            PrNext::Done(PrDone::Created {
                number: 42,
                url: "https://github.com/acme/heavyweight/pull/42".to_string(),
            })
        );

        let ya_existe = failed_result(
            Some(1),
            "a pull request for branch \"hw/arreglar-bug\" into branch \"main\" already exists:\n\
             https://github.com/acme/heavyweight/pull/17\n",
        );
        assert_eq!(
            pr_next(PrStep::GhCreate, &ya_existe, &ctx),
            PrNext::Done(PrDone::Created {
                number: 17,
                url: "https://github.com/acme/heavyweight/pull/17".to_string(),
            })
        );

        let sin_gh = failed_result(None, "");
        assert_eq!(pr_next(PrStep::GhCreate, &sin_gh, &ctx), expected_compare);

        let sin_sesion_login = failed_result(
            Some(4),
            "To get started with GitHub CLI, please run:  gh auth login",
        );
        assert_eq!(
            pr_next(PrStep::GhCreate, &sin_sesion_login, &ctx),
            expected_compare
        );

        let sin_sesion_not_logged =
            failed_result(Some(4), "You are not logged into any GitHub hosts.");
        assert_eq!(
            pr_next(PrStep::GhCreate, &sin_sesion_not_logged, &ctx),
            expected_compare
        );

        let otro_error = failed_result(Some(1), "HTTP 500: Internal Server Error");
        assert_eq!(
            pr_next(PrStep::GhCreate, &otro_error, &ctx),
            expected_compare
        );

        let ok_sin_url = ok_result("salida inesperada sin url\n");
        assert_eq!(
            pr_next(PrStep::GhCreate, &ok_sin_url, &ctx),
            expected_compare
        );

        let ctx_sin_remoto = PrContext {
            remote_url: None,
            ..ctx
        };
        assert_eq!(
            pr_next(PrStep::GhCreate, &otro_error, &ctx_sin_remoto),
            PrNext::Done(PrDone::PushedOnly)
        );
    }

    #[test]
    fn pr_body_recorta_o_usa_texto_por_defecto() {
        assert_eq!(pr_body(""), "Tarea creada con Heavyweight.");
        assert_eq!(pr_body("   \n\t  "), "Tarea creada con Heavyweight.");
        assert_eq!(
            pr_body("  Resumen del cambio\n\nDetalle  "),
            "Resumen del cambio\n\nDetalle"
        );
    }

    #[test]
    fn base_branch_quita_remoto_o_devuelve_misma_rama() {
        assert_eq!(base_branch("origin/main"), "main");
        assert_eq!(base_branch("upstream/release/v2"), "release/v2");
        assert_eq!(base_branch("main"), "main");
        assert_eq!(base_branch("  origin/develop  "), "develop");
        assert_eq!(base_branch("origin/"), "origin/");
        assert_eq!(base_branch("/main"), "/main");
    }

    #[test]
    fn close_args_usa_force_solo_en_discard() {
        let wt = Path::new("/tmp/wt/tarea");
        assert_eq!(
            close_args(CloseKind::Close, wt),
            vec!["worktree", "remove", "/tmp/wt/tarea"]
        );
        assert_eq!(
            close_args(CloseKind::Discard, wt),
            vec!["worktree", "remove", "--force", "/tmp/wt/tarea"]
        );
    }

    #[test]
    fn close_outcome_cubre_ok_cambios_ausente_y_otros_errores() {
        assert_eq!(close_outcome(CloseKind::Close, &ok_result("")), Ok(()));
        assert_eq!(close_outcome(CloseKind::Discard, &ok_result("")), Ok(()));

        let dirty = failed_result(
            Some(128),
            "fatal: '/tmp/wt' contains modified or untracked files, use --force to delete it\n",
        );
        assert_eq!(
            close_outcome(CloseKind::Close, &dirty),
            Err(DIRTY_WORKTREE.to_string())
        );
        assert_eq!(
            close_outcome(CloseKind::Discard, &dirty),
            Err(
                "No se pudo quitar el worktree: fatal: '/tmp/wt' contains modified or untracked files, use --force to delete it"
                    .to_string()
            )
        );

        let missing = failed_result(Some(128), "fatal: '/tmp/wt' is not a working tree\n");
        assert_eq!(close_outcome(CloseKind::Close, &missing), Ok(()));
        assert_eq!(close_outcome(CloseKind::Discard, &missing), Ok(()));

        let other = failed_result(Some(128), "\n  fatal: permission denied  \nlinea 2\n");
        assert_eq!(
            close_outcome(CloseKind::Close, &other),
            Err("No se pudo quitar el worktree: fatal: permission denied".to_string())
        );
        assert_eq!(
            close_outcome(
                CloseKind::Discard,
                &StepResult {
                    timed_out: true,
                    ..ok_result("")
                },
            ),
            Err("No se pudo quitar el worktree: tiempo agotado".to_string())
        );
    }

    fn task_with(status: TaskStatus, worktree: bool) -> Task {
        let mut task = Task::new(TaskId(1), "Arreglar".into(), String::new(), 10);
        task.status = status;
        if worktree {
            task.worktree = Some(PathBuf::from("/tmp/wt"));
        }
        task
    }

    #[test]
    fn terminar_vale_para_cualquier_tarea_abierta() {
        for status in [TaskStatus::Pending, TaskStatus::Active, TaskStatus::WithPr] {
            for worktree in [true, false] {
                assert_eq!(
                    close_block_reason(&task_with(status, worktree), CloseKind::Close, false),
                    None
                );
            }
        }
        for kind in [CloseKind::Close, CloseKind::Discard] {
            assert_eq!(
                close_block_reason(&task_with(TaskStatus::Closed, true), kind, false),
                Some(ALREADY_FINISHED)
            );
        }
    }

    #[test]
    fn descartar_exige_una_tarea_con_carpeta_de_trabajo() {
        for status in [TaskStatus::Pending, TaskStatus::Active, TaskStatus::WithPr] {
            assert_eq!(
                close_block_reason(&task_with(status, true), CloseKind::Discard, false),
                None
            );
        }
        assert_eq!(
            close_block_reason(
                &task_with(TaskStatus::Pending, false),
                CloseKind::Discard,
                false
            ),
            Some("Usa ⌫ para borrar una tarea pendiente")
        );
        assert_eq!(
            close_block_reason(
                &task_with(TaskStatus::Active, false),
                CloseKind::Discard,
                false
            ),
            Some("Solo se pueden descartar tareas lanzadas")
        );
    }

    #[test]
    fn close_block_reason_rechaza_si_hay_otra_operacion_en_curso() {
        for status in [TaskStatus::Pending, TaskStatus::Active, TaskStatus::WithPr] {
            for kind in [CloseKind::Close, CloseKind::Discard] {
                assert_eq!(
                    close_block_reason(&task_with(status, true), kind, true),
                    Some("La tarea tiene una operación en curso")
                );
            }
        }
    }

    #[test]
    fn terminar_una_pendiente_no_habla_del_worktree() {
        let pending = task_with(TaskStatus::Pending, false);
        assert_eq!(
            confirm_message(CloseKind::Close, &pending, None, false, REPEAT_CLICK),
            "Pulsa otra vez para terminar «Arreglar»"
        );
        assert_eq!(
            confirm_message(CloseKind::Close, &pending, None, true, REPEAT_CLICK),
            "Pulsa otra vez para terminar «Arreglar»"
        );
        assert_eq!(CloseKind::Close.outcome(), TaskOutcome::Done);
        assert_eq!(CloseKind::Discard.outcome(), TaskOutcome::Discarded);
    }

    #[test]
    fn active_workdir_exige_no_cerrada_no_cerrando_y_carpeta_existente() {
        let wt = Some(PathBuf::from("/tmp/wt"));
        let root = Path::new("/tmp/repo");
        let exists = |_: &Path| true;
        let missing = |_: &Path| false;

        for status in [TaskStatus::Pending, TaskStatus::Active, TaskStatus::WithPr] {
            assert_eq!(
                active_workdir(&task_with(status, true), root, false, exists),
                wt
            );
        }
        assert_eq!(
            active_workdir(&task_with(TaskStatus::Closed, true), root, false, exists),
            None
        );
        assert_eq!(
            active_workdir(&task_with(TaskStatus::Active, true), root, true, exists),
            None
        );
        assert_eq!(
            active_workdir(&task_with(TaskStatus::Active, true), root, false, missing),
            None
        );
        assert_eq!(
            active_workdir(&task_with(TaskStatus::Active, false), root, false, exists),
            None
        );
        assert_eq!(
            active_workdir(
                &task_with(TaskStatus::Active, true),
                root,
                false,
                |p: &Path| p == Path::new("/tmp/wt")
            ),
            wt
        );
    }

    #[test]
    fn close_done_message_y_timeout() {
        assert_eq!(
            close_done_message(CloseKind::Close, "Arreglar login"),
            "Tarea terminada: Arreglar login"
        );
        assert_eq!(
            close_done_message(CloseKind::Discard, "Arreglar login"),
            "Tarea descartada: Arreglar login"
        );
        assert_eq!(CLOSE_TIMEOUT, Duration::from_secs(60));
    }

    #[test]
    fn confirm_message_para_cerrar_y_descartar() {
        let mut task = task_with(TaskStatus::Active, true);
        task.title = "Arreglar login".into();
        for status in [None, Some(AgentStatus::Idle), Some(AgentStatus::DoneUnseen)] {
            assert_eq!(
                confirm_message(
                    CloseKind::Close,
                    &task,
                    status,
                    false,
                    CloseKind::Close.repeat_key()
                ),
                "c otra vez para terminar «Arreglar login» (quita el worktree y conserva la rama)"
            );
            assert_eq!(
                confirm_message(
                    CloseKind::Close,
                    &task,
                    status,
                    true,
                    CloseKind::Close.repeat_key()
                ),
                "c otra vez para terminar «Arreglar login» (quita el worktree y la rama local, ya mergeada)"
            );
            assert_eq!(
                confirm_message(
                    CloseKind::Discard,
                    &task,
                    status,
                    false,
                    CloseKind::Discard.repeat_key()
                ),
                "x otra vez para descartar «Arreglar login» (quita el worktree y sus cambios)"
            );
            assert_eq!(
                confirm_message(
                    CloseKind::Discard,
                    &task,
                    status,
                    true,
                    CloseKind::Discard.repeat_key()
                ),
                "x otra vez para descartar «Arreglar login» (quita el worktree y sus cambios)"
            );
        }

        assert_eq!(
            confirm_message(
                CloseKind::Close,
                &task,
                Some(AgentStatus::Working),
                false,
                CloseKind::Close.repeat_key()
            ),
            "El agente está trabajando: c otra vez para terminar «Arreglar login» (quita el worktree y conserva la rama)"
        );
        assert_eq!(
            confirm_message(
                CloseKind::Close,
                &task,
                Some(AgentStatus::Working),
                true,
                CloseKind::Close.repeat_key()
            ),
            "El agente está trabajando: c otra vez para terminar «Arreglar login» (quita el worktree y la rama local, ya mergeada)"
        );
        assert_eq!(
            confirm_message(
                CloseKind::Discard,
                &task,
                Some(AgentStatus::Working),
                false,
                CloseKind::Discard.repeat_key()
            ),
            "El agente está trabajando: x otra vez para descartar «Arreglar login» (quita el worktree y sus cambios)"
        );

        assert_eq!(
            confirm_message(
                CloseKind::Close,
                &task,
                Some(AgentStatus::Blocked),
                false,
                CloseKind::Close.repeat_key()
            ),
            "El agente necesita input: c otra vez para terminar «Arreglar login» (quita el worktree y conserva la rama)"
        );
        assert_eq!(
            confirm_message(
                CloseKind::Discard,
                &task,
                Some(AgentStatus::Blocked),
                false,
                CloseKind::Discard.repeat_key()
            ),
            "El agente necesita input: x otra vez para descartar «Arreglar login» (quita el worktree y sus cambios)"
        );
    }

    fn task_in_project(status: TaskStatus) -> Task {
        let mut task = task_with(status, false);
        task.use_worktree = false;
        task
    }

    #[test]
    fn tarea_sin_worktree_se_cierra_y_descarta_sin_hablar_del_worktree() {
        for status in [TaskStatus::Active, TaskStatus::WithPr] {
            for kind in [CloseKind::Close, CloseKind::Discard] {
                assert_eq!(
                    close_block_reason(&task_in_project(status), kind, false),
                    None
                );
            }
        }
        assert!(
            close_block_reason(
                &task_in_project(TaskStatus::Pending),
                CloseKind::Discard,
                false
            )
            .is_some()
        );
        let task = task_in_project(TaskStatus::Active);
        assert_eq!(
            confirm_message(
                CloseKind::Close,
                &task,
                Some(AgentStatus::Working),
                false,
                CloseKind::Close.repeat_key()
            ),
            "El agente está trabajando: c otra vez para terminar «Arreglar»"
        );
        assert_eq!(
            confirm_message(
                CloseKind::Close,
                &task,
                None,
                true,
                CloseKind::Close.repeat_key()
            ),
            "c otra vez para terminar «Arreglar»"
        );
        assert_eq!(
            confirm_message(
                CloseKind::Discard,
                &task,
                None,
                false,
                CloseKind::Discard.repeat_key()
            ),
            "x otra vez para descartar «Arreglar» (no toca los archivos del proyecto)"
        );
    }

    #[test]
    fn tarea_sin_worktree_usa_la_raiz_del_proyecto_y_no_crea_pr() {
        let root = Path::new("/tmp/repo");
        let task = task_in_project(TaskStatus::Active);
        assert_eq!(
            active_workdir(&task, root, false, |p: &Path| p == root),
            Some(root.to_path_buf())
        );
        assert_eq!(active_workdir(&task, root, false, |_: &Path| false), None);
        assert_eq!(no_workdir_message(&task), NO_PROJECT_DIR);
        assert_eq!(
            active_workdir(
                &task_in_project(TaskStatus::Pending),
                root,
                false,
                |_: &Path| true
            ),
            None
        );
        assert!(!can_start_pr(&task, false));
    }

    #[test]
    fn pr_step_command_y_timeouts_por_paso() {
        assert_eq!(
            pr_step_command(
                PrStep::Status,
                "origin/main",
                "origin",
                "hw/fix",
                "Arreglar",
                "Detalle",
                false,
            ),
            ("git", vec!["status".into(), "--porcelain".into()])
        );
        assert_eq!(
            pr_step_command(
                PrStep::Ahead,
                "origin/main",
                "origin",
                "hw/fix",
                "Arreglar",
                "Detalle",
                false,
            ),
            (
                "git",
                vec![
                    "rev-list".into(),
                    "--count".into(),
                    "origin/main..HEAD".into(),
                ],
            )
        );
        assert_eq!(
            pr_step_command(
                PrStep::Push,
                "origin/main",
                "upstream",
                "hw/fix",
                "Arreglar",
                "Detalle",
                false,
            ),
            (
                "git",
                vec![
                    "push".into(),
                    "-u".into(),
                    "upstream".into(),
                    "hw/fix".into(),
                ],
            )
        );
        assert_eq!(
            pr_step_command(
                PrStep::RemoteUrl,
                "origin/main",
                "upstream",
                "hw/fix",
                "Arreglar",
                "Detalle",
                false,
            ),
            (
                "git",
                vec!["remote".into(), "get-url".into(), "upstream".into()],
            )
        );
        assert_eq!(
            pr_step_command(
                PrStep::GhCreate,
                "origin/main",
                "origin",
                "hw/fix",
                "Arreglar",
                "   ",
                false,
            ),
            (
                "gh",
                vec![
                    "pr".into(),
                    "create".into(),
                    "--base".into(),
                    "main".into(),
                    "--head".into(),
                    "hw/fix".into(),
                    "--title".into(),
                    "Arreglar".into(),
                    "--body".into(),
                    "Tarea creada con Heavyweight.".into(),
                ]
            )
        );
        assert_eq!(
            pr_step_command(
                PrStep::GhCreate,
                "origin/main",
                "origin",
                "hw/fix",
                "Arreglar",
                "Detalle",
                true,
            ),
            (
                "gh",
                vec![
                    "pr".into(),
                    "create".into(),
                    "--base".into(),
                    "main".into(),
                    "--head".into(),
                    "hw/fix".into(),
                    "--title".into(),
                    "Arreglar".into(),
                    "--body".into(),
                    "Detalle".into(),
                    "--draft".into(),
                ]
            )
        );

        assert_eq!(pr_step_timeout(PrStep::Status), Duration::from_secs(15));
        assert_eq!(pr_step_timeout(PrStep::Ahead), Duration::from_secs(15));
        assert_eq!(pr_step_timeout(PrStep::Push), Duration::from_secs(120));
        assert_eq!(pr_step_timeout(PrStep::RemoteUrl), Duration::from_secs(10));
        assert_eq!(pr_step_timeout(PrStep::GhCreate), Duration::from_secs(60));
    }

    #[test]
    fn can_start_pr_exige_active_worktree_rama_y_sin_otro_en_curso() {
        let mut task = Task::new(TaskId(1), "Arreglar".into(), String::new(), 10);
        assert!(!can_start_pr(&task, false));

        task.status = TaskStatus::Active;
        assert!(!can_start_pr(&task, false));

        task.worktree = Some(PathBuf::from("/tmp/wt"));
        assert!(!can_start_pr(&task, false));

        task.branch = Some(String::new());
        assert!(!can_start_pr(&task, false));

        task.branch = Some("hw/arreglar".into());
        assert!(can_start_pr(&task, false));
        assert!(!can_start_pr(&task, true));

        task.status = TaskStatus::WithPr;
        assert!(!can_start_pr(&task, false));

        task.status = TaskStatus::Closed;
        assert!(!can_start_pr(&task, false));
    }

    #[test]
    fn can_request_pr_valida_estado_worktree_rama_y_ocupada() {
        let mut task = Task::new(TaskId(1), "Arreglar".into(), String::new(), 10);
        assert_eq!(
            can_request_pr(&task, false),
            Err("la tarea no está en curso")
        );

        task.status = TaskStatus::Closed;
        assert_eq!(
            can_request_pr(&task, false),
            Err("la tarea no está en curso")
        );

        task.status = TaskStatus::Active;
        task.use_worktree = false;
        task.worktree = Some(PathBuf::from("/tmp/wt"));
        task.branch = Some("hw/arreglar".into());
        assert_eq!(
            can_request_pr(&task, false),
            Err("la tarea no tiene rama propia: haz el push y el PR desde la terminal")
        );

        task.use_worktree = true;
        task.worktree = None;
        assert_eq!(
            can_request_pr(&task, false),
            Err("la tarea no tiene rama propia: haz el push y el PR desde la terminal")
        );

        task.worktree = Some(PathBuf::from("/tmp/wt"));
        task.branch = None;
        assert_eq!(
            can_request_pr(&task, false),
            Err("la tarea no tiene rama propia: haz el push y el PR desde la terminal")
        );

        task.branch = Some(String::new());
        assert_eq!(
            can_request_pr(&task, false),
            Err("la tarea no tiene rama propia: haz el push y el PR desde la terminal")
        );

        task.branch = Some("hw/arreglar".into());
        assert_eq!(
            can_request_pr(&task, true),
            Err("la tarea tiene una operación en curso; vuelve a intentarlo")
        );
        assert_eq!(can_request_pr(&task, false), Ok(()));

        task.status = TaskStatus::WithPr;
        assert_eq!(can_request_pr(&task, false), Ok(()));
        assert_eq!(
            can_request_pr(&task, true),
            Err("la tarea tiene una operación en curso; vuelve a intentarlo")
        );
    }

    #[test]
    fn close_env_pide_los_avisos_de_git_en_ingles() {
        let env = close_env("/usr/bin");
        assert!(env.contains(&("PATH".to_string(), "/usr/bin".to_string())));
        assert!(env.contains(&("LANGUAGE".to_string(), "en".to_string())));
    }

    #[test]
    fn text_or_recorta_o_usa_fallback() {
        assert_eq!(text_or(Some("Nuevo título".into()), "Base"), "Nuevo título");
        assert_eq!(
            text_or(Some("  Con espacios \n\t ".into()), "Base"),
            "Con espacios"
        );
        assert_eq!(text_or(Some(String::new()), "Base"), "Base");
        assert_eq!(text_or(Some("   \n\t ".into()), "Base"), "Base");
        assert_eq!(text_or(None, "Base"), "Base");
    }
}
