use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hw_core::config::Config;
use hw_core::resume::ResumeInfo;
use hw_core::{
    LaunchArgs, LaunchSpec, LaunchSpecs, PaneId, Profile, Task, TaskId, TaskKind, TaskStatus,
    WorkspaceId, WorkspaceView, git, paths,
};
use hw_term::CommandSpec;

use crate::App;
use crate::task_close::NO_PROJECT_DIR;
use crate::task_list::can_relaunch;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchKind {
    Create,
    Relaunch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchStep {
    ResolvePath,
    Fetch,
    ListBranches,
    AddWorktree,
    PruneWorktree,
    AddExistingWorktree,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepResult {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub cancelled: bool,
}

impl StepResult {
    pub(crate) fn ok(&self) -> bool {
        self.code == Some(0) && !self.timed_out && !self.cancelled
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NextAction {
    Run(LaunchStep),
    Finish,
    Fail(String),
}

const DEFAULT_FALLBACK_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
const EXTRA_PATH_ENTRIES: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];
const OFFLINE_FETCH_TOAST: &str = "Sin conexión: se usa la última copia de la rama base";

fn step_error_detail(result: &StepResult) -> &str {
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

fn worktree_step_outcome(verb: &str, result: &StepResult) -> NextAction {
    if result.ok() {
        NextAction::Finish
    } else {
        NextAction::Fail(format!(
            "No se pudo {verb} el worktree: {}",
            step_error_detail(result)
        ))
    }
}

pub(crate) fn next_after(
    kind: LaunchKind,
    step: LaunchStep,
    result: &StepResult,
    has_fetch: bool,
) -> (NextAction, Option<String>) {
    match step {
        LaunchStep::ResolvePath => {
            let next = match kind {
                LaunchKind::Create if has_fetch => LaunchStep::Fetch,
                LaunchKind::Create => LaunchStep::ListBranches,
                LaunchKind::Relaunch => LaunchStep::PruneWorktree,
            };
            (NextAction::Run(next), None)
        }
        LaunchStep::Fetch => {
            let toast = if result.ok() {
                None
            } else {
                Some(OFFLINE_FETCH_TOAST.to_string())
            };
            (NextAction::Run(LaunchStep::ListBranches), toast)
        }
        LaunchStep::ListBranches => (NextAction::Run(LaunchStep::AddWorktree), None),
        LaunchStep::AddWorktree => (worktree_step_outcome("crear", result), None),
        LaunchStep::PruneWorktree => (NextAction::Run(LaunchStep::AddExistingWorktree), None),
        LaunchStep::AddExistingWorktree => (worktree_step_outcome("recrear", result), None),
    }
}

pub(crate) fn split_base(base: &str) -> Option<(String, String)> {
    let (remote, branch) = base.trim().split_once('/')?;
    if remote.is_empty() || branch.is_empty() {
        return None;
    }
    Some((remote.to_string(), branch.to_string()))
}

pub(crate) fn fallback_path(current: Option<&str>) -> String {
    let base = current
        .filter(|p| !p.is_empty())
        .unwrap_or(DEFAULT_FALLBACK_PATH);
    let mut entries: Vec<&str> = Vec::new();
    for entry in base.split(':').filter(|entry| !entry.is_empty()) {
        if !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    if entries.is_empty() {
        entries.extend(DEFAULT_FALLBACK_PATH.split(':'));
    }
    for extra in EXTRA_PATH_ENTRIES {
        if !entries.contains(&extra) {
            entries.push(extra);
        }
    }
    entries.join(":")
}

pub(crate) fn login_path_from(result: &StepResult, current: Option<&str>) -> String {
    if result.ok() {
        let trimmed = result.stdout.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    fallback_path(current)
}

pub(crate) fn path_probe_command(
    config_shell: &str,
    env_shell: Option<&str>,
) -> (String, Vec<String>) {
    let shell = if !config_shell.trim().is_empty() {
        config_shell.trim()
    } else {
        env_shell
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("/bin/zsh")
    };
    (
        shell.to_string(),
        vec![
            "-l".to_string(),
            "-c".to_string(),
            "printf %s \"$PATH\"".to_string(),
        ],
    )
}

pub(crate) fn git_env(path: &str) -> Vec<(String, String)> {
    vec![
        ("PATH".to_string(), path.to_string()),
        ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
    ]
}

pub(crate) fn choose_first_command(
    pending: Option<String>,
    resume: Option<String>,
) -> Option<String> {
    pending.or(resume)
}

pub(crate) fn step_timeout(step: LaunchStep) -> Duration {
    match step {
        LaunchStep::ResolvePath => Duration::from_secs(10),
        LaunchStep::Fetch => Duration::from_secs(60),
        LaunchStep::ListBranches => Duration::from_secs(15),
        LaunchStep::AddWorktree => Duration::from_secs(120),
        LaunchStep::PruneWorktree => Duration::from_secs(60),
        LaunchStep::AddExistingWorktree => Duration::from_secs(120),
    }
}

pub(crate) fn missing_profile_notice(cfg: &Config, chosen: Option<&str>) -> Option<String> {
    let name = chosen.map(str::trim).filter(|s| !s.is_empty())?;
    if cfg.profile(name).is_some() {
        return None;
    }
    let fallback = cfg.task_profile_name(None);
    Some(format!(
        "El perfil «{name}» ya no existe: se usa «{fallback}»"
    ))
}

fn is_safe_agent_name(agent: &str) -> bool {
    !agent.is_empty()
        && agent
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(crate) fn prepare_permissions(
    agent: &str,
    spec: &LaunchSpec,
    allow: bool,
    dir: &Path,
) -> Option<PathBuf> {
    if !allow || !is_safe_agent_name(agent) {
        return None;
    }
    let perms = spec.permissions.as_ref()?;
    let source = paths::expand_home(&perms.file);
    let settings = match std::fs::read_to_string(&source) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            log::warn!(
                "no se pudieron leer los permisos de {agent} en {}: {e}",
                source.display()
            );
            return None;
        }
    };
    let Some(merged) = hw_core::merge_permissions(settings.as_deref(), &perms.allow) else {
        log::warn!(
            "no se pudieron combinar los permisos de {agent} desde {}",
            source.display()
        );
        return None;
    };
    let target = dir.join(format!("{agent}-permisos.json"));
    if std::fs::read_to_string(&target).ok().as_deref() == Some(merged.as_str()) {
        return Some(target);
    }
    if let Err(e) = std::fs::create_dir_all(dir)
        .and_then(|()| hw_core::config::write_atomic(&target, &merged))
        .and_then(|()| std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)))
    {
        log::warn!(
            "no se pudieron guardar los permisos de {agent} en {}: {e}",
            target.display()
        );
        return None;
    }
    Some(target)
}

pub(crate) fn prepare_integration(spec: &LaunchSpec, dir: &Path) -> Option<PathBuf> {
    if spec.integration.is_empty() {
        return None;
    }
    let Some(content) = hw_core::integration_source(&spec.integration) else {
        log::warn!("integración desconocida: {}", spec.integration);
        return None;
    };
    let target = dir.join(&spec.integration);
    if std::fs::read_to_string(&target).ok().as_deref() == Some(content) {
        return Some(target);
    }
    if let Err(e) = std::fs::create_dir_all(dir)
        .and_then(|()| hw_core::config::write_atomic(&target, content))
        .and_then(|()| std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)))
    {
        log::warn!(
            "no se pudo guardar la integración {} en {}: {e}",
            spec.integration,
            target.display()
        );
        return None;
    }
    Some(target)
}

pub(crate) fn hw_binary() -> String {
    std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok())
        .unwrap_or_default()
}

pub(crate) fn resolve_profile(cfg: &Config, specs: &LaunchSpecs, chosen: Option<&str>) -> Profile {
    let name = cfg.task_profile_name(chosen);
    split_profile(cfg.profile(&name).unwrap_or_default(), specs)
}

pub(crate) fn split_profile(mut profile: Profile, specs: &LaunchSpecs) -> Profile {
    if profile.model.is_empty()
        && profile.effort.is_empty()
        && !profile.args.is_empty()
        && let Some(spec) = specs.get(&profile.agent)
    {
        let split = spec.split_args(&profile.args);
        profile.model = split.model;
        profile.effort = split.effort;
        profile.args = split.rest;
    }
    profile
}

pub(crate) fn should_open_task_view(
    active_workspace: Option<(WorkspaceId, WorkspaceView)>,
    task_workspace: WorkspaceId,
    task_id: TaskId,
) -> bool {
    active_workspace.is_some_and(|(ws_id, view)| {
        ws_id == task_workspace
            && (view == WorkspaceView::List || view == WorkspaceView::Task(task_id))
    })
}

pub(crate) fn has_agent_tabs(task: &Task) -> bool {
    task.tabs.iter().any(|tab| Some(tab.id) != task.refine_tab)
}

struct TaskLaunchState {
    kind: LaunchKind,
    with_prompt: bool,
    branch: Option<String>,
    worktree: Option<PathBuf>,
}

#[derive(Default)]
pub(crate) struct Launches {
    in_flight: HashMap<u64, (TaskId, LaunchStep)>,
    tasks: HashMap<TaskId, TaskLaunchState>,
    login_path: Option<String>,
    path_probe: Option<u64>,
    waiting_path: Vec<TaskId>,
    pending_first: HashMap<PaneId, String>,
    resuming: HashMap<PaneId, ResumeInfo>,
}

impl Launches {
    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.path_probe == Some(id) || self.in_flight.contains_key(&id)
    }

    pub(crate) fn login_path_known(&self) -> bool {
        self.login_path.is_some()
    }

    fn start_path_probe(&mut self, id: u64) {
        self.path_probe = Some(id);
    }

    fn finish_path_probe(&mut self, result: &StepResult, current: Option<&str>) -> Vec<TaskId> {
        self.path_probe = None;
        self.login_path = Some(login_path_from(result, current));
        std::mem::take(&mut self.waiting_path)
    }

    pub(crate) fn is_launching(&self, id: TaskId) -> bool {
        self.tasks.contains_key(&id)
    }

    pub(crate) fn effective_path(&self) -> String {
        match &self.login_path {
            Some(path) => path.clone(),
            None => fallback_path(std::env::var("PATH").ok().as_deref()),
        }
    }

    pub(crate) fn set_resuming(&mut self, pane: PaneId, info: ResumeInfo) {
        self.resuming.insert(pane, info);
    }

    pub(crate) fn is_resuming(&self, pane: PaneId, agent: &str, session: &str) -> bool {
        self.resuming
            .get(&pane)
            .is_some_and(|r| r.agent == agent && r.session == session)
    }

    pub(crate) fn take_resuming(&mut self, pane: PaneId, agent: &str) -> Option<ResumeInfo> {
        if self.resuming.get(&pane)?.agent != agent {
            return None;
        }
        self.resuming.remove(&pane)
    }

    pub(crate) fn forget_resuming(&mut self, pane: PaneId) {
        self.resuming.remove(&pane);
    }

    pub(crate) fn has_first_command(&self, pane: PaneId) -> bool {
        self.pending_first.contains_key(&pane)
    }

    pub(crate) fn set_first_command(&mut self, pane: PaneId, command: String) {
        self.pending_first.insert(pane, command);
    }

    pub(crate) fn take_first_command(
        &mut self,
        pane: PaneId,
        resume: Option<String>,
    ) -> Option<String> {
        choose_first_command(self.pending_first.remove(&pane), resume)
    }
}

struct TaskWorkspaceInfo {
    workspace_id: WorkspaceId,
    project_root: PathBuf,
    project_name: String,
    title: String,
    description: String,
    kind: Option<TaskKind>,
}

impl App {
    pub(crate) fn is_launching(&self, id: TaskId) -> bool {
        self.launches.is_launching(id)
    }

    fn probe_login_path(&mut self) {
        if self.launches.login_path_known() || self.launches.path_probe.is_some() {
            return;
        }
        let env_shell = std::env::var("SHELL").ok();
        let (program, args) = path_probe_command(&self.config.shell, env_shell.as_deref());
        let cmd_id = self.next_command_id();
        self.launches.start_path_probe(cmd_id);
        self.reactor.run_command(
            cmd_id,
            CommandSpec {
                program,
                args,
                cwd: None,
                env: Vec::new(),
                timeout: Some(step_timeout(LaunchStep::ResolvePath)),
            },
        );
    }

    pub(crate) fn ensure_login_path(&mut self) -> bool {
        if self.launches.login_path_known() {
            return true;
        }
        self.probe_login_path();
        false
    }

    fn start_launch_flow(&mut self, id: TaskId, first: LaunchStep) {
        if !self.launches.login_path_known() {
            self.launches.waiting_path.push(id);
            self.probe_login_path();
            return;
        }
        self.run_launch_step(id, first);
    }

    pub(crate) fn launch_task(&mut self, id: TaskId, with_prompt: bool) -> bool {
        let Some(task) = self.session.task(id) else {
            return false;
        };
        if task.status != TaskStatus::Pending || task.worktree.is_some() || self.is_launching(id) {
            return false;
        }
        if task.proposal.is_some() {
            self.toast("Revisa la propuesta antes de lanzar");
            return false;
        }
        if !task.use_worktree {
            return self.launch_in_project(id, with_prompt);
        }
        self.launches.tasks.insert(
            id,
            TaskLaunchState {
                kind: LaunchKind::Create,
                with_prompt,
                branch: None,
                worktree: None,
            },
        );
        self.needs_redraw = true;

        let first = if split_base(&self.config.tasks.base).is_some() {
            LaunchStep::Fetch
        } else {
            LaunchStep::ListBranches
        };
        self.start_launch_flow(id, first);
        true
    }

    fn launch_in_project(&mut self, id: TaskId, with_prompt: bool) -> bool {
        let Some(info) = self.task_workspace_info(id) else {
            return false;
        };
        if !info.project_root.is_dir() {
            self.toast(NO_PROJECT_DIR);
            return false;
        }
        let Some(task) = self.session.task_mut(id) else {
            return false;
        };
        task.status = TaskStatus::Active;
        let root = info.project_root.clone();
        self.start_task_session(id, root, with_prompt, info);
        true
    }

    pub(crate) fn relaunch_task(&mut self, id: TaskId) -> bool {
        if self.task_busy(id) || !self.task_list.is_missing(id) {
            return false;
        }
        let Some(task) = self.session.task(id) else {
            return false;
        };
        if !can_relaunch(task, true) {
            return false;
        }
        let (Some(branch), Some(worktree)) = (task.branch.clone(), task.worktree.clone()) else {
            return false;
        };
        self.launches.tasks.insert(
            id,
            TaskLaunchState {
                kind: LaunchKind::Relaunch,
                with_prompt: false,
                branch: Some(branch),
                worktree: Some(worktree),
            },
        );
        self.needs_redraw = true;
        self.start_launch_flow(id, LaunchStep::PruneWorktree);
        true
    }

    pub(crate) fn task_profile(&self, id: TaskId) -> Profile {
        let chosen = self
            .session
            .task(id)
            .and_then(|task| task.profile.as_deref());
        resolve_profile(&self.config, &self.launch_specs, chosen)
    }

    fn missing_profile_notice(&self, id: TaskId) -> Option<String> {
        let chosen = self
            .session
            .task(id)
            .and_then(|task| task.profile.as_deref());
        missing_profile_notice(&self.config, chosen)
    }

    fn task_agent_command(&self, id: TaskId, prompt: Option<&str>) -> Result<String, String> {
        let profile = self.task_profile(id);
        let Some(spec) = self.launch_specs.get(&profile.agent) else {
            return Err(format!("Agente no soportado: {}", profile.agent));
        };
        let task = self.session.task(id);
        let use_worktree = task.is_none_or(|t| t.use_worktree);
        let instructions = git::task_instructions(use_worktree, task.and_then(|t| t.kind));
        let integrations_dir = paths::integrations_dir();
        let permissions = prepare_permissions(
            &profile.agent,
            spec,
            self.config.tasks.allow_task_commands,
            &integrations_dir,
        );
        let integration = prepare_integration(spec, &integrations_dir);
        let hw = hw_binary();
        Ok(spec.start_command(&LaunchArgs {
            model: &profile.model,
            effort: &profile.effort,
            extra: &profile.args,
            instructions: Some(&instructions),
            allow_task_commands: self.config.tasks.allow_task_commands,
            permissions: permissions.as_deref().and_then(|p| p.to_str()),
            integration: integration.as_deref().and_then(|p| p.to_str()),
            prompt,
            hw: &hw,
        }))
    }

    pub(crate) fn open_task_agent(&mut self, id: TaskId) -> bool {
        let workdir = match self.task_active_workdir(id) {
            Ok(dir) => dir,
            Err(reason) => {
                self.toast(reason);
                return false;
            }
        };
        let Some(pane) = self.session.add_task_tab(id, workdir) else {
            return false;
        };
        match self.task_agent_command(id, None) {
            Ok(cmd) => {
                self.launches.set_first_command(pane, cmd);
                if let Some(msg) = self.missing_profile_notice(id) {
                    self.toast(msg);
                }
            }
            Err(msg) => self.toast(msg),
        }
        self.schedule_save();
        self.after_layout_change();
        true
    }

    pub(crate) fn launch_command_done(
        &mut self,
        id: u64,
        code: Option<i32>,
        stdout: String,
        stderr: String,
        timed_out: bool,
        cancelled: bool,
    ) -> bool {
        if self.launches.path_probe == Some(id) {
            let result = StepResult {
                code,
                stdout,
                stderr,
                timed_out,
                cancelled,
            };
            let current_path = std::env::var("PATH").ok();
            let waiting = self
                .launches
                .finish_path_probe(&result, current_path.as_deref());
            for waiting_id in waiting {
                self.handle_launch_step_done(waiting_id, LaunchStep::ResolvePath, &result);
            }
            self.login_path_ready();
            return true;
        }
        let Some((task_id, step)) = self.launches.in_flight.remove(&id) else {
            return false;
        };
        let result = StepResult {
            code,
            stdout,
            stderr,
            timed_out,
            cancelled,
        };
        self.handle_launch_step_done(task_id, step, &result);
        true
    }

    fn task_workspace_info(&self, id: TaskId) -> Option<TaskWorkspaceInfo> {
        self.session.workspaces.iter().find_map(|ws| {
            ws.tasks
                .iter()
                .find(|t| t.id == id)
                .map(|task| TaskWorkspaceInfo {
                    workspace_id: ws.id,
                    project_root: ws.root.clone(),
                    project_name: ws.name.clone(),
                    title: task.title.clone(),
                    description: task.description.clone(),
                    kind: task.kind,
                })
        })
    }

    fn reserved_branches_in_workspace(
        &self,
        workspace_id: WorkspaceId,
        exclude: TaskId,
    ) -> Vec<String> {
        let Some(ws) = self
            .session
            .workspaces
            .iter()
            .find(|w| w.id == workspace_id)
        else {
            return Vec::new();
        };
        ws.tasks
            .iter()
            .filter(|t| t.id != exclude)
            .filter_map(|t| self.launches.tasks.get(&t.id)?.branch.clone())
            .collect()
    }

    fn run_launch_step(&mut self, task_id: TaskId, step: LaunchStep) {
        if !self.launches.tasks.contains_key(&task_id) {
            return;
        }
        let Some(info) = self.task_workspace_info(task_id) else {
            self.launches.tasks.remove(&task_id);
            self.needs_redraw = true;
            return;
        };
        let login_path = self.launches.effective_path();

        let args = match step {
            LaunchStep::ResolvePath => return,
            LaunchStep::Fetch => match split_base(&self.config.tasks.base) {
                Some((remote, branch)) => git::fetch_args(&remote, &branch),
                None => {
                    self.run_launch_step(task_id, LaunchStep::ListBranches);
                    return;
                }
            },
            LaunchStep::ListBranches => git::branch_list_args(),
            LaunchStep::AddWorktree => {
                let Some(branch) = self
                    .launches
                    .tasks
                    .get(&task_id)
                    .and_then(|s| s.branch.clone())
                else {
                    self.launches.tasks.remove(&task_id);
                    self.needs_redraw = true;
                    return;
                };
                let worktree = git::worktree_path(
                    &self.config.tasks.worktrees_dir_path(),
                    &info.project_name,
                    &git::worktree_slug(&branch),
                );
                if let Some(parent) = worktree.parent()
                    && let Err(e) = std::fs::create_dir_all(parent)
                {
                    self.launches.tasks.remove(&task_id);
                    self.toast(format!("No se pudo crear la carpeta del worktree: {e}"));
                    return;
                }
                if let Some(state) = self.launches.tasks.get_mut(&task_id) {
                    state.worktree = Some(worktree.clone());
                }
                git::worktree_add_args(&branch, &worktree, &self.config.tasks.base)
            }
            LaunchStep::PruneWorktree => git::worktree_prune_args(),
            LaunchStep::AddExistingWorktree => {
                let Some((branch, worktree)) = self
                    .launches
                    .tasks
                    .get(&task_id)
                    .and_then(|s| Some((s.branch.clone()?, s.worktree.clone()?)))
                else {
                    self.launches.tasks.remove(&task_id);
                    self.needs_redraw = true;
                    return;
                };
                if let Some(parent) = worktree.parent()
                    && !parent.as_os_str().is_empty()
                    && let Err(e) = std::fs::create_dir_all(parent)
                {
                    self.launches.tasks.remove(&task_id);
                    self.toast(format!("No se pudo crear la carpeta del worktree: {e}"));
                    return;
                }
                git::worktree_add_existing_args(&worktree, &branch)
            }
        };

        let cmd_id = self.next_command_id();
        self.launches.in_flight.insert(cmd_id, (task_id, step));
        self.reactor.run_command(
            cmd_id,
            CommandSpec {
                program: "git".to_string(),
                args,
                cwd: Some(info.project_root),
                env: git_env(&login_path),
                timeout: Some(step_timeout(step)),
            },
        );
    }

    fn handle_launch_step_done(&mut self, task_id: TaskId, step: LaunchStep, result: &StepResult) {
        let Some(kind) = self.launches.tasks.get(&task_id).map(|s| s.kind) else {
            return;
        };
        let Some(info) = self.task_workspace_info(task_id) else {
            self.launches.tasks.remove(&task_id);
            self.needs_redraw = true;
            return;
        };

        if step == LaunchStep::ListBranches {
            let mut existing = git::parse_branch_list(&result.stdout);
            existing.extend(self.reserved_branches_in_workspace(info.workspace_id, task_id));
            let worktrees_dir = self.config.tasks.worktrees_dir_path();
            let branch = git::choose_branch(info.kind, &info.title, &existing, |slug| {
                git::worktree_path(&worktrees_dir, &info.project_name, slug).exists()
            });
            if let Some(state) = self.launches.tasks.get_mut(&task_id) {
                state.branch = Some(branch);
            }
        }
        if step == LaunchStep::PruneWorktree && !result.ok() {
            log::warn!("git worktree prune falló: {}", step_error_detail(result));
        }

        let has_fetch = split_base(&self.config.tasks.base).is_some();
        let (action, notice) = next_after(kind, step, result, has_fetch);
        if let Some(msg) = notice {
            self.toast(msg);
        }

        match action {
            NextAction::Run(next_step) => self.run_launch_step(task_id, next_step),
            NextAction::Fail(msg) => {
                self.launches.tasks.remove(&task_id);
                self.toast(msg);
            }
            NextAction::Finish => {
                let Some(state) = self.launches.tasks.remove(&task_id) else {
                    return;
                };
                match state.kind {
                    LaunchKind::Create => self.finish_create_launch(task_id, state, info),
                    LaunchKind::Relaunch => self.finish_relaunch(task_id, state, info),
                }
            }
        }
    }

    pub(crate) fn can_open_task_view(&self, workspace: WorkspaceId, id: TaskId) -> bool {
        let active = (!self.session.dashboard && self.session.review.is_none())
            .then(|| self.session.active_workspace().map(|ws| (ws.id, ws.view)))
            .flatten();
        should_open_task_view(active, workspace, id)
    }

    fn finish_create_launch(
        &mut self,
        task_id: TaskId,
        state: TaskLaunchState,
        info: TaskWorkspaceInfo,
    ) {
        let (Some(branch), Some(worktree)) = (state.branch, state.worktree) else {
            self.needs_redraw = true;
            return;
        };
        let Some(task) = self.session.task_mut(task_id) else {
            self.needs_redraw = true;
            return;
        };
        task.status = TaskStatus::Active;
        task.branch = Some(branch);
        task.worktree = Some(worktree.clone());
        task.base = self.config.tasks.base.clone();
        self.start_task_session(task_id, worktree, state.with_prompt, info);
    }

    fn start_task_session(
        &mut self,
        task_id: TaskId,
        workdir: PathBuf,
        with_prompt: bool,
        info: TaskWorkspaceInfo,
    ) {
        if let Some(task) = self.session.task_mut(task_id) {
            task.prompt_sent = with_prompt;
        }
        let Some(pane) = self.session.add_task_tab(task_id, workdir) else {
            self.needs_redraw = true;
            return;
        };
        self.refresh_task_git(task_id);
        let by_agent = self.session.task(task_id).is_some_and(|t| t.by_agent);
        let prompt = with_prompt.then(|| git::task_prompt(&info.title, &info.description));
        let noticed = match self.task_agent_command(task_id, prompt.as_deref()) {
            Ok(cmd) => {
                self.launches.pending_first.insert(pane, cmd);
                if let Some(msg) = self.missing_profile_notice(task_id) {
                    self.toast(msg);
                    true
                } else {
                    false
                }
            }
            Err(msg) => {
                self.toast(msg);
                true
            }
        };
        let content = self.content_rect(self.main_rect());
        self.ensure_spawned(pane, content);

        if !by_agent && self.can_open_task_view(info.workspace_id, task_id) {
            self.session.set_view(WorkspaceView::Task(task_id));
        } else if !noticed {
            self.toast(format!("Tarea lista: {}", info.title));
        }

        self.schedule_save();
        self.after_layout_change();
    }

    fn finish_relaunch(
        &mut self,
        task_id: TaskId,
        state: TaskLaunchState,
        info: TaskWorkspaceInfo,
    ) {
        let Some(worktree) = state.worktree else {
            self.needs_redraw = true;
            return;
        };
        let Some(has_tabs) = self.session.task(task_id).map(has_agent_tabs) else {
            self.task_list.clear_missing(task_id);
            self.needs_redraw = true;
            return;
        };
        self.task_list.clear_missing(task_id);

        let noticed = if !has_tabs {
            let Some(pane) = self.session.add_task_tab(task_id, worktree) else {
                self.needs_redraw = true;
                return;
            };
            let noticed = match self.task_agent_command(task_id, None) {
                Ok(cmd) => {
                    self.launches.pending_first.insert(pane, cmd);
                    if let Some(msg) = self.missing_profile_notice(task_id) {
                        self.toast(msg);
                        true
                    } else {
                        false
                    }
                }
                Err(msg) => {
                    self.toast(msg);
                    true
                }
            };
            let content = self.content_rect(self.main_rect());
            self.ensure_spawned(pane, content);
            noticed
        } else {
            false
        };

        if self.can_open_task_view(info.workspace_id, task_id) {
            self.session.set_view(WorkspaceView::Task(task_id));
        } else if !noticed {
            self.toast(format!("Worktree recreado: {}", info.title));
        }

        self.schedule_save();
        self.after_layout_change();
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

    #[test]
    fn step_result_ok_verifica_codigo_timeout_y_cancelacion() {
        assert!(ok_result("").ok());
        assert!(!failed_result(Some(1), "").ok());
        assert!(!failed_result(None, "").ok());
        assert!(
            !StepResult {
                timed_out: true,
                ..ok_result("")
            }
            .ok()
        );
        assert!(
            !StepResult {
                cancelled: true,
                ..ok_result("")
            }
            .ok()
        );
    }

    #[test]
    fn next_after_resolve_path_sigue_con_o_sin_fetch_y_sin_aviso() {
        let ok = ok_result("/usr/bin");
        let fail = failed_result(Some(1), "boom");

        assert_eq!(
            next_after(LaunchKind::Create, LaunchStep::ResolvePath, &ok, true),
            (NextAction::Run(LaunchStep::Fetch), None)
        );
        assert_eq!(
            next_after(LaunchKind::Create, LaunchStep::ResolvePath, &ok, false),
            (NextAction::Run(LaunchStep::ListBranches), None)
        );
        assert_eq!(
            next_after(LaunchKind::Create, LaunchStep::ResolvePath, &fail, true),
            (NextAction::Run(LaunchStep::Fetch), None)
        );
        assert_eq!(
            next_after(LaunchKind::Create, LaunchStep::ResolvePath, &fail, false),
            (NextAction::Run(LaunchStep::ListBranches), None)
        );
    }

    #[test]
    fn next_after_fetch_avisa_solo_cuando_falla() {
        assert_eq!(
            next_after(LaunchKind::Create, LaunchStep::Fetch, &ok_result(""), true),
            (NextAction::Run(LaunchStep::ListBranches), None)
        );
        assert_eq!(
            next_after(
                LaunchKind::Create,
                LaunchStep::Fetch,
                &failed_result(Some(128), "Could not resolve host"),
                true,
            ),
            (
                NextAction::Run(LaunchStep::ListBranches),
                Some("Sin conexión: se usa la última copia de la rama base".to_string()),
            )
        );
        let timeout = StepResult {
            timed_out: true,
            ..ok_result("")
        };
        assert_eq!(
            next_after(LaunchKind::Create, LaunchStep::Fetch, &timeout, true),
            (
                NextAction::Run(LaunchStep::ListBranches),
                Some("Sin conexión: se usa la última copia de la rama base".to_string()),
            )
        );
    }

    #[test]
    fn next_after_list_branches_siempre_pasa_a_add_worktree() {
        assert_eq!(
            next_after(
                LaunchKind::Create,
                LaunchStep::ListBranches,
                &ok_result("main\n"),
                true
            ),
            (NextAction::Run(LaunchStep::AddWorktree), None)
        );
        assert_eq!(
            next_after(
                LaunchKind::Create,
                LaunchStep::ListBranches,
                &failed_result(Some(128), "not a git repo"),
                false,
            ),
            (NextAction::Run(LaunchStep::AddWorktree), None)
        );
    }

    #[test]
    fn next_after_add_worktree_termina_o_reporta_detalle() {
        assert_eq!(
            next_after(
                LaunchKind::Create,
                LaunchStep::AddWorktree,
                &ok_result(""),
                true
            ),
            (NextAction::Finish, None)
        );

        let timeout = StepResult {
            code: None,
            stdout: String::new(),
            stderr: "algo en stderr".to_string(),
            timed_out: true,
            cancelled: false,
        };
        assert_eq!(
            next_after(LaunchKind::Create, LaunchStep::AddWorktree, &timeout, true),
            (
                NextAction::Fail("No se pudo crear el worktree: tiempo agotado".to_string()),
                None,
            )
        );

        let con_stderr = failed_result(
            Some(128),
            "\n   \n  fatal: invalid reference: origin/main  \nsegunda linea\n",
        );
        assert_eq!(
            next_after(
                LaunchKind::Create,
                LaunchStep::AddWorktree,
                &con_stderr,
                true
            ),
            (
                NextAction::Fail(
                    "No se pudo crear el worktree: fatal: invalid reference: origin/main"
                        .to_string(),
                ),
                None,
            )
        );

        let sin_stderr = failed_result(Some(1), "   \n\t\n");
        assert_eq!(
            next_after(
                LaunchKind::Create,
                LaunchStep::AddWorktree,
                &sin_stderr,
                true
            ),
            (
                NextAction::Fail("No se pudo crear el worktree: error desconocido".to_string()),
                None,
            )
        );
    }

    #[test]
    fn secuencia_de_pasos_del_relanzamiento_y_errores() {
        let ok = ok_result("");
        let fail = failed_result(
            Some(128),
            "\n  fatal: invalid reference: hw/fix  \nsegunda\n",
        );
        let empty_fail = failed_result(Some(1), "  \n\t\n");
        let timeout = StepResult {
            code: None,
            stdout: String::new(),
            stderr: "detalle ignorado por timeout".to_string(),
            timed_out: true,
            cancelled: false,
        };

        assert_eq!(
            next_after(LaunchKind::Relaunch, LaunchStep::ResolvePath, &ok, true),
            (NextAction::Run(LaunchStep::PruneWorktree), None)
        );
        assert_eq!(
            next_after(LaunchKind::Relaunch, LaunchStep::ResolvePath, &fail, false),
            (NextAction::Run(LaunchStep::PruneWorktree), None)
        );

        assert_eq!(
            next_after(LaunchKind::Relaunch, LaunchStep::PruneWorktree, &ok, true),
            (NextAction::Run(LaunchStep::AddExistingWorktree), None)
        );
        assert_eq!(
            next_after(LaunchKind::Relaunch, LaunchStep::PruneWorktree, &fail, true),
            (NextAction::Run(LaunchStep::AddExistingWorktree), None)
        );
        assert_eq!(
            next_after(
                LaunchKind::Relaunch,
                LaunchStep::PruneWorktree,
                &timeout,
                false
            ),
            (NextAction::Run(LaunchStep::AddExistingWorktree), None)
        );

        assert_eq!(
            next_after(
                LaunchKind::Relaunch,
                LaunchStep::AddExistingWorktree,
                &ok,
                true
            ),
            (NextAction::Finish, None)
        );
        assert_eq!(
            next_after(
                LaunchKind::Relaunch,
                LaunchStep::AddExistingWorktree,
                &timeout,
                true
            ),
            (
                NextAction::Fail("No se pudo recrear el worktree: tiempo agotado".to_string()),
                None,
            )
        );
        assert_eq!(
            next_after(
                LaunchKind::Relaunch,
                LaunchStep::AddExistingWorktree,
                &fail,
                true
            ),
            (
                NextAction::Fail(
                    "No se pudo recrear el worktree: fatal: invalid reference: hw/fix".to_string(),
                ),
                None,
            )
        );
        assert_eq!(
            next_after(
                LaunchKind::Relaunch,
                LaunchStep::AddExistingWorktree,
                &empty_fail,
                false
            ),
            (
                NextAction::Fail("No se pudo recrear el worktree: error desconocido".to_string()),
                None,
            )
        );
    }

    #[test]
    fn split_base_divide_remoto_y_rama_y_rechaza_invalidos() {
        assert_eq!(
            split_base("origin/main"),
            Some(("origin".to_string(), "main".to_string()))
        );
        assert_eq!(
            split_base("upstream/release/v2"),
            Some(("upstream".to_string(), "release/v2".to_string()))
        );
        assert_eq!(split_base("main"), None);
        assert_eq!(split_base("/main"), None);
        assert_eq!(split_base("origin/"), None);
        assert_eq!(split_base("/"), None);
        assert_eq!(split_base(""), None);
    }

    #[test]
    fn fallback_path_agrega_rutas_homebrew_y_local_sin_duplicar() {
        assert_eq!(
            fallback_path(None),
            "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin"
        );
        assert_eq!(
            fallback_path(Some("")),
            "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin"
        );
        assert_eq!(
            fallback_path(Some("::")),
            "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin"
        );
        assert_eq!(
            fallback_path(Some("/usr/bin:/bin")),
            "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin"
        );
        assert_eq!(
            fallback_path(Some("/opt/homebrew/bin:/usr/bin:/usr/local/bin")),
            "/opt/homebrew/bin:/usr/bin:/usr/local/bin"
        );
        assert_eq!(
            fallback_path(Some("/usr/local/bin:/usr/bin:/usr/bin")),
            "/usr/local/bin:/usr/bin:/opt/homebrew/bin"
        );
    }

    #[test]
    fn login_path_from_usa_stdout_si_ok_y_no_vacio_si_no_fallback() {
        assert_eq!(
            login_path_from(&ok_result("  /custom/bin:/usr/bin \n"), Some("/bin")),
            "/custom/bin:/usr/bin"
        );
        assert_eq!(
            login_path_from(&ok_result("   \n"), Some("/usr/bin")),
            "/usr/bin:/opt/homebrew/bin:/usr/local/bin"
        );
        assert_eq!(
            login_path_from(&failed_result(Some(1), "error"), Some("/usr/bin")),
            "/usr/bin:/opt/homebrew/bin:/usr/local/bin"
        );
        assert_eq!(
            login_path_from(
                &StepResult {
                    timed_out: true,
                    ..ok_result("/custom/bin")
                },
                None,
            ),
            "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin"
        );
    }

    #[test]
    fn path_probe_command_elige_shell_en_orden_config_env_zsh() {
        let expected_args = vec![
            "-l".to_string(),
            "-c".to_string(),
            "printf %s \"$PATH\"".to_string(),
        ];

        assert_eq!(
            path_probe_command("/opt/homebrew/bin/fish", Some("/bin/bash")),
            ("/opt/homebrew/bin/fish".to_string(), expected_args.clone())
        );
        assert_eq!(
            path_probe_command("", Some("/bin/bash")),
            ("/bin/bash".to_string(), expected_args.clone())
        );
        assert_eq!(
            path_probe_command("   ", Some("/bin/bash")),
            ("/bin/bash".to_string(), expected_args.clone())
        );
        assert_eq!(
            path_probe_command("", Some("")),
            ("/bin/zsh".to_string(), expected_args.clone())
        );
        assert_eq!(
            path_probe_command("", None),
            ("/bin/zsh".to_string(), expected_args)
        );
    }

    #[test]
    fn git_env_incluye_path_y_desactiva_prompt() {
        assert_eq!(
            git_env("/opt/homebrew/bin:/usr/bin"),
            vec![
                ("PATH".to_string(), "/opt/homebrew/bin:/usr/bin".to_string()),
                ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
            ]
        );
    }

    #[test]
    fn choose_first_command_prioriza_pendiente() {
        assert_eq!(
            choose_first_command(Some("claude 'hola'".into()), Some("claude --resume".into())),
            Some("claude 'hola'".into())
        );
        assert_eq!(
            choose_first_command(None, Some("claude --resume".into())),
            Some("claude --resume".into())
        );
        assert_eq!(
            choose_first_command(Some("claude 'hola'".into()), None),
            Some("claude 'hola'".into())
        );
        assert_eq!(choose_first_command(None, None), None);
    }

    #[test]
    fn take_first_command_prioriza_pendiente_y_lo_consume_una_sola_vez() {
        let mut launches = Launches::default();
        let pane = PaneId(42);
        launches
            .pending_first
            .insert(pane, "claude --model opus 'arreglar'".into());

        assert_eq!(
            launches.take_first_command(pane, Some("claude --resume uuid".into())),
            Some("claude --model opus 'arreglar'".into())
        );
        assert_eq!(
            launches.take_first_command(pane, Some("claude --resume uuid".into())),
            Some("claude --resume uuid".into())
        );
        assert_eq!(launches.take_first_command(PaneId(99), None), None);
    }

    #[test]
    fn take_resuming_entrega_la_conversacion_solo_al_agente_que_se_retoma() {
        let mut launches = Launches::default();
        let pane = PaneId(7);
        let id = "550e8400-e29b-41d4-a716-446655440000";
        let info = ResumeInfo::new("claude", id, PathBuf::from("/tmp/a")).unwrap();
        launches.set_resuming(pane, info.clone());

        assert!(launches.is_resuming(pane, "claude", id));
        assert!(!launches.is_resuming(pane, "codex", id));
        assert!(!launches.is_resuming(PaneId(8), "claude", id));
        assert_eq!(launches.take_resuming(pane, "codex"), None);
        assert_eq!(launches.take_resuming(pane, "claude"), Some(info.clone()));
        assert_eq!(launches.take_resuming(pane, "claude"), None);

        launches.set_resuming(pane, info);
        launches.forget_resuming(pane);
        assert!(!launches.is_resuming(pane, "claude", id));
    }

    #[test]
    fn step_timeout_asigna_plazos_por_paso() {
        assert_eq!(
            step_timeout(LaunchStep::ResolvePath),
            Duration::from_secs(10)
        );
        assert_eq!(step_timeout(LaunchStep::Fetch), Duration::from_secs(60));
        assert_eq!(
            step_timeout(LaunchStep::ListBranches),
            Duration::from_secs(15)
        );
        assert_eq!(
            step_timeout(LaunchStep::AddWorktree),
            Duration::from_secs(120)
        );
        assert_eq!(
            step_timeout(LaunchStep::PruneWorktree),
            Duration::from_secs(60)
        );
        assert_eq!(
            step_timeout(LaunchStep::AddExistingWorktree),
            Duration::from_secs(120)
        );
    }

    #[test]
    fn should_open_task_view_solo_en_proyecto_activo_en_lista_o_misma_tarea() {
        let ws = WorkspaceId(1);
        let other_ws = WorkspaceId(2);
        let task = TaskId(10);
        let other_task = TaskId(11);

        assert!(should_open_task_view(
            Some((ws, WorkspaceView::List)),
            ws,
            task
        ));
        assert!(should_open_task_view(
            Some((ws, WorkspaceView::Task(task))),
            ws,
            task
        ));
        assert!(!should_open_task_view(
            Some((ws, WorkspaceView::Principal)),
            ws,
            task
        ));
        assert!(!should_open_task_view(
            Some((ws, WorkspaceView::Task(other_task))),
            ws,
            task
        ));
        assert!(!should_open_task_view(
            Some((other_ws, WorkspaceView::List)),
            ws,
            task
        ));
        assert!(!should_open_task_view(None, ws, task));
    }

    #[test]
    fn resolve_profile_mantiene_comando_identico_con_config_actual() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse(
            r#"
[tasks]
agent = "claude"
agent_args = "--model opus --effort xhigh"
"#,
        )
        .unwrap();

        let profile = resolve_profile(&cfg, &specs, None);
        assert_eq!(profile.agent, "claude");
        assert_eq!(profile.model, "opus");
        assert_eq!(profile.effort, "xhigh");
        assert_eq!(profile.args, "");

        let spec = specs.get("claude").unwrap();
        let instructions = git::task_instructions(true, None);
        let instructions = Some(instructions.as_str());
        let prompt = Some("Arreglar error");
        let comando_nuevo = spec.start_command(&LaunchArgs {
            model: &profile.model,
            effort: &profile.effort,
            extra: &profile.args,
            instructions,
            allow_task_commands: cfg.tasks.allow_task_commands,
            permissions: None,
            integration: None,
            prompt,
            hw: "",
        });
        let comando_anterior = spec.start_command(&LaunchArgs {
            extra: &cfg.tasks.agent_args,
            instructions,
            allow_task_commands: cfg.tasks.allow_task_commands,
            prompt,
            ..LaunchArgs::default()
        });
        assert_eq!(comando_nuevo, comando_anterior);
    }

    #[test]
    fn resolve_profile_deja_intactos_args_con_sintaxis_de_shell() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse(
            r#"
[tasks]
agent = "claude"
agent_args = "--model 'a b'"
"#,
        )
        .unwrap();

        let profile = resolve_profile(&cfg, &specs, None);
        assert_eq!(profile.agent, "claude");
        assert_eq!(profile.model, "");
        assert_eq!(profile.effort, "");
        assert_eq!(profile.args, "--model 'a b'");
    }

    #[test]
    fn resolve_profile_usa_perfil_de_rol_task() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse(
            r#"
[profiles.rapido]
agent = "codex"
model = "o4-mini"
effort = "low"
args = "--full-auto"

[roles]
task = "rapido"
"#,
        )
        .unwrap();

        let profile = resolve_profile(&cfg, &specs, None);
        assert_eq!(profile.agent, "codex");
        assert_eq!(profile.model, "o4-mini");
        assert_eq!(profile.effort, "low");
        assert_eq!(profile.args, "--full-auto");
    }

    #[test]
    fn resolve_profile_cae_al_predeterminado_si_rol_task_no_existe() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse(
            r#"
[tasks]
agent = "claude"
agent_args = "--model opus"

[roles]
task = "inexistente"
"#,
        )
        .unwrap();

        let profile = resolve_profile(&cfg, &specs, None);
        assert_eq!(profile.agent, "claude");
        assert_eq!(profile.model, "opus");
        assert_eq!(profile.effort, "");
        assert_eq!(profile.args, "");
    }

    #[test]
    fn resolve_profile_conserva_args_si_el_agente_no_tiene_spec() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse(
            r#"
[tasks]
agent = "agente-desconocido"
agent_args = "--model opus --effort high"
"#,
        )
        .unwrap();

        let profile = resolve_profile(&cfg, &specs, None);
        assert_eq!(profile.agent, "agente-desconocido");
        assert_eq!(profile.model, "");
        assert_eq!(profile.effort, "");
        assert_eq!(profile.args, "--model opus --effort high");
    }

    #[test]
    fn resolve_profile_usa_perfil_elegido_distinto_del_rol() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let cfg = Config::parse(
            r#"
[profiles.rapido]
agent = "codex"
model = "o4-mini"

[profiles.lento]
agent = "claude"
model = "opus"
effort = "high"

[roles]
task = "rapido"
"#,
        )
        .unwrap();

        let profile = resolve_profile(&cfg, &specs, Some("lento"));
        assert_eq!(profile.agent, "claude");
        assert_eq!(profile.model, "opus");
        assert_eq!(profile.effort, "high");
    }

    #[test]
    fn missing_profile_notice_avisa_solo_cuando_el_perfil_elegido_no_existe() {
        let cfg = Config::parse(
            r#"
[profiles.rapido]
agent = "codex"

[roles]
task = "rapido"
"#,
        )
        .unwrap();

        assert_eq!(missing_profile_notice(&cfg, None), None);
        assert_eq!(missing_profile_notice(&cfg, Some("rapido")), None);
        assert_eq!(missing_profile_notice(&cfg, Some("predeterminado")), None);
        assert_eq!(
            missing_profile_notice(&cfg, Some("borrado")),
            Some("El perfil «borrado» ya no existe: se usa «rapido»".to_string())
        );

        let sin_rol = Config::parse("").unwrap();
        assert_eq!(
            missing_profile_notice(&sin_rol, Some("borrado")),
            Some("El perfil «borrado» ya no existe: se usa «predeterminado»".to_string())
        );
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hw-perms-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn spec_with_permissions(file: &Path) -> LaunchSpec {
        LaunchSpec {
            command: "agy".into(),
            env: std::collections::BTreeMap::new(),
            integration: String::new(),
            args: Vec::new(),
            allow: Vec::new(),
            permissions: Some(hw_core::PermissionsSpec {
                file: file.to_string_lossy().into_owned(),
                allow: vec!["command(hw task pr)".into(), "command(hw task done)".into()],
                args: vec!["--settings".into(), "{permissions}".into()],
            }),
            instructions: Vec::new(),
            note: String::new(),
            model: Vec::new(),
            effort: Vec::new(),
            efforts: Vec::new(),
            warning: String::new(),
            prompt: vec!["-i".into(), "{prompt}".into()],
            resume: Vec::new(),
            refine: None,
            review: None,
        }
    }

    #[test]
    fn prepare_permissions_conserva_deny_y_no_modifica_ajustes_del_usuario() {
        let root = temp_dir("deny");
        let user_file = root.join("settings.json");
        let out_dir = root.join("integrations");
        let original = r#"{"permissions":{"deny":["command(rm -rf *)"],"allow":["command(git status)"]},"tema":"oscuro"}"#;
        std::fs::write(&user_file, original).unwrap();

        let spec = spec_with_permissions(&user_file);
        let written = prepare_permissions("agy", &spec, true, &out_dir).unwrap();
        assert_eq!(written, out_dir.join("agy-permisos.json"));

        let parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&written).unwrap()).unwrap();
        assert_eq!(
            parsed["permissions"]["deny"],
            serde_json::json!(["command(rm -rf *)"])
        );
        assert_eq!(
            parsed["permissions"]["allow"],
            serde_json::json!([
                "command(git status)",
                "command(hw task pr)",
                "command(hw task done)"
            ])
        );
        assert!(parsed.get("tema").is_none());
        assert_eq!(std::fs::read_to_string(&user_file).unwrap(), original);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_permissions_con_ajustes_ausentes_escribe_solo_allow() {
        let root = temp_dir("ausentes");
        let missing = root.join("no-existe.json");
        let out_dir = root.join("integrations");

        let spec = spec_with_permissions(&missing);
        let written = prepare_permissions("agy", &spec, true, &out_dir).unwrap();
        let parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&written).unwrap()).unwrap();
        assert_eq!(
            parsed,
            serde_json::json!({
                "permissions": {
                    "allow": ["command(hw task pr)", "command(hw task done)"]
                }
            })
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_permissions_con_ajustes_invalidos_devuelve_none_y_no_escribe() {
        let root = temp_dir("invalidos");
        let user_file = root.join("settings.json");
        let out_dir = root.join("integrations");
        std::fs::write(&user_file, "{ json roto").unwrap();

        let spec = spec_with_permissions(&user_file);
        assert_eq!(prepare_permissions("agy", &spec, true, &out_dir), None);
        assert!(!out_dir.join("agy-permisos.json").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_permissions_con_allow_false_o_sin_spec_devuelve_none() {
        let root = temp_dir("allow-false");
        let user_file = root.join("settings.json");
        let out_dir = root.join("integrations");
        let spec = spec_with_permissions(&user_file);

        assert_eq!(prepare_permissions("agy", &spec, false, &out_dir), None);
        assert!(!out_dir.exists());

        let sin_perms = LaunchSpec {
            permissions: None,
            ..spec
        };
        assert_eq!(prepare_permissions("agy", &sin_perms, true, &out_dir), None);
        assert!(!out_dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_permissions_no_reescribe_si_no_cambio_y_usa_modo_0600() {
        let root = temp_dir("idempotente");
        let user_file = root.join("settings.json");
        let out_dir = root.join("integrations");
        let spec = spec_with_permissions(&user_file);

        let first = prepare_permissions("agy", &spec, true, &out_dir).unwrap();
        let meta_before = std::fs::metadata(&first).unwrap();
        assert_eq!(meta_before.permissions().mode() & 0o777, 0o600);
        let mtime_before = meta_before.modified().unwrap();

        std::thread::sleep(Duration::from_millis(20));
        let second = prepare_permissions("agy", &spec, true, &out_dir).unwrap();
        assert_eq!(second, first);
        let mtime_after = std::fs::metadata(&second).unwrap().modified().unwrap();
        assert_eq!(mtime_after, mtime_before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_permissions_rechaza_nombres_de_agente_invalidos() {
        let root = temp_dir("nombre-raro");
        let user_file = root.join("settings.json");
        let out_dir = root.join("integrations");
        let spec = spec_with_permissions(&user_file);

        for malo in ["", "../escape", "a/b", "agy cli", "agy.1", "ñ"] {
            assert_eq!(prepare_permissions(malo, &spec, true, &out_dir), None);
        }
        assert!(!out_dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_integration_escribe_no_reescribe_si_es_igual_y_reescribe_si_cambio() {
        let root = temp_dir("integration");
        let out_dir = root.join("integrations");
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let opencode = specs.get("opencode").unwrap();
        let expected = hw_core::integration_source("opencode.js").unwrap();

        let first = prepare_integration(opencode, &out_dir).unwrap();
        assert_eq!(first, out_dir.join("opencode.js"));
        assert_eq!(std::fs::read_to_string(&first).unwrap(), expected);
        let meta_before = std::fs::metadata(&first).unwrap();
        assert_eq!(meta_before.permissions().mode() & 0o777, 0o600);
        let mtime_before = meta_before.modified().unwrap();

        std::thread::sleep(Duration::from_millis(20));
        let second = prepare_integration(opencode, &out_dir).unwrap();
        assert_eq!(second, first);
        let mtime_after = std::fs::metadata(&second).unwrap().modified().unwrap();
        assert_eq!(mtime_after, mtime_before);

        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&first, "contenido viejo").unwrap();
        let third = prepare_integration(opencode, &out_dir).unwrap();
        assert_eq!(third, first);
        assert_eq!(std::fs::read_to_string(&third).unwrap(), expected);
        assert_eq!(
            std::fs::metadata(&third).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let sin_integracion = LaunchSpec {
            integration: String::new(),
            ..opencode.clone()
        };
        assert_eq!(prepare_integration(&sin_integracion, &out_dir), None);

        let desconocida = LaunchSpec {
            integration: "no-existe.js".into(),
            ..opencode.clone()
        };
        assert_eq!(prepare_integration(&desconocida, &out_dir), None);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn la_tab_del_refinador_no_cuenta_como_agente_al_relanzar() {
        let mut session = hw_core::Session::new();
        session.add_workspace("/tmp/repo".into());
        let id = session.add_task("t".into(), String::new(), 1).unwrap();
        assert!(!has_agent_tabs(session.task(id).unwrap()));
        session.add_refine_tab(id, "/tmp/repo".into()).unwrap();
        assert!(!has_agent_tabs(session.task(id).unwrap()));
        session.add_task_tab(id, "/tmp/wt".into()).unwrap();
        assert!(has_agent_tabs(session.task(id).unwrap()));
    }

    #[test]
    fn launches_has_command_y_login_path_known_con_la_sonda() {
        let mut launches = Launches::default();
        assert!(!launches.login_path_known());
        assert!(!launches.has_command(10));

        launches.start_path_probe(10);
        launches
            .in_flight
            .insert(11, (TaskId(1), LaunchStep::Fetch));
        assert!(launches.has_command(10));
        assert!(launches.has_command(11));
        assert!(!launches.has_command(12));
        assert!(!launches.login_path_known());

        launches.waiting_path.push(TaskId(1));
        launches.waiting_path.push(TaskId(2));
        let waiting = launches.finish_path_probe(&ok_result("/custom/bin:/usr/bin\n"), None);

        assert_eq!(waiting, vec![TaskId(1), TaskId(2)]);
        assert!(!launches.has_command(10));
        assert!(launches.has_command(11));
        assert!(launches.login_path_known());
        assert_eq!(launches.effective_path(), "/custom/bin:/usr/bin");
        assert!(launches.waiting_path.is_empty());
    }

    #[test]
    fn finish_path_probe_fallida_o_vencida_deja_path_conocido_y_vacia_espera() {
        let mut failed = Launches::default();
        failed.start_path_probe(5);
        failed.waiting_path.push(TaskId(1));
        let waiting = failed.finish_path_probe(&failed_result(Some(1), "boom"), Some("/usr/bin"));
        assert_eq!(waiting, vec![TaskId(1)]);
        assert!(!failed.has_command(5));
        assert!(failed.login_path_known());
        assert_eq!(
            failed.effective_path(),
            "/usr/bin:/opt/homebrew/bin:/usr/local/bin"
        );
        assert!(failed.waiting_path.is_empty());

        let mut timed_out = Launches::default();
        timed_out.start_path_probe(6);
        timed_out.waiting_path.push(TaskId(2));
        let waiting = timed_out.finish_path_probe(
            &StepResult {
                timed_out: true,
                ..ok_result("")
            },
            None,
        );
        assert_eq!(waiting, vec![TaskId(2)]);
        assert!(!timed_out.has_command(6));
        assert!(timed_out.login_path_known());
        assert!(timed_out.waiting_path.is_empty());
    }
}
