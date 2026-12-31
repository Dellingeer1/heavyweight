use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use alacritty_terminal::term::TermMode;
use hw_core::ipc::Response;
use hw_core::paths::verify_dir;
use hw_core::project::VerifyCommand;
use hw_core::verify::{
    StepEnd, StepReport, TreeState, Verification, VerifyOutcome, VerifyStep, changed_message,
    clean_output, dirty_message, failure_message, log_file_name, parse_tree_state, tree_state_args,
};
use hw_core::{AgentState, PaneId, Task, TaskId};
use hw_term::CommandSpec;

use crate::App;
use crate::note_send::{agent_pane, paste_and_submit};
use crate::reviewer::AfterVerified;
use crate::task_close::error_detail;
use crate::task_launch::{StepResult, git_env};
use crate::task_modal::unix_now;
use crate::verify_gate::{Delivery, Failure, Gate, HeldKind, delivery};

const TREE_STATE_TIMEOUT: Duration = Duration::from_secs(15);
const REVIEWING_MESSAGE: &str = "La verificación pasó y otro agente está revisando el cambio. Termina tu turno: si encuentra algo importante, te llegará como un mensaje nuevo.";
const UNREPORTED_NOTICE: &str =
    "La verificación falló y el agente no lo sabe: pídele que repita hw task done";
const UNREPORTED_REVIEW_NOTICE: &str = "El revisor dejó comentarios importantes, pero el agente no avisa cuándo termina: envíaselos desde el visor";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VerifyCommandKind {
    Tree(TaskId),
    Step(TaskId),
    CheckTree(TaskId),
    Compare(TaskId),
}

impl VerifyCommandKind {
    fn task(self) -> TaskId {
        match self {
            Self::Tree(task) | Self::Step(task) | Self::CheckTree(task) | Self::Compare(task) => {
                task
            }
        }
    }

    fn is_run(self) -> bool {
        matches!(self, Self::Tree(_) | Self::Step(_))
    }
}

#[derive(Default)]
pub(crate) struct VerifyOps {
    pub runs: Verifications,
    commands: HashMap<u64, VerifyCommandKind>,
    manual: HashSet<TaskId>,
    trees: HashMap<TaskId, TreeState>,
    waiting_path: Vec<VerifyAction>,
}

impl VerifyOps {
    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.commands.contains_key(&id)
    }

    pub(crate) fn is_manual(&self, task: TaskId) -> bool {
        self.manual.contains(&task)
    }

    pub(crate) fn claim(&mut self, task: TaskId) {
        self.manual.remove(&task);
    }

    fn defer_for_path(&mut self, action: VerifyAction) {
        self.waiting_path.push(action);
    }

    fn take_waiting_path(&mut self) -> Vec<VerifyAction> {
        std::mem::take(&mut self.waiting_path)
    }

    fn drop_waiting_path(&mut self, task: TaskId) {
        self.waiting_path.retain(|action| action.task() != task);
    }

    fn is_checking_tree(&self, task: TaskId) -> bool {
        self.commands
            .values()
            .any(|kind| *kind == VerifyCommandKind::CheckTree(task))
    }

    fn is_comparing(&self, task: TaskId) -> bool {
        self.commands
            .values()
            .any(|kind| *kind == VerifyCommandKind::Compare(task))
    }

    fn take_run_commands(&mut self, task: TaskId) -> Vec<u64> {
        let mut ids = Vec::new();
        self.commands.retain(|&cmd_id, kind| {
            if kind.task() == task && kind.is_run() {
                ids.push(cmd_id);
                false
            } else {
                true
            }
        });
        ids
    }

    fn take_commands(&mut self, task: TaskId) -> Vec<u64> {
        let mut ids = Vec::new();
        self.commands.retain(|&cmd_id, kind| {
            if kind.task() == task {
                ids.push(cmd_id);
                false
            } else {
                true
            }
        });
        ids
    }
}

pub(crate) fn wait_for_agent(
    ops: &mut VerifyOps,
    gate: &mut Gate,
    client: u64,
    task: TaskId,
    now: Instant,
) {
    ops.claim(task);
    gate.wait(client, task, now);
}

fn tree_command_result(result: &StepResult) -> Result<TreeState, String> {
    if result.ok() {
        parse_tree_state(&result.stdout)
            .ok_or_else(|| "No se pudo leer el estado de git".to_string())
    } else {
        Err(error_detail(result).to_string())
    }
}

fn end_head(end: &VerifyEnd, tree: Option<&TreeState>) -> Option<String> {
    match end {
        VerifyEnd::Done { verification, .. } => verification.head.clone(),
        VerifyEnd::AlreadyPassed
        | VerifyEnd::Dirty
        | VerifyEnd::Changed
        | VerifyEnd::Unreadable(_) => tree.and_then(|t| t.head.clone()),
    }
}

fn clean_step_output(result: &StepResult) -> String {
    let raw = if result.stdout.is_empty() && !result.stderr.is_empty() {
        &result.stderr
    } else {
        &result.stdout
    };
    clean_output(raw)
}

fn task_verify_dir(task: TaskId) -> PathBuf {
    verify_dir().join(task.0.to_string())
}

pub(crate) fn verify_log_path(task: TaskId, index: usize, name: &str) -> PathBuf {
    task_verify_dir(task).join(log_file_name(index, name))
}

fn write_verify_log(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(content.as_bytes())?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

fn remove_verify_dir(dir: &Path) {
    if let Err(err) = std::fs::remove_dir_all(dir)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!(
            "no se pudo limpiar la carpeta de verificación {}: {err}",
            dir.display()
        );
    }
}

pub(crate) fn step_spec(
    command: &VerifyCommand,
    cwd: PathBuf,
    mut env: Vec<(String, String)>,
) -> CommandSpec {
    env.push(("CI".to_string(), "true".to_string()));
    env.push(("NO_COLOR".to_string(), "1".to_string()));
    CommandSpec {
        program: "/bin/sh".to_string(),
        args: vec!["-c".to_string(), format!("exec 2>&1\n{}", command.run)],
        cwd: Some(cwd),
        env,
        timeout: Some(Duration::from_secs(command.timeout)),
    }
}

fn approved_commands(commands: Option<&[VerifyCommand]>) -> Result<Vec<VerifyCommand>, String> {
    match commands {
        Some(commands) if !commands.is_empty() => Ok(commands.to_vec()),
        _ => Err("El proyecto no tiene comandos de verificación aprobados".to_string()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VerifyAction {
    ReadTree(TaskId),
    RunStep {
        task: TaskId,
        index: usize,
        command: VerifyCommand,
    },
    Finished {
        task: TaskId,
        end: VerifyEnd,
    },
}

impl VerifyAction {
    fn task(&self) -> TaskId {
        match self {
            Self::ReadTree(task) | Self::RunStep { task, .. } | Self::Finished { task, .. } => {
                *task
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VerifyEnd {
    AlreadyPassed,
    Dirty,
    Changed,
    Unreadable(String),
    Done {
        verification: Verification,
        outputs: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VerifyPhase {
    Checking,
    Queued {
        ahead: usize,
    },
    Running {
        index: usize,
        total: usize,
        name: String,
        started: Instant,
    },
}

pub(crate) struct VerifyRequest {
    pub task: TaskId,
    pub commands: Vec<VerifyCommand>,
    pub own_worktree: bool,
    pub previous: Option<Verification>,
}

enum Stage {
    Checking,
    Queued,
    Running { index: usize, started: Instant },
    Confirming { index: usize, started: Instant },
}

struct Job {
    request: VerifyRequest,
    head: Option<String>,
    stage: Stage,
    steps: Vec<VerifyStep>,
    outputs: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Verifications {
    jobs: Vec<Job>,
}

impl Verifications {
    pub(crate) fn request(&mut self, request: VerifyRequest) -> Vec<VerifyAction> {
        if request.commands.is_empty() || self.is_active(request.task) {
            return Vec::new();
        }
        let task = request.task;
        self.jobs.push(Job {
            request,
            head: None,
            stage: Stage::Checking,
            steps: Vec::new(),
            outputs: Vec::new(),
        });
        vec![VerifyAction::ReadTree(task)]
    }

    pub(crate) fn tree_read(
        &mut self,
        task: TaskId,
        tree: Result<TreeState, String>,
        now: Instant,
        finished: u64,
        max: usize,
    ) -> Vec<VerifyAction> {
        let Some(pos) = self.jobs.iter().position(|job| {
            job.request.task == task
                && matches!(job.stage, Stage::Checking | Stage::Confirming { .. })
        }) else {
            return Vec::new();
        };

        let mut job = self.jobs.remove(pos);
        if matches!(job.stage, Stage::Confirming { .. }) {
            let changed = match tree {
                Ok(state) => {
                    state.head != job.head
                        || state.edited
                        || (state.dirty && all_passed(&job.steps))
                }
                Err(_) => false,
            };
            let end = if changed {
                VerifyEnd::Changed
            } else {
                finish_done(job, finished)
            };
            let mut actions = vec![VerifyAction::Finished { task, end }];
            actions.extend(self.start_queued(now, max));
            return actions;
        }

        let head = match tree {
            Err(err) => {
                if job.request.own_worktree {
                    return vec![VerifyAction::Finished {
                        task,
                        end: VerifyEnd::Unreadable(err),
                    }];
                }
                None
            }
            Ok(state) => {
                if job.request.own_worktree && state.dirty {
                    return vec![VerifyAction::Finished {
                        task,
                        end: VerifyEnd::Dirty,
                    }];
                }
                if job
                    .request
                    .previous
                    .as_ref()
                    .is_some_and(|prev| prev.covers(&state))
                {
                    return vec![VerifyAction::Finished {
                        task,
                        end: VerifyEnd::AlreadyPassed,
                    }];
                }
                if state.dirty { None } else { state.head }
            }
        };

        job.head = head;
        job.stage = Stage::Queued;
        self.jobs.push(job);
        self.start_queued(now, max)
    }

    #[cfg(test)]
    pub(crate) fn step_done(
        &mut self,
        task: TaskId,
        result: StepResult,
        now: Instant,
        finished: u64,
        max: usize,
    ) -> Vec<VerifyAction> {
        let output = clean_step_output(&result);
        self.step_done_with_output(task, &result, output, now, finished, max)
    }

    pub(crate) fn step_done_with_output(
        &mut self,
        task: TaskId,
        result: &StepResult,
        output: String,
        now: Instant,
        finished: u64,
        max: usize,
    ) -> Vec<VerifyAction> {
        let Some(pos) = self
            .jobs
            .iter()
            .position(|job| job.request.task == task && matches!(job.stage, Stage::Running { .. }))
        else {
            return Vec::new();
        };

        let Stage::Running { index, started } = self.jobs[pos].stage else {
            return Vec::new();
        };

        let end = if result.timed_out {
            StepEnd::TimedOut
        } else if result.code == Some(0) {
            StepEnd::Passed
        } else {
            StepEnd::Failed
        };
        let step = VerifyStep {
            name: self.jobs[pos].request.commands[index].name.clone(),
            run: Some(self.jobs[pos].request.commands[index].run.clone()),
            end,
            code: result.code,
            secs: now.saturating_duration_since(started).as_secs(),
        };
        self.jobs[pos].steps.push(step);
        self.jobs[pos].outputs.push(output);

        let next = index + 1;
        if next < self.jobs[pos].request.commands.len() {
            self.jobs[pos].stage = Stage::Running {
                index: next,
                started: now,
            };
            return vec![VerifyAction::RunStep {
                task,
                index: next,
                command: self.jobs[pos].request.commands[next].clone(),
            }];
        }

        if self.jobs[pos].request.own_worktree {
            self.jobs[pos].stage = Stage::Confirming { index, started };
            return vec![VerifyAction::ReadTree(task)];
        }

        let job = self.jobs.remove(pos);
        let mut actions = vec![VerifyAction::Finished {
            task,
            end: finish_done(job, finished),
        }];
        actions.extend(self.start_queued(now, max));
        actions
    }

    pub(crate) fn abort(
        &mut self,
        task: TaskId,
        reason: String,
        now: Instant,
        max: usize,
    ) -> Vec<VerifyAction> {
        let Some(pos) = self.jobs.iter().position(|job| job.request.task == task) else {
            return Vec::new();
        };
        self.jobs.remove(pos);
        let mut actions = vec![VerifyAction::Finished {
            task,
            end: VerifyEnd::Unreadable(reason),
        }];
        actions.extend(self.start_queued(now, max));
        actions
    }

    pub(crate) fn cancel(&mut self, task: TaskId, now: Instant, max: usize) -> Vec<VerifyAction> {
        let Some(pos) = self.jobs.iter().position(|job| job.request.task == task) else {
            return Vec::new();
        };
        self.jobs.remove(pos);
        self.start_queued(now, max)
    }

    fn start_queued(&mut self, now: Instant, max: usize) -> Vec<VerifyAction> {
        let limit = max.max(1);
        let mut running = self
            .jobs
            .iter()
            .filter(|job| matches!(job.stage, Stage::Running { .. } | Stage::Confirming { .. }))
            .count();
        let mut actions = Vec::new();

        for job in &mut self.jobs {
            if running >= limit {
                break;
            }
            if !matches!(job.stage, Stage::Queued) {
                continue;
            }
            job.stage = Stage::Running {
                index: 0,
                started: now,
            };
            running += 1;
            actions.push(VerifyAction::RunStep {
                task: job.request.task,
                index: 0,
                command: job.request.commands[0].clone(),
            });
        }

        actions
    }

    pub(crate) fn phase(&self, task: TaskId) -> Option<VerifyPhase> {
        let mut ahead = 0;
        for job in &self.jobs {
            if job.request.task == task {
                return Some(match job.stage {
                    Stage::Checking => VerifyPhase::Checking,
                    Stage::Queued => VerifyPhase::Queued { ahead },
                    Stage::Running { index, started } | Stage::Confirming { index, started } => {
                        VerifyPhase::Running {
                            index,
                            total: job.request.commands.len(),
                            name: job.request.commands[index].name.clone(),
                            started,
                        }
                    }
                });
            }
            if matches!(job.stage, Stage::Queued) {
                ahead += 1;
            }
        }
        None
    }

    pub(crate) fn is_active(&self, task: TaskId) -> bool {
        self.jobs.iter().any(|job| job.request.task == task)
    }
}

fn all_passed(steps: &[VerifyStep]) -> bool {
    steps.iter().all(|step| step.end == StepEnd::Passed)
}

fn finish_done(job: Job, finished: u64) -> VerifyEnd {
    let outcome = if all_passed(&job.steps) {
        VerifyOutcome::Passed
    } else {
        VerifyOutcome::Failed
    };
    VerifyEnd::Done {
        verification: Verification {
            outcome,
            head: job.head,
            finished,
            steps: job.steps,
        },
        outputs: job.outputs,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct VerifyResolution {
    ready: bool,
    failures: u32,
    message: Option<String>,
}

pub(crate) fn phase_progress(phase: Option<&VerifyPhase>) -> String {
    match phase {
        Some(VerifyPhase::Queued { .. }) => "en cola".to_string(),
        Some(VerifyPhase::Checking) | None => "preparando".to_string(),
        Some(VerifyPhase::Running {
            index, total, name, ..
        }) => format!("{} de {}, {name}", index + 1, total),
    }
}

fn resolve_verify_end(
    task: TaskId,
    end: &VerifyEnd,
    failures: u32,
    max_attempts: u32,
) -> VerifyResolution {
    match end {
        VerifyEnd::AlreadyPassed => VerifyResolution {
            ready: true,
            failures: 0,
            message: None,
        },
        VerifyEnd::Done {
            verification,
            outputs,
        } => {
            if verification.outcome == VerifyOutcome::Passed {
                VerifyResolution {
                    ready: true,
                    failures: 0,
                    message: None,
                }
            } else {
                let limit = max_attempts.max(1);
                let next_failures = failures.saturating_add(1).min(limit);
                let logs: Vec<PathBuf> = verification
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(i, step)| verify_log_path(task, i, &step.name))
                    .collect();
                let reports: Vec<StepReport<'_>> = verification
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(i, step)| StepReport {
                        step,
                        output: outputs.get(i).map(String::as_str).unwrap_or(""),
                        log: &logs[i],
                    })
                    .collect();
                let message =
                    failure_message(verification.head.as_deref(), &reports, next_failures, limit);
                VerifyResolution {
                    ready: next_failures >= limit,
                    failures: next_failures,
                    message: Some(message),
                }
            }
        }
        VerifyEnd::Dirty => VerifyResolution {
            ready: false,
            failures,
            message: Some(dirty_message().to_string()),
        },
        VerifyEnd::Changed => VerifyResolution {
            ready: false,
            failures,
            message: Some(changed_message().to_string()),
        },
        VerifyEnd::Unreadable(reason) => VerifyResolution {
            ready: false,
            failures,
            message: Some(reason.clone()),
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeldDelivery {
    Write(PaneId),
    Draft,
    Unreported,
    Keep,
    Drop,
}

pub(crate) fn held_delivery(
    step: Delivery,
    has_foreground: bool,
    bracketed_paste: bool,
    draft: bool,
) -> HeldDelivery {
    match step {
        Delivery::Write(pane) if has_foreground && bracketed_paste => {
            if draft {
                HeldDelivery::Draft
            } else {
                HeldDelivery::Write(pane)
            }
        }
        Delivery::Write(_) | Delivery::Later => HeldDelivery::Keep,
        Delivery::Unreported => HeldDelivery::Unreported,
        Delivery::Lost => HeldDelivery::Drop,
    }
}

fn draft_notice(review: bool) -> &'static str {
    if review {
        "El revisor dejó comentarios importantes y el agente no los recibió: hay un mensaje sin enviar en su terminal"
    } else {
        "La verificación falló y el agente no lo sabe: hay un mensaje sin enviar en su terminal"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailureHold {
    None,
    Terminal,
    NextDone,
}

fn failure_hold(
    ready: bool,
    has_waiters: bool,
    agent: Option<(PaneId, AgentState, bool)>,
) -> FailureHold {
    if ready {
        if has_waiters {
            FailureHold::None
        } else {
            FailureHold::NextDone
        }
    } else if !has_waiters || matches!(delivery(agent), Delivery::Write(_)) {
        FailureHold::Terminal
    } else {
        FailureHold::None
    }
}

fn reusable_previous(
    previous: Option<&Verification>,
    commands: &[VerifyCommand],
) -> Option<Verification> {
    let prev = previous?;
    prev.steps
        .iter()
        .map(|step| (step.name.as_str(), step.run.as_deref()))
        .eq(commands
            .iter()
            .map(|command| (command.name.as_str(), Some(command.run.as_str()))))
        .then(|| prev.clone())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ManualEnd {
    Save(Verification),
    Notice(String),
    Ignore,
}

fn resolve_manual_end(end: VerifyEnd) -> ManualEnd {
    match end {
        VerifyEnd::Done { verification, .. } => ManualEnd::Save(verification),
        VerifyEnd::Dirty => ManualEnd::Notice("No se verificó: hay cambios sin commit".to_string()),
        VerifyEnd::Changed => ManualEnd::Notice(
            "El resultado no sirve: el código cambió mientras se verificaba".to_string(),
        ),
        VerifyEnd::Unreadable(reason) => ManualEnd::Notice(reason),
        VerifyEnd::AlreadyPassed => ManualEnd::Ignore,
    }
}

fn save_manual_verification(task: &mut Task, gate: &mut Gate, verification: Verification) {
    if verification.outcome == VerifyOutcome::Passed {
        task.clear_verify_failures();
        gate.take_failure(task.id);
    }
    task.verification = Some(verification);
}

fn verification_log_to_open(
    task: TaskId,
    steps: &[VerifyStep],
    step: Option<usize>,
) -> Option<PathBuf> {
    let index = match step {
        Some(index) => (index < steps.len()).then_some(index)?,
        None => {
            if steps.is_empty() {
                return None;
            }
            steps
                .iter()
                .position(|s| s.end != StepEnd::Passed)
                .unwrap_or(steps.len() - 1)
        }
    };
    Some(verify_log_path(task, index, &steps[index].name))
}

impl App {
    pub(crate) fn task_agent_pane(&self, id: TaskId) -> Option<(PaneId, AgentState, bool)> {
        let task = self.session.task(id).filter(|t| !t.is_closed())?;
        agent_pane(task, |p| {
            self.panes
                .get(&p)
                .and_then(|pu| pu.agent.as_ref())
                .map(|a| (a.state, a.reported))
        })
    }

    pub(crate) fn pane_delivery_flags(&self, pane: PaneId) -> (bool, bool, bool) {
        self.panes
            .get(&pane)
            .map(|pu| {
                (
                    pu.handle.has_foreground_process(),
                    pu.handle
                        .term
                        .lock()
                        .mode()
                        .contains(TermMode::BRACKETED_PASTE),
                    pu.draft,
                )
            })
            .unwrap_or((false, false, false))
    }

    pub(crate) fn deliver_held(&mut self, task: TaskId) {
        if !self.verify_gate.holds(task) {
            return;
        }
        let step = delivery(self.task_agent_pane(task));
        let (has_foreground, bracketed, draft) = match step {
            Delivery::Write(pane) => self.pane_delivery_flags(pane),
            Delivery::Later | Delivery::Unreported | Delivery::Lost => (false, false, false),
        };
        match held_delivery(step, has_foreground, bracketed, draft) {
            HeldDelivery::Write(pane) => match self.verify_gate.take_held(task) {
                Some(HeldKind::Failure(failure)) => {
                    self.scroll_to_bottom(pane);
                    self.reactor.write(pane, paste_and_submit(&failure.message));
                    self.verify_gate.mark_written(task);
                }
                Some(HeldKind::Review) => {
                    self.write_review_comments(task, pane);
                }
                None => {}
            },
            HeldDelivery::Draft => {
                if self.verify_gate.notify_once(task) {
                    self.toast(draft_notice(self.verify_gate.holds_review(task)));
                }
            }
            HeldDelivery::Unreported => {
                if self.verify_gate.holds_review(task) {
                    self.verify_gate.take_held(task);
                    self.release_review(task);
                    self.toast(UNREPORTED_REVIEW_NOTICE);
                } else if self.verify_gate.ask_to_repeat(task) {
                    self.toast(UNREPORTED_NOTICE);
                }
            }
            HeldDelivery::Keep => {}
            HeldDelivery::Drop => {
                if matches!(self.verify_gate.take_held(task), Some(HeldKind::Review)) {
                    self.release_review(task);
                }
            }
        }
    }

    pub(crate) fn tree_state_spec(&self, cwd: PathBuf) -> CommandSpec {
        CommandSpec {
            program: "git".to_string(),
            args: tree_state_args(),
            cwd: Some(cwd),
            env: git_env(&self.launches.effective_path()),
            timeout: Some(TREE_STATE_TIMEOUT),
        }
    }

    pub(crate) fn tree_state(&self, id: TaskId) -> Option<&TreeState> {
        self.verify.trees.get(&id)
    }

    pub(crate) fn remember_tree(&mut self, id: TaskId, state: TreeState) {
        self.verify.trees.insert(id, state);
    }

    pub(crate) fn refresh_task_tree(&mut self, id: TaskId) {
        if self.verify.is_checking_tree(id) {
            return;
        }
        let has_result = self.session.task(id).is_some_and(|task| {
            !task.is_closed() && (task.verification.is_some() || task.review.is_some())
        });
        if !has_result {
            return;
        }
        let Ok(cwd) = self.task_active_workdir(id) else {
            if self.verify.trees.remove(&id).is_some() {
                self.needs_redraw = true;
            }
            return;
        };
        let cmd_id = self.next_command_id();
        self.verify
            .commands
            .insert(cmd_id, VerifyCommandKind::CheckTree(id));
        let spec = self.tree_state_spec(cwd);
        self.reactor.run_command(cmd_id, spec);
    }

    pub(crate) fn refresh_open_task_tree(&mut self) {
        if let Some(id) = self.empty_task_view() {
            self.refresh_task_tree(id);
        }
    }

    pub(crate) fn compare_failure(&mut self, id: TaskId) -> Result<(), String> {
        if self.verify.is_comparing(id) {
            return Ok(());
        }
        let cwd = self.task_active_workdir(id).map_err(str::to_string)?;
        let cmd_id = self.next_command_id();
        self.verify
            .commands
            .insert(cmd_id, VerifyCommandKind::Compare(id));
        let spec = self.tree_state_spec(cwd);
        self.reactor.run_command(cmd_id, spec);
        Ok(())
    }

    pub(crate) fn start_verification(&mut self, id: TaskId) -> Result<(), String> {
        self.start_verification_job(id, false)
    }

    fn start_verification_job(&mut self, id: TaskId, manual: bool) -> Result<(), String> {
        if self.verify.runs.is_active(id) {
            return Ok(());
        }
        let Some(root) = self.task_project_root(id) else {
            return Err("La tarea ya no existe".to_string());
        };
        let commands = approved_commands(self.projects.commands(&root))?;
        let _workdir = self.task_active_workdir(id).map_err(str::to_string)?;
        let Some(task) = self.session.task(id) else {
            return Err("La tarea ya no existe".to_string());
        };
        let previous = if manual {
            None
        } else {
            reusable_previous(task.verification.as_ref(), &commands)
        };
        let request = VerifyRequest {
            task: id,
            commands,
            own_worktree: task.worktree.is_some(),
            previous,
        };
        let actions = self.verify.runs.request(request);
        if !actions.is_empty() {
            if manual {
                self.verify.manual.insert(id);
            }
            self.needs_redraw = true;
        }
        self.run_verify_actions(actions);
        Ok(())
    }

    pub(crate) fn rerun_verification(&mut self, id: TaskId) {
        if self.verify.runs.is_active(id) {
            return;
        }
        if let Err(err) = self.start_verification_job(id, true) {
            self.toast(err);
        }
    }

    pub(crate) fn skip_verification(&mut self, id: TaskId) {
        if self.session.task(id).is_none() {
            return;
        }
        self.stop_verification(id);
        self.cancel_review(id);
        let now = unix_now();
        if let Some(task) = self.session.task_mut(id) {
            task.verification = Some(Verification {
                outcome: VerifyOutcome::Skipped,
                head: None,
                finished: now,
                steps: Vec::new(),
            });
            task.verify_failures = 0;
            task.mark_ready(None, now);
        }
        for client in self.verify_gate.forget(id) {
            self.reactor.ipc_reply(client, Response::ok());
        }
        self.check_task_waiters();
        self.schedule_save();
        self.needs_redraw = true;
    }

    pub(crate) fn open_verification_log(&mut self, id: TaskId, step: Option<usize>) {
        let Some(path) = self
            .session
            .task(id)
            .and_then(|task| task.verification.as_ref())
            .and_then(|v| verification_log_to_open(id, &v.steps, step))
        else {
            return;
        };
        if path.is_file() {
            crate::macos::open_path(&path);
        } else {
            self.toast("El registro ya no está");
        }
    }

    pub(crate) fn login_path_ready(&mut self) {
        let actions = self.verify.take_waiting_path();
        if !actions.is_empty() {
            self.run_verify_actions(actions);
        }
        self.resume_waiting_reviews();
        self.run_next_pr_status();
        self.resume_editor();
        self.resume_search();
    }

    pub(crate) fn run_verify_actions(&mut self, actions: Vec<VerifyAction>) {
        for action in actions {
            match action {
                VerifyAction::ReadTree(task) => match self.task_active_workdir(task) {
                    Ok(cwd) => {
                        let cmd_id = self.next_command_id();
                        self.verify
                            .commands
                            .insert(cmd_id, VerifyCommandKind::Tree(task));
                        let spec = self.tree_state_spec(cwd);
                        self.reactor.run_command(cmd_id, spec);
                    }
                    Err(err) => {
                        let next = self.verify.runs.tree_read(
                            task,
                            Err(err.to_string()),
                            Instant::now(),
                            unix_now(),
                            self.config.tasks.verify_parallel,
                        );
                        self.needs_redraw = true;
                        self.run_verify_actions(next);
                    }
                },
                VerifyAction::RunStep {
                    task,
                    index,
                    command,
                } => {
                    if !self.ensure_login_path() {
                        self.verify.defer_for_path(VerifyAction::RunStep {
                            task,
                            index,
                            command,
                        });
                        continue;
                    }
                    match self.task_active_workdir(task) {
                        Ok(cwd) => {
                            if index == 0 {
                                remove_verify_dir(&task_verify_dir(task));
                            }
                            let cmd_id = self.next_command_id();
                            self.verify
                                .commands
                                .insert(cmd_id, VerifyCommandKind::Step(task));
                            let spec =
                                step_spec(&command, cwd, git_env(&self.launches.effective_path()));
                            self.reactor.run_command_tail(cmd_id, spec);
                        }
                        Err(err) => {
                            let next = self.verify.runs.abort(
                                task,
                                err.to_string(),
                                Instant::now(),
                                self.config.tasks.verify_parallel,
                            );
                            self.needs_redraw = true;
                            self.run_verify_actions(next);
                        }
                    }
                }
                VerifyAction::Finished { task, end } => self.verification_ended(task, end),
            }
        }
    }

    pub(crate) fn verify_command_done(&mut self, command_id: u64, result: StepResult) {
        let Some(kind) = self.verify.commands.remove(&command_id) else {
            return;
        };
        if result.cancelled {
            return;
        }
        let now = Instant::now();
        let finished = unix_now();
        let max = self.config.tasks.verify_parallel;
        let actions = match kind {
            VerifyCommandKind::Tree(task) => {
                let prev_phase = self.verify.runs.phase(task);
                let tree = tree_command_result(&result);
                if let Ok(state) = &tree {
                    self.verify.trees.insert(task, state.clone());
                }
                let actions = self.verify.runs.tree_read(task, tree, now, finished, max);
                if !actions.is_empty() || self.verify.runs.phase(task) != prev_phase {
                    self.needs_redraw = true;
                }
                actions
            }
            VerifyCommandKind::Compare(task) => {
                let tree = tree_command_result(&result);
                if let Ok(state) = &tree {
                    self.verify.trees.insert(task, state.clone());
                }
                self.failure_compared(task, tree);
                Vec::new()
            }
            VerifyCommandKind::Step(task) => {
                let prev_phase = self.verify.runs.phase(task);
                let clean = clean_step_output(&result);
                if let Some(VerifyPhase::Running { index, name, .. }) = &prev_phase {
                    let path = verify_log_path(task, *index, name);
                    if let Err(err) = write_verify_log(&path, &clean) {
                        log::warn!(
                            "no se pudo guardar el registro de verificación en {}: {err}",
                            path.display()
                        );
                    }
                }
                let actions = self
                    .verify
                    .runs
                    .step_done_with_output(task, &result, clean, now, finished, max);
                if !actions.is_empty() || self.verify.runs.phase(task) != prev_phase {
                    self.needs_redraw = true;
                }
                actions
            }
            VerifyCommandKind::CheckTree(task) => {
                if self.session.task(task).is_none_or(|t| t.is_closed()) {
                    return;
                }
                let next = result
                    .ok()
                    .then(|| parse_tree_state(&result.stdout))
                    .flatten();
                if self.verify.trees.get(&task) != next.as_ref() {
                    match next {
                        Some(state) => {
                            self.verify.trees.insert(task, state);
                        }
                        None => {
                            self.verify.trees.remove(&task);
                        }
                    }
                    self.needs_redraw = true;
                }
                Vec::new()
            }
        };
        self.run_verify_actions(actions);
    }

    fn stop_verification(&mut self, id: TaskId) {
        let was_active = self.verify.runs.is_active(id);
        self.verify.manual.remove(&id);
        self.verify.drop_waiting_path(id);
        for cmd_id in self.verify.take_run_commands(id) {
            self.reactor.cancel_command(cmd_id);
        }
        let actions =
            self.verify
                .runs
                .cancel(id, Instant::now(), self.config.tasks.verify_parallel);
        if was_active || !actions.is_empty() {
            self.needs_redraw = true;
        }
        self.run_verify_actions(actions);
    }

    pub(crate) fn cancel_verification(&mut self, id: TaskId) {
        self.stop_verification(id);
        for client in self.verify_gate.take_clients(id).clients {
            self.reactor.ipc_reply(
                client,
                Response::error("La verificación se canceló. Vuelve a ejecutar hw task done."),
            );
        }
    }

    pub(crate) fn forget_verification(&mut self, id: TaskId) {
        self.stop_verification(id);
        for cmd_id in self.verify.take_commands(id) {
            self.reactor.cancel_command(cmd_id);
        }
        self.verify.trees.remove(&id);
        for client in self.verify_gate.forget(id) {
            self.reactor
                .ipc_reply(client, Response::error("la tarea ya no está en curso"));
        }
        remove_verify_dir(&task_verify_dir(id));
        self.forget_review(id);
    }

    pub(crate) fn verification_ended(&mut self, id: TaskId, end: VerifyEnd) {
        let manual = self.verify.manual.remove(&id);
        let Some(failures) = self.session.task(id).map(|task| task.verify_failures) else {
            for client in self.verify_gate.take_clients(id).clients {
                self.reactor
                    .ipc_reply(client, Response::error("La tarea ya no existe"));
            }
            self.check_task_waiters();
            self.needs_redraw = true;
            return;
        };
        if manual {
            match resolve_manual_end(end) {
                ManualEnd::Save(verification) => {
                    if let Some(task) = self.session.task_mut(id) {
                        save_manual_verification(task, &mut self.verify_gate, verification);
                        self.schedule_save();
                    }
                }
                ManualEnd::Notice(msg) => self.toast(msg),
                ManualEnd::Ignore => {}
            }
            self.check_task_waiters();
            self.needs_redraw = true;
            return;
        }
        let taken = self.verify_gate.take_clients(id);
        let max_attempts = self.config.tasks.verify_attempts as u32;
        let resolution = resolve_verify_end(id, &end, failures, max_attempts);
        let head = end_head(&end, self.verify.trees.get(&id));

        let mut save = false;
        if let Some(task) = self.session.task_mut(id) {
            if let VerifyEnd::Done { verification, .. } = end {
                task.verification = Some(verification);
                save = true;
            }
            if task.verify_failures != resolution.failures {
                task.verify_failures = resolution.failures;
                save = true;
            }
        }

        if resolution.ready && resolution.message.is_none() {
            match self.review_after_verified(id, taken.waiting) {
                AfterVerified::Ready => {
                    if let Some(task) = self.session.task_mut(id) {
                        task.mark_ready(None, unix_now());
                        save = true;
                    }
                    for client in taken.clients {
                        self.reactor.ipc_reply(client, Response::ok());
                    }
                }
                AfterVerified::Reviewing => {
                    for client in taken.clients {
                        self.reactor
                            .ipc_reply(client, Response::ok_with(REVIEWING_MESSAGE));
                    }
                }
                AfterVerified::Comments(message) => {
                    for client in taken.clients {
                        self.reactor
                            .ipc_reply(client, Response::error(message.clone()));
                    }
                }
            }
        } else {
            self.cancel_review(id);
            if resolution.ready
                && let Some(task) = self.session.task_mut(id)
            {
                task.mark_ready(None, unix_now());
                save = true;
            }
            match resolution.message {
                None => {
                    for client in taken.clients {
                        self.reactor.ipc_reply(client, Response::ok());
                    }
                }
                Some(message) => {
                    for client in taken.clients {
                        self.reactor
                            .ipc_reply(client, Response::error(message.clone()));
                    }
                    let agent = (!resolution.ready && taken.waiting)
                        .then(|| self.task_agent_pane(id))
                        .flatten();
                    let failure = Failure { message, head };
                    match failure_hold(resolution.ready, taken.waiting, agent) {
                        FailureHold::Terminal => {
                            self.verify_gate.hold(id, failure);
                            self.deliver_held(id);
                        }
                        FailureHold::NextDone => {
                            self.verify_gate.keep_last(id, failure);
                        }
                        FailureHold::None => {}
                    }
                }
            }
        }
        if save {
            self.schedule_save();
        }
        self.check_task_waiters();
        self.needs_redraw = true;
        self.deliver_ci(id);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn step_result(code: Option<i32>, stdout: &str, timed_out: bool) -> StepResult {
        StepResult {
            code,
            stdout: stdout.into(),
            stderr: String::new(),
            timed_out,
            cancelled: false,
        }
    }

    fn cmd(name: &str, run: &str) -> VerifyCommand {
        VerifyCommand::new(name, run, 60).unwrap()
    }

    fn req(task: u64, own_worktree: bool, previous: Option<Verification>) -> VerifyRequest {
        VerifyRequest {
            task: TaskId(task),
            commands: vec![cmd("Tests", "cargo test"), cmd("Lint", "cargo clippy")],
            own_worktree,
            previous,
        }
    }

    fn clean_tree(head: &str) -> TreeState {
        TreeState {
            head: Some(head.into()),
            dirty: false,
            edited: false,
        }
    }

    fn dirty_tree(head: &str) -> TreeState {
        TreeState {
            head: Some(head.into()),
            dirty: true,
            edited: false,
        }
    }

    fn edited_tree(head: &str) -> TreeState {
        TreeState {
            edited: true,
            ..dirty_tree(head)
        }
    }

    #[test]
    fn request_sin_comandos_no_hace_nada() {
        let mut v = Verifications::default();
        let actions = v.request(VerifyRequest {
            task: TaskId(1),
            commands: Vec::new(),
            own_worktree: true,
            previous: None,
        });
        assert!(actions.is_empty());
        assert!(!v.is_active(TaskId(1)));
        assert_eq!(v.phase(TaskId(1)), None);
    }

    #[test]
    fn request_duplicado_no_hace_nada() {
        let mut v = Verifications::default();
        assert_eq!(
            v.request(req(1, true, None)),
            vec![VerifyAction::ReadTree(TaskId(1))]
        );
        assert!(v.request(req(1, true, None)).is_empty());
        assert!(v.is_active(TaskId(1)));
        assert_eq!(v.phase(TaskId(1)), Some(VerifyPhase::Checking));
        assert_eq!(v.jobs.len(), 1);
    }

    #[test]
    fn tree_read_err_con_own_worktree_termina_unreadable() {
        let mut v = Verifications::default();
        v.request(req(1, true, None));
        let now = Instant::now();

        let actions = v.tree_read(TaskId(1), Err("sin git".into()), now, 0, 1);
        assert_eq!(
            actions,
            vec![VerifyAction::Finished {
                task: TaskId(1),
                end: VerifyEnd::Unreadable("sin git".into()),
            }]
        );
        assert!(!v.is_active(TaskId(1)));
        assert_eq!(v.phase(TaskId(1)), None);
    }

    #[test]
    fn tree_read_err_sin_own_worktree_sigue_con_head_none() {
        let mut v = Verifications::default();
        v.request(req(1, false, None));
        let now = Instant::now();

        let actions = v.tree_read(TaskId(1), Err("no es repo".into()), now, 0, 1);
        assert_eq!(
            actions,
            vec![VerifyAction::RunStep {
                task: TaskId(1),
                index: 0,
                command: cmd("Tests", "cargo test"),
            }]
        );
        assert!(v.is_active(TaskId(1)));
        assert_eq!(v.jobs[0].head, None);
        assert_eq!(
            v.phase(TaskId(1)),
            Some(VerifyPhase::Running {
                index: 0,
                total: 2,
                name: "Tests".into(),
                started: now,
            })
        );
    }

    #[test]
    fn tree_read_dirty_con_own_worktree_termina_dirty() {
        let mut v = Verifications::default();
        v.request(req(1, true, None));
        let now = Instant::now();

        let actions = v.tree_read(TaskId(1), Ok(dirty_tree("abc")), now, 0, 1);
        assert_eq!(
            actions,
            vec![VerifyAction::Finished {
                task: TaskId(1),
                end: VerifyEnd::Dirty,
            }]
        );
        assert!(!v.is_active(TaskId(1)));
        assert_eq!(v.phase(TaskId(1)), None);
    }

    #[test]
    fn tree_read_dirty_sin_own_worktree_guarda_head_none_y_arranca() {
        let mut v = Verifications::default();
        v.request(req(1, false, None));
        let now = Instant::now();

        let actions = v.tree_read(TaskId(1), Ok(dirty_tree("abc")), now, 0, 1);
        assert_eq!(
            actions,
            vec![VerifyAction::RunStep {
                task: TaskId(1),
                index: 0,
                command: cmd("Tests", "cargo test"),
            }]
        );
        assert_eq!(v.jobs[0].head, None);
    }

    #[test]
    fn tree_read_cubierto_por_previous_termina_already_passed() {
        let prev = Verification {
            outcome: VerifyOutcome::Passed,
            head: Some("abc".into()),
            finished: 42,
            steps: Vec::new(),
        };
        let mut v = Verifications::default();
        v.request(req(1, true, Some(prev)));
        let now = Instant::now();

        let actions = v.tree_read(TaskId(1), Ok(clean_tree("abc")), now, 0, 1);
        assert_eq!(
            actions,
            vec![VerifyAction::Finished {
                task: TaskId(1),
                end: VerifyEnd::AlreadyPassed,
            }]
        );
        assert!(!v.is_active(TaskId(1)));
        assert_eq!(v.phase(TaskId(1)), None);
    }

    #[test]
    fn tree_read_limpio_guarda_head_y_arranca() {
        let prev = Verification {
            outcome: VerifyOutcome::Passed,
            head: Some("old".into()),
            finished: 42,
            steps: Vec::new(),
        };
        let mut v = Verifications::default();
        v.request(req(1, true, Some(prev)));
        let now = Instant::now();

        let actions = v.tree_read(TaskId(1), Ok(clean_tree("new")), now, 0, 1);
        assert_eq!(
            actions,
            vec![VerifyAction::RunStep {
                task: TaskId(1),
                index: 0,
                command: cmd("Tests", "cargo test"),
            }]
        );
        assert_eq!(v.jobs[0].head.as_deref(), Some("new"));
        assert_eq!(
            v.phase(TaskId(1)),
            Some(VerifyPhase::Running {
                index: 0,
                total: 2,
                name: "Tests".into(),
                started: now,
            })
        );
    }

    #[test]
    fn tree_read_ignora_tarea_inexistente_o_fuera_de_checking() {
        let mut v = Verifications::default();
        let now = Instant::now();
        assert!(
            v.tree_read(TaskId(99), Ok(clean_tree("a")), now, 0, 1)
                .is_empty()
        );

        v.request(req(1, true, None));
        v.request(req(2, true, None));
        v.tree_read(TaskId(1), Ok(clean_tree("a")), now, 0, 1);
        v.tree_read(TaskId(2), Ok(clean_tree("b")), now, 0, 1);

        assert!(
            v.tree_read(TaskId(1), Ok(clean_tree("a")), now, 0, 1)
                .is_empty()
        );
        assert!(
            v.tree_read(TaskId(2), Ok(clean_tree("b")), now, 0, 1)
                .is_empty()
        );
        assert!(v.is_active(TaskId(1)));
        assert!(v.is_active(TaskId(2)));
    }

    #[test]
    fn cola_con_tres_tareas_y_max_uno_respeta_orden_de_llegada() {
        let mut v = Verifications::default();
        let now = Instant::now();

        v.request(req(1, true, None));
        v.request(req(2, true, None));
        v.request(req(3, true, None));

        let a1 = v.tree_read(TaskId(1), Ok(clean_tree("h1")), now, 0, 1);
        assert_eq!(
            a1,
            vec![VerifyAction::RunStep {
                task: TaskId(1),
                index: 0,
                command: cmd("Tests", "cargo test"),
            }]
        );
        assert_eq!(v.phase(TaskId(2)), Some(VerifyPhase::Checking));
        assert_eq!(v.phase(TaskId(3)), Some(VerifyPhase::Checking));

        assert!(
            v.tree_read(TaskId(3), Ok(clean_tree("h3")), now, 0, 1)
                .is_empty()
        );
        assert_eq!(v.phase(TaskId(3)), Some(VerifyPhase::Queued { ahead: 0 }));
        assert_eq!(v.phase(TaskId(2)), Some(VerifyPhase::Checking));

        assert!(
            v.tree_read(TaskId(2), Ok(clean_tree("h2")), now, 0, 1)
                .is_empty()
        );
        assert_eq!(v.phase(TaskId(3)), Some(VerifyPhase::Queued { ahead: 0 }));
        assert_eq!(v.phase(TaskId(2)), Some(VerifyPhase::Queued { ahead: 1 }));
    }

    #[test]
    fn cola_con_dos_y_tres_tareas_y_max_dos() {
        let mut v = Verifications::default();
        let now = Instant::now();

        v.request(req(1, true, None));
        v.request(req(2, true, None));
        v.request(req(3, true, None));

        let a1 = v.tree_read(TaskId(1), Ok(clean_tree("h1")), now, 0, 2);
        let a2 = v.tree_read(TaskId(2), Ok(clean_tree("h2")), now, 0, 2);
        let a3 = v.tree_read(TaskId(3), Ok(clean_tree("h3")), now, 0, 2);

        assert_eq!(a1.len(), 1);
        assert_eq!(a2.len(), 1);
        assert!(a3.is_empty());

        assert_eq!(
            v.phase(TaskId(1)),
            Some(VerifyPhase::Running {
                index: 0,
                total: 2,
                name: "Tests".into(),
                started: now,
            })
        );
        assert_eq!(
            v.phase(TaskId(2)),
            Some(VerifyPhase::Running {
                index: 0,
                total: 2,
                name: "Tests".into(),
                started: now,
            })
        );
        assert_eq!(v.phase(TaskId(3)), Some(VerifyPhase::Queued { ahead: 0 }));
    }

    #[test]
    fn max_cero_permite_al_menos_uno() {
        let mut v = Verifications::default();
        let now = Instant::now();

        v.request(req(1, true, None));
        v.request(req(2, true, None));

        assert_eq!(
            v.tree_read(TaskId(1), Ok(clean_tree("h1")), now, 0, 0)
                .len(),
            1
        );
        assert!(
            v.tree_read(TaskId(2), Ok(clean_tree("h2")), now, 0, 0)
                .is_empty()
        );
        assert_eq!(v.phase(TaskId(2)), Some(VerifyPhase::Queued { ahead: 0 }));
    }

    #[test]
    fn confirming_ocupa_lugar_y_se_muestra_como_running() {
        let mut v = Verifications::default();
        let now = Instant::now();

        v.request(req(1, true, None));
        v.request(req(2, true, None));

        v.tree_read(TaskId(1), Ok(clean_tree("h1")), now, 0, 1);
        v.jobs
            .iter_mut()
            .find(|job| job.request.task == TaskId(1))
            .unwrap()
            .stage = Stage::Confirming {
            index: 1,
            started: now,
        };

        assert!(
            v.tree_read(TaskId(2), Ok(clean_tree("h2")), now, 0, 1)
                .is_empty()
        );
        assert_eq!(
            v.phase(TaskId(1)),
            Some(VerifyPhase::Running {
                index: 1,
                total: 2,
                name: "Lint".into(),
                started: now,
            })
        );
        assert_eq!(v.phase(TaskId(2)), Some(VerifyPhase::Queued { ahead: 0 }));
    }

    #[test]
    fn paso_fallido_sigue_con_los_demas_y_termina_failed_en_orden() {
        let mut v = Verifications::default();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(2);
        let t2 = t1 + Duration::from_secs(3);

        v.request(req(1, false, None));
        v.tree_read(TaskId(1), Ok(clean_tree("abc")), t0, 0, 1);

        let a1 = v.step_done(TaskId(1), step_result(Some(1), "fallo", false), t1, 50, 1);
        assert_eq!(
            a1,
            vec![VerifyAction::RunStep {
                task: TaskId(1),
                index: 1,
                command: cmd("Lint", "cargo clippy"),
            }]
        );
        assert_eq!(
            v.phase(TaskId(1)),
            Some(VerifyPhase::Running {
                index: 1,
                total: 2,
                name: "Lint".into(),
                started: t1,
            })
        );

        let a2 = v.step_done(TaskId(1), step_result(Some(0), "ok", false), t2, 100, 1);
        assert_eq!(
            a2,
            vec![VerifyAction::Finished {
                task: TaskId(1),
                end: VerifyEnd::Done {
                    verification: Verification {
                        outcome: VerifyOutcome::Failed,
                        head: Some("abc".into()),
                        finished: 100,
                        steps: vec![
                            VerifyStep {
                                name: "Tests".into(),
                                run: Some("cargo test".into()),
                                end: StepEnd::Failed,
                                code: Some(1),
                                secs: 2,
                            },
                            VerifyStep {
                                name: "Lint".into(),
                                run: Some("cargo clippy".into()),
                                end: StepEnd::Passed,
                                code: Some(0),
                                secs: 3,
                            },
                        ],
                    },
                    outputs: vec!["fallo".into(), "ok".into()],
                },
            }]
        );
        assert!(!v.is_active(TaskId(1)));
        assert_eq!(v.phase(TaskId(1)), None);
    }

    #[test]
    fn step_done_clasifica_resultado_y_calcula_secs_desde_el_reloj() {
        let mut v = Verifications::default();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(5);
        let t2 = t1 + Duration::from_secs(2);
        let t3 = t2 + Duration::from_secs(7);
        let t4 = t3 + Duration::from_secs(3);

        v.request(VerifyRequest {
            task: TaskId(1),
            commands: vec![cmd("T", "t"), cmd("P", "p"), cmd("N", "n"), cmd("F", "f")],
            own_worktree: false,
            previous: None,
        });
        v.tree_read(TaskId(1), Ok(clean_tree("abc")), t0, 0, 1);

        v.step_done(TaskId(1), step_result(Some(0), "a", true), t1, 0, 1);
        v.step_done(TaskId(1), step_result(Some(0), "b", false), t2, 0, 1);
        v.step_done(TaskId(1), step_result(None, "c", false), t3, 0, 1);
        let actions = v.step_done(TaskId(1), step_result(Some(2), "d", false), t4, 99, 1);

        assert_eq!(
            actions,
            vec![VerifyAction::Finished {
                task: TaskId(1),
                end: VerifyEnd::Done {
                    verification: Verification {
                        outcome: VerifyOutcome::Failed,
                        head: Some("abc".into()),
                        finished: 99,
                        steps: vec![
                            VerifyStep {
                                name: "T".into(),
                                run: Some("t".into()),
                                end: StepEnd::TimedOut,
                                code: Some(0),
                                secs: 5,
                            },
                            VerifyStep {
                                name: "P".into(),
                                run: Some("p".into()),
                                end: StepEnd::Passed,
                                code: Some(0),
                                secs: 2,
                            },
                            VerifyStep {
                                name: "N".into(),
                                run: Some("n".into()),
                                end: StepEnd::Failed,
                                code: None,
                                secs: 7,
                            },
                            VerifyStep {
                                name: "F".into(),
                                run: Some("f".into()),
                                end: StepEnd::Failed,
                                code: Some(2),
                                secs: 3,
                            },
                        ],
                    },
                    outputs: vec!["a".into(), "b".into(), "c".into(), "d".into()],
                },
            }]
        );
    }

    #[test]
    fn worktree_propio_pide_read_tree_y_confirma_estado_final() {
        let now = Instant::now();
        let expected_done = VerifyEnd::Done {
            verification: Verification {
                outcome: VerifyOutcome::Passed,
                head: Some("abc".into()),
                finished: 77,
                steps: vec![
                    VerifyStep {
                        name: "Tests".into(),
                        run: Some("cargo test".into()),
                        end: StepEnd::Passed,
                        code: Some(0),
                        secs: 0,
                    },
                    VerifyStep {
                        name: "Lint".into(),
                        run: Some("cargo clippy".into()),
                        end: StepEnd::Passed,
                        code: Some(0),
                        secs: 0,
                    },
                ],
            },
            outputs: vec!["ok1".into(), "ok2".into()],
        };

        let cases = [
            (Ok(clean_tree("abc")), expected_done.clone()),
            (Ok(clean_tree("def")), VerifyEnd::Changed),
            (Ok(dirty_tree("abc")), VerifyEnd::Changed),
            (Err("sin git".into()), expected_done),
        ];

        for (confirm_tree, expected_end) in cases {
            let mut v = Verifications::default();
            v.request(req(1, true, None));
            v.tree_read(TaskId(1), Ok(clean_tree("abc")), now, 0, 1);
            v.step_done(TaskId(1), step_result(Some(0), "ok1", false), now, 0, 1);

            let confirm = v.step_done(TaskId(1), step_result(Some(0), "ok2", false), now, 0, 1);
            assert_eq!(confirm, vec![VerifyAction::ReadTree(TaskId(1))]);
            assert!(v.is_active(TaskId(1)));

            let finish = v.tree_read(TaskId(1), confirm_tree, now, 77, 1);
            assert_eq!(
                finish,
                vec![VerifyAction::Finished {
                    task: TaskId(1),
                    end: expected_end,
                }]
            );
            assert!(!v.is_active(TaskId(1)));
        }
    }

    #[test]
    fn confirmar_conserva_un_fallo_con_archivos_nuevos_pero_no_con_ediciones() {
        let now = Instant::now();
        let end = |codes: [i32; 2], tree: TreeState| {
            let mut v = Verifications::default();
            v.request(req(1, true, None));
            v.tree_read(TaskId(1), Ok(clean_tree("abc")), now, 1, 1);
            for code in codes {
                v.step_done(
                    TaskId(1),
                    step_result(Some(code), "salida", false),
                    now,
                    2,
                    1,
                );
            }
            match v.tree_read(TaskId(1), Ok(tree), now, 3, 1).remove(0) {
                VerifyAction::Finished { end, .. } => end,
                other => panic!("se esperaba el final y llegó {other:?}"),
            }
        };

        for codes in [[1, 0], [0, 1], [1, 1]] {
            let VerifyEnd::Done {
                verification,
                outputs,
            } = end(codes, dirty_tree("abc"))
            else {
                panic!("el fallo {codes:?} se perdió");
            };
            assert_eq!(verification.outcome, VerifyOutcome::Failed);
            assert_eq!(verification.head.as_deref(), Some("abc"));
            assert_eq!(outputs, vec!["salida", "salida"]);
        }

        assert_eq!(end([0, 0], dirty_tree("abc")), VerifyEnd::Changed);
        assert_eq!(end([0, 0], clean_tree("def")), VerifyEnd::Changed);
        assert_eq!(end([1, 0], clean_tree("def")), VerifyEnd::Changed);
        assert_eq!(end([1, 0], dirty_tree("def")), VerifyEnd::Changed);
        for codes in [[1, 0], [0, 1], [0, 0]] {
            assert_eq!(end(codes, edited_tree("abc")), VerifyEnd::Changed);
        }
    }

    #[test]
    fn sin_worktree_propio_termina_en_done_sin_otra_lectura() {
        let mut v = Verifications::default();
        let now = Instant::now();

        v.request(req(1, false, None));
        v.tree_read(TaskId(1), Ok(clean_tree("abc")), now, 0, 1);
        v.step_done(TaskId(1), step_result(Some(0), "ok1", false), now, 0, 1);

        let actions = v.step_done(TaskId(1), step_result(Some(0), "ok2", false), now, 55, 1);
        assert_eq!(
            actions,
            vec![VerifyAction::Finished {
                task: TaskId(1),
                end: VerifyEnd::Done {
                    verification: Verification {
                        outcome: VerifyOutcome::Passed,
                        head: Some("abc".into()),
                        finished: 55,
                        steps: vec![
                            VerifyStep {
                                name: "Tests".into(),
                                run: Some("cargo test".into()),
                                end: StepEnd::Passed,
                                code: Some(0),
                                secs: 0,
                            },
                            VerifyStep {
                                name: "Lint".into(),
                                run: Some("cargo clippy".into()),
                                end: StepEnd::Passed,
                                code: Some(0),
                                secs: 0,
                            },
                        ],
                    },
                    outputs: vec!["ok1".into(), "ok2".into()],
                },
            }]
        );
        assert!(!v.is_active(TaskId(1)));
    }

    #[test]
    fn al_terminar_arranca_el_encolado_despues_de_finished() {
        let now = Instant::now();

        let mut v = Verifications::default();
        v.request(req(1, false, None));
        v.request(req(2, false, None));
        v.tree_read(TaskId(1), Ok(clean_tree("h1")), now, 0, 1);
        v.tree_read(TaskId(2), Ok(clean_tree("h2")), now, 0, 1);
        v.step_done(TaskId(1), step_result(Some(0), "", false), now, 0, 1);

        let actions = v.step_done(TaskId(1), step_result(Some(0), "", false), now, 10, 1);
        assert_eq!(actions.len(), 2);
        assert!(matches!(
            actions[0],
            VerifyAction::Finished {
                task: TaskId(1),
                end: VerifyEnd::Done { .. }
            }
        ));
        assert_eq!(
            actions[1],
            VerifyAction::RunStep {
                task: TaskId(2),
                index: 0,
                command: cmd("Tests", "cargo test"),
            }
        );

        let mut v = Verifications::default();
        v.request(req(1, true, None));
        v.request(req(2, true, None));
        v.tree_read(TaskId(1), Ok(clean_tree("h1")), now, 0, 1);
        v.tree_read(TaskId(2), Ok(clean_tree("h2")), now, 0, 1);
        v.step_done(TaskId(1), step_result(Some(0), "", false), now, 0, 1);
        v.step_done(TaskId(1), step_result(Some(0), "", false), now, 0, 1);

        let actions = v.tree_read(TaskId(1), Ok(clean_tree("h1")), now, 20, 1);
        assert_eq!(actions.len(), 2);
        assert!(matches!(
            actions[0],
            VerifyAction::Finished {
                task: TaskId(1),
                end: VerifyEnd::Done { .. }
            }
        ));
        assert_eq!(
            actions[1],
            VerifyAction::RunStep {
                task: TaskId(2),
                index: 0,
                command: cmd("Tests", "cargo test"),
            }
        );
    }

    #[test]
    fn cancel_en_cada_etapa_y_deja_arrancar_al_siguiente() {
        let now = Instant::now();
        let mut v = Verifications::default();

        v.request(req(1, true, None));
        assert!(v.cancel(TaskId(1), now, 1).is_empty());
        assert!(!v.is_active(TaskId(1)));

        v.request(req(2, true, None));
        v.request(req(3, true, None));
        v.request(req(4, true, None));
        v.tree_read(TaskId(2), Ok(clean_tree("h2")), now, 0, 1);
        v.tree_read(TaskId(3), Ok(clean_tree("h3")), now, 0, 1);
        v.tree_read(TaskId(4), Ok(clean_tree("h4")), now, 0, 1);

        assert!(v.cancel(TaskId(3), now, 1).is_empty());
        assert!(!v.is_active(TaskId(3)));
        assert_eq!(v.phase(TaskId(4)), Some(VerifyPhase::Queued { ahead: 0 }));

        let actions = v.cancel(TaskId(2), now, 1);
        assert!(!v.is_active(TaskId(2)));
        assert_eq!(
            actions,
            vec![VerifyAction::RunStep {
                task: TaskId(4),
                index: 0,
                command: cmd("Tests", "cargo test"),
            }]
        );

        v.request(req(5, true, None));
        v.tree_read(TaskId(5), Ok(clean_tree("h5")), now, 0, 1);
        v.step_done(TaskId(4), step_result(Some(0), "", false), now, 0, 1);
        v.step_done(TaskId(4), step_result(Some(0), "", false), now, 0, 1);

        let actions = v.cancel(TaskId(4), now, 1);
        assert!(!v.is_active(TaskId(4)));
        assert_eq!(
            actions,
            vec![VerifyAction::RunStep {
                task: TaskId(5),
                index: 0,
                command: cmd("Tests", "cargo test"),
            }]
        );

        assert!(v.cancel(TaskId(99), now, 1).is_empty());
    }

    #[test]
    fn resultado_de_tarea_inactiva_no_devuelve_nada() {
        let now = Instant::now();
        let mut v = Verifications::default();

        assert!(
            v.step_done(TaskId(99), step_result(Some(0), "", false), now, 0, 1)
                .is_empty()
        );
        assert!(
            v.tree_read(TaskId(99), Ok(clean_tree("h")), now, 0, 1)
                .is_empty()
        );

        v.request(req(1, true, None));
        v.tree_read(TaskId(1), Ok(clean_tree("h1")), now, 0, 1);
        v.cancel(TaskId(1), now, 1);

        assert!(
            v.step_done(TaskId(1), step_result(Some(0), "", false), now, 0, 1)
                .is_empty()
        );
        assert!(
            v.tree_read(TaskId(1), Ok(clean_tree("h1")), now, 0, 1)
                .is_empty()
        );

        v.request(req(2, false, None));
        v.tree_read(TaskId(2), Ok(clean_tree("h2")), now, 0, 1);
        v.step_done(TaskId(2), step_result(Some(0), "", false), now, 0, 1);
        v.step_done(TaskId(2), step_result(Some(0), "", false), now, 1, 1);

        assert!(
            v.step_done(TaskId(2), step_result(Some(0), "", false), now, 2, 1)
                .is_empty()
        );
        assert!(
            v.tree_read(TaskId(2), Ok(clean_tree("h2")), now, 2, 1)
                .is_empty()
        );
    }

    #[test]
    fn step_spec_arma_sh_con_comillas_y_tiempo_maximo() {
        let command =
            VerifyCommand::new("Tests", "printf 'hola mundo' && echo \"todo ok\"", 180).unwrap();
        let spec = step_spec(
            &command,
            PathBuf::from("/tmp/proyecto"),
            vec![("PATH".to_string(), "/usr/bin:/bin".to_string())],
        );
        assert_eq!(spec.program, "/bin/sh");
        assert_eq!(
            spec.args,
            vec![
                "-c".to_string(),
                "exec 2>&1\nprintf 'hola mundo' && echo \"todo ok\"".to_string(),
            ]
        );
        assert_eq!(spec.cwd, Some(PathBuf::from("/tmp/proyecto")));
        assert_eq!(
            spec.env,
            vec![
                ("PATH".to_string(), "/usr/bin:/bin".to_string()),
                ("CI".to_string(), "true".to_string()),
                ("NO_COLOR".to_string(), "1".to_string()),
            ]
        );
        assert_eq!(spec.timeout, Some(Duration::from_secs(180)));
    }

    #[test]
    fn verify_ops_has_command_reconoce_tree_y_step() {
        let mut ops = VerifyOps::default();
        assert!(!ops.has_command(1));
        assert!(!ops.has_command(2));

        ops.commands.insert(1, VerifyCommandKind::Tree(TaskId(10)));
        ops.commands.insert(2, VerifyCommandKind::Step(TaskId(10)));

        assert!(ops.has_command(1));
        assert!(ops.has_command(2));
        assert!(!ops.has_command(3));
    }

    #[test]
    fn approved_commands_rechaza_sin_comandos_aprobados() {
        assert!(approved_commands(None).is_err());
        assert!(approved_commands(Some(&[])).is_err());

        let cmds = vec![cmd("Tests", "cargo test")];
        assert_eq!(approved_commands(Some(&cmds)), Ok(cmds));
    }

    #[test]
    fn verify_log_path_arma_carpeta_de_tarea_y_archivo() {
        assert_eq!(
            verify_log_path(TaskId(42), 0, "Tests (Rust)"),
            verify_dir().join("42").join("1-tests-rust.log")
        );
        assert_eq!(
            verify_log_path(TaskId(7), 2, "!!!"),
            verify_dir().join("7").join("3.log")
        );
    }

    #[test]
    fn write_verify_log_crea_carpeta_0700_y_archivo_0600() {
        let base = std::env::temp_dir().join(format!("hw-verify-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("42");
        let path = dir.join("1-tests.log");

        write_verify_log(&path, "todo ok\n").unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "todo ok\n");
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        remove_verify_dir(&dir);
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn step_done_guarda_outputs_limpios() {
        let mut v = Verifications::default();
        let now = Instant::now();

        v.request(VerifyRequest {
            task: TaskId(1),
            commands: vec![cmd("Tests", "cargo test")],
            own_worktree: false,
            previous: None,
        });
        v.tree_read(TaskId(1), Ok(clean_tree("abc")), now, 0, 1);

        let actions = v.step_done(
            TaskId(1),
            step_result(Some(0), "10%\r\x1b[32mok\x1b[0m\r\n", false),
            now,
            10,
            1,
        );
        assert!(matches!(
            actions.as_slice(),
            [VerifyAction::Finished {
                task: TaskId(1),
                end: VerifyEnd::Done { outputs, .. },
            }] if outputs == &vec!["ok\n".to_string()]
        ));
    }

    #[test]
    fn verify_ops_take_commands_solo_saca_los_de_la_tarea() {
        let mut ops = VerifyOps::default();
        ops.commands.insert(1, VerifyCommandKind::Tree(TaskId(10)));
        ops.commands.insert(2, VerifyCommandKind::Step(TaskId(10)));
        ops.commands.insert(3, VerifyCommandKind::Step(TaskId(20)));

        let mut taken = ops.take_commands(TaskId(10));
        taken.sort_unstable();
        assert_eq!(taken, vec![1, 2]);
        assert!(!ops.has_command(1));
        assert!(!ops.has_command(2));
        assert!(ops.has_command(3));
    }

    #[test]
    fn abort_termina_unreadable_en_cualquier_etapa_y_arranca_siguiente() {
        let now = Instant::now();
        let mut v = Verifications::default();

        assert!(v.abort(TaskId(99), "falta".into(), now, 1).is_empty());

        v.request(req(1, true, None));
        assert_eq!(
            v.abort(TaskId(1), "sin carpeta".into(), now, 1),
            vec![VerifyAction::Finished {
                task: TaskId(1),
                end: VerifyEnd::Unreadable("sin carpeta".into()),
            }]
        );
        assert!(!v.is_active(TaskId(1)));

        v.request(req(2, true, None));
        v.request(req(3, true, None));
        v.tree_read(TaskId(2), Ok(clean_tree("h2")), now, 0, 1);
        v.tree_read(TaskId(3), Ok(clean_tree("h3")), now, 0, 1);

        assert_eq!(
            v.abort(TaskId(2), "worktree borrado".into(), now, 1),
            vec![
                VerifyAction::Finished {
                    task: TaskId(2),
                    end: VerifyEnd::Unreadable("worktree borrado".into()),
                },
                VerifyAction::RunStep {
                    task: TaskId(3),
                    index: 0,
                    command: cmd("Tests", "cargo test"),
                },
            ]
        );
        assert!(!v.is_active(TaskId(2)));
        assert!(v.is_active(TaskId(3)));
    }

    #[test]
    fn clean_step_output_usa_stderr_si_stdout_esta_vacio() {
        let failed_spawn = StepResult {
            code: None,
            stdout: String::new(),
            stderr: "\x1b[31mno se encontró /bin/sh\x1b[0m\r\n".into(),
            timed_out: false,
            cancelled: false,
        };
        assert_eq!(clean_step_output(&failed_spawn), "no se encontró /bin/sh\n");

        let with_stdout = StepResult {
            code: Some(1),
            stdout: "salida\n".into(),
            stderr: "otro error\n".into(),
            timed_out: false,
            cancelled: false,
        };
        assert_eq!(clean_step_output(&with_stdout), "salida\n");
    }

    #[test]
    fn phase_progress_formatea_cada_fase() {
        let now = Instant::now();
        assert_eq!(phase_progress(None), "preparando");
        assert_eq!(phase_progress(Some(&VerifyPhase::Checking)), "preparando");
        assert_eq!(
            phase_progress(Some(&VerifyPhase::Queued { ahead: 2 })),
            "en cola"
        );
        assert_eq!(
            phase_progress(Some(&VerifyPhase::Running {
                index: 1,
                total: 3,
                name: "Tests".into(),
                started: now,
            })),
            "2 de 3, Tests"
        );
    }

    #[test]
    fn resolve_verify_end_already_passed_marca_lista_y_resetea_fallos() {
        let res = resolve_verify_end(TaskId(7), &VerifyEnd::AlreadyPassed, 2, 3);
        assert_eq!(
            res,
            VerifyResolution {
                ready: true,
                failures: 0,
                message: None,
            }
        );
    }

    #[test]
    fn resolve_verify_end_done_passed_marca_lista_y_resetea_fallos() {
        let end = VerifyEnd::Done {
            verification: Verification {
                outcome: VerifyOutcome::Passed,
                head: Some("abc1234".into()),
                finished: 100,
                steps: vec![VerifyStep {
                    name: "Tests".into(),
                    run: None,
                    end: StepEnd::Passed,
                    code: Some(0),
                    secs: 2,
                }],
            },
            outputs: vec!["ok\n".into()],
        };
        let res = resolve_verify_end(TaskId(7), &end, 2, 3);
        assert_eq!(
            res,
            VerifyResolution {
                ready: true,
                failures: 0,
                message: None,
            }
        );
    }

    #[test]
    fn resolve_verify_end_done_failed_antes_del_ultimo_intento() {
        let step = VerifyStep {
            name: "Tests".into(),
            run: None,
            end: StepEnd::Failed,
            code: Some(1),
            secs: 3,
        };
        let end = VerifyEnd::Done {
            verification: Verification {
                outcome: VerifyOutcome::Failed,
                head: Some("abc1234567".into()),
                finished: 100,
                steps: vec![step.clone()],
            },
            outputs: vec!["falló el test\n".into()],
        };
        let log = verify_log_path(TaskId(7), 0, "Tests");
        let expected = failure_message(
            Some("abc1234567"),
            &[StepReport {
                step: &step,
                output: "falló el test\n",
                log: &log,
            }],
            1,
            3,
        );
        let res = resolve_verify_end(TaskId(7), &end, 0, 3);
        assert_eq!(
            res,
            VerifyResolution {
                ready: false,
                failures: 1,
                message: Some(expected),
            }
        );
    }

    #[test]
    fn resolve_verify_end_done_failed_ultimo_intento() {
        let step = VerifyStep {
            name: "Tests".into(),
            run: None,
            end: StepEnd::Failed,
            code: Some(1),
            secs: 3,
        };
        let end = VerifyEnd::Done {
            verification: Verification {
                outcome: VerifyOutcome::Failed,
                head: Some("abc1234".into()),
                finished: 100,
                steps: vec![step.clone()],
            },
            outputs: vec!["falló\n".into()],
        };
        let log = verify_log_path(TaskId(7), 0, "Tests");
        let expected = failure_message(
            Some("abc1234"),
            &[StepReport {
                step: &step,
                output: "falló\n",
                log: &log,
            }],
            3,
            3,
        );
        let res = resolve_verify_end(TaskId(7), &end, 2, 3);
        assert_eq!(
            res,
            VerifyResolution {
                ready: true,
                failures: 3,
                message: Some(expected),
            }
        );
    }

    #[test]
    fn resolve_verify_end_done_failed_posterior_al_ultimo_intento() {
        let step = VerifyStep {
            name: "Tests".into(),
            run: None,
            end: StepEnd::Failed,
            code: Some(1),
            secs: 3,
        };
        let end = VerifyEnd::Done {
            verification: Verification {
                outcome: VerifyOutcome::Failed,
                head: Some("abc1234".into()),
                finished: 100,
                steps: vec![step.clone()],
            },
            outputs: vec!["falló\n".into()],
        };
        let log = verify_log_path(TaskId(7), 0, "Tests");
        let expected = failure_message(
            Some("abc1234"),
            &[StepReport {
                step: &step,
                output: "falló\n",
                log: &log,
            }],
            3,
            3,
        );
        assert!(expected.contains("intento 3 de 3"));
        for failures in [3, 4] {
            assert_eq!(
                resolve_verify_end(TaskId(7), &end, failures, 3),
                VerifyResolution {
                    ready: true,
                    failures: 3,
                    message: Some(expected.clone()),
                }
            );
        }
    }

    #[test]
    fn resolve_verify_end_dirty_no_gasta_intento() {
        let res = resolve_verify_end(TaskId(7), &VerifyEnd::Dirty, 2, 3);
        assert_eq!(
            res,
            VerifyResolution {
                ready: false,
                failures: 2,
                message: Some(dirty_message().to_string()),
            }
        );
    }

    #[test]
    fn resolve_verify_end_changed_no_gasta_intento() {
        let res = resolve_verify_end(TaskId(7), &VerifyEnd::Changed, 2, 3);
        assert_eq!(
            res,
            VerifyResolution {
                ready: false,
                failures: 2,
                message: Some(changed_message().to_string()),
            }
        );
    }

    #[test]
    fn resolve_verify_end_unreadable_no_gasta_intento() {
        let res = resolve_verify_end(TaskId(7), &VerifyEnd::Unreadable("sin git".into()), 2, 3);
        assert_eq!(
            res,
            VerifyResolution {
                ready: false,
                failures: 2,
                message: Some("sin git".into()),
            }
        );
    }

    #[test]
    fn held_delivery_exige_primer_plano_pegado_entre_corchetes_y_sin_borrador() {
        let pane = PaneId(4);
        assert_eq!(
            held_delivery(Delivery::Write(pane), true, true, false),
            HeldDelivery::Write(pane)
        );
        assert_eq!(
            held_delivery(Delivery::Write(pane), true, true, true),
            HeldDelivery::Draft
        );
        assert_eq!(
            held_delivery(Delivery::Write(pane), false, true, false),
            HeldDelivery::Keep
        );
        assert_eq!(
            held_delivery(Delivery::Write(pane), false, true, true),
            HeldDelivery::Keep
        );
        assert_eq!(
            held_delivery(Delivery::Write(pane), true, false, false),
            HeldDelivery::Keep
        );
        assert_eq!(
            held_delivery(Delivery::Write(pane), true, false, true),
            HeldDelivery::Keep
        );
        assert_eq!(
            held_delivery(Delivery::Write(pane), false, false, false),
            HeldDelivery::Keep
        );
        assert_eq!(
            held_delivery(Delivery::Later, true, true, false),
            HeldDelivery::Keep
        );
        assert_eq!(
            held_delivery(Delivery::Later, true, true, true),
            HeldDelivery::Keep
        );
        assert_eq!(
            held_delivery(Delivery::Lost, true, true, false),
            HeldDelivery::Drop
        );
        assert_eq!(
            held_delivery(Delivery::Lost, false, false, true),
            HeldDelivery::Drop
        );
    }

    #[test]
    fn held_delivery_unreported_ignora_los_otros_argumentos() {
        for has_foreground in [false, true] {
            for bracketed_paste in [false, true] {
                for draft in [false, true] {
                    assert_eq!(
                        held_delivery(Delivery::Unreported, has_foreground, bracketed_paste, draft),
                        HeldDelivery::Unreported
                    );
                }
            }
        }
    }

    #[test]
    fn draft_notice_distingue_fallo_de_revision() {
        assert_eq!(
            draft_notice(false),
            "La verificación falló y el agente no lo sabe: hay un mensaje sin enviar en su terminal"
        );
        assert_eq!(
            draft_notice(true),
            "El revisor dejó comentarios importantes y el agente no los recibió: hay un mensaje sin enviar en su terminal"
        );
    }

    #[test]
    fn failure_hold_respeta_ultimo_intento_y_estado_del_agente() {
        let pane = PaneId(9);
        let idle_reported = Some((pane, AgentState::Idle, true));
        let idle_inferred = Some((pane, AgentState::Idle, false));
        let working = Some((pane, AgentState::Working, true));
        let blocked = Some((pane, AgentState::Blocked, true));

        assert_eq!(
            failure_hold(true, false, idle_reported),
            FailureHold::NextDone
        );
        assert_eq!(failure_hold(true, false, working), FailureHold::NextDone);
        assert_eq!(
            failure_hold(true, false, idle_inferred),
            FailureHold::NextDone
        );
        assert_eq!(failure_hold(true, false, None), FailureHold::NextDone);
        assert_eq!(failure_hold(true, true, idle_reported), FailureHold::None);
        assert_eq!(failure_hold(true, true, working), FailureHold::None);
        assert_eq!(failure_hold(true, true, None), FailureHold::None);

        assert_eq!(failure_hold(false, false, working), FailureHold::Terminal);
        assert_eq!(
            failure_hold(false, false, idle_reported),
            FailureHold::Terminal
        );
        assert_eq!(
            failure_hold(false, false, idle_inferred),
            FailureHold::Terminal
        );
        assert_eq!(failure_hold(false, false, None), FailureHold::Terminal);

        assert_eq!(
            failure_hold(false, true, idle_reported),
            FailureHold::Terminal
        );
        assert_eq!(failure_hold(false, true, idle_inferred), FailureHold::None);
        assert_eq!(failure_hold(false, true, working), FailureHold::None);
        assert_eq!(failure_hold(false, true, blocked), FailureHold::None);
        assert_eq!(failure_hold(false, true, None), FailureHold::None);
    }

    #[test]
    fn reusable_previous_exige_mismos_nombres_y_comandos_en_orden() {
        let step = |name: &str, run: Option<&str>| VerifyStep {
            name: name.into(),
            run: run.map(str::to_string),
            end: StepEnd::Passed,
            code: Some(0),
            secs: 2,
        };
        let passed = |steps| Verification {
            outcome: VerifyOutcome::Passed,
            head: Some("abc1234".into()),
            finished: 100,
            steps,
        };
        let current = passed(vec![
            step("Tests", Some("cargo test")),
            step("Lint", Some("cargo clippy")),
        ]);
        let mismos = vec![cmd("Tests", "cargo test"), cmd("Lint", "cargo clippy")];
        let otro_tiempo = vec![
            VerifyCommand::new("Tests", "cargo test", 600).unwrap(),
            cmd("Lint", "cargo clippy"),
        ];

        assert_eq!(reusable_previous(None, &mismos), None);
        for commands in [&mismos, &otro_tiempo] {
            assert_eq!(
                reusable_previous(Some(&current), commands),
                Some(current.clone())
            );
        }

        for (caso, commands) in [
            (
                "con uno más",
                vec![
                    cmd("Tests", "cargo test"),
                    cmd("Lint", "cargo clippy"),
                    cmd("Fmt", "cargo fmt --check"),
                ],
            ),
            ("con uno menos", vec![cmd("Tests", "cargo test")]),
            (
                "en otro orden",
                vec![cmd("Lint", "cargo clippy"), cmd("Tests", "cargo test")],
            ),
            (
                "con otro nombre",
                vec![cmd("Tests", "cargo test"), cmd("Clippy", "cargo clippy")],
            ),
            (
                "con otro comando",
                vec![
                    cmd("Tests", "cargo test --workspace"),
                    cmd("Lint", "cargo clippy"),
                ],
            ),
        ] {
            assert_eq!(reusable_previous(Some(&current), &commands), None, "{caso}");
        }

        let anterior = passed(vec![step("Tests", None), step("Lint", None)]);
        assert_eq!(reusable_previous(Some(&anterior), &mismos), None);
    }

    #[test]
    fn un_resultado_guarda_sus_comandos_y_solo_se_reutiliza_con_los_mismos() {
        let now = Instant::now();
        let run = |commands: Vec<VerifyCommand>, previous: Option<Verification>| {
            let mut v = Verifications::default();
            let previous = reusable_previous(previous.as_ref(), &commands);
            v.request(VerifyRequest {
                task: TaskId(1),
                commands,
                own_worktree: true,
                previous,
            });
            let first = v.tree_read(TaskId(1), Ok(clean_tree("abc")), now, 1, 1);
            if !matches!(first[..], [VerifyAction::RunStep { .. }]) {
                return first;
            }
            v.step_done(TaskId(1), step_result(Some(0), "ok", false), now, 2, 1);
            v.tree_read(TaskId(1), Ok(clean_tree("abc")), now, 3, 1)
        };
        let done = |actions: Vec<VerifyAction>| match actions.into_iter().next() {
            Some(VerifyAction::Finished {
                end: VerifyEnd::Done { verification, .. },
                ..
            }) => verification,
            other => panic!("se esperaba una corrida completa y llegó {other:?}"),
        };

        let first = done(run(vec![cmd("Tests", "cargo test")], None));
        assert_eq!(first.steps[0].run.as_deref(), Some("cargo test"));

        assert_eq!(
            run(vec![cmd("Tests", "cargo test")], Some(first.clone())),
            vec![VerifyAction::Finished {
                task: TaskId(1),
                end: VerifyEnd::AlreadyPassed,
            }]
        );

        let second = done(run(vec![cmd("Tests", "cargo test --all")], Some(first)));
        assert_eq!(second.steps[0].run.as_deref(), Some("cargo test --all"));
    }

    #[test]
    fn resolve_manual_end_guarda_done_y_avisa_errores_para_la_persona() {
        let passed = Verification {
            outcome: VerifyOutcome::Passed,
            head: Some("abc".into()),
            finished: 10,
            steps: Vec::new(),
        };
        let failed = Verification {
            outcome: VerifyOutcome::Failed,
            ..passed.clone()
        };

        assert_eq!(
            resolve_manual_end(VerifyEnd::Done {
                verification: passed.clone(),
                outputs: vec!["ok".into()],
            }),
            ManualEnd::Save(passed)
        );
        assert_eq!(
            resolve_manual_end(VerifyEnd::Done {
                verification: failed.clone(),
                outputs: vec!["err".into()],
            }),
            ManualEnd::Save(failed)
        );
        assert_eq!(
            resolve_manual_end(VerifyEnd::Dirty),
            ManualEnd::Notice("No se verificó: hay cambios sin commit".into())
        );
        assert_eq!(
            resolve_manual_end(VerifyEnd::Changed),
            ManualEnd::Notice(
                "El resultado no sirve: el código cambió mientras se verificaba".into()
            )
        );
        assert_eq!(
            resolve_manual_end(VerifyEnd::Unreadable("sin git".into())),
            ManualEnd::Notice("sin git".into())
        );
        assert_eq!(
            resolve_manual_end(VerifyEnd::AlreadyPassed),
            ManualEnd::Ignore
        );
    }

    #[test]
    fn verification_log_to_open_elige_paso_primero_fallido_o_ultimo() {
        let paso = |name: &str, end| VerifyStep {
            name: name.into(),
            run: None,
            end,
            code: None,
            secs: 1,
        };
        let task = TaskId(7);

        assert_eq!(verification_log_to_open(task, &[], None), None);
        assert_eq!(verification_log_to_open(task, &[], Some(0)), None);

        let all_passed = vec![
            paso("Fmt", StepEnd::Passed),
            paso("Clippy", StepEnd::Passed),
            paso("Tests", StepEnd::Passed),
        ];
        assert_eq!(
            verification_log_to_open(task, &all_passed, None),
            Some(verify_log_path(task, 2, "Tests"))
        );
        assert_eq!(
            verification_log_to_open(task, &all_passed, Some(1)),
            Some(verify_log_path(task, 1, "Clippy"))
        );
        assert_eq!(verification_log_to_open(task, &all_passed, Some(3)), None);

        let with_failure = vec![
            paso("Fmt", StepEnd::Passed),
            paso("Clippy", StepEnd::Failed),
            paso("Tests", StepEnd::TimedOut),
        ];
        assert_eq!(
            verification_log_to_open(task, &with_failure, None),
            Some(verify_log_path(task, 1, "Clippy"))
        );
        assert_eq!(
            verification_log_to_open(task, &with_failure, Some(2)),
            Some(verify_log_path(task, 2, "Tests"))
        );

        let with_timeout = vec![
            paso("Fmt", StepEnd::Passed),
            paso("Tests", StepEnd::TimedOut),
        ];
        assert_eq!(
            verification_log_to_open(task, &with_timeout, None),
            Some(verify_log_path(task, 1, "Tests"))
        );
    }

    #[test]
    fn verify_ops_distingue_comandos_de_corrida_y_lectura_de_arbol() {
        let mut ops = VerifyOps::default();
        ops.commands.insert(1, VerifyCommandKind::Tree(TaskId(10)));
        ops.commands.insert(2, VerifyCommandKind::Step(TaskId(10)));
        ops.commands
            .insert(3, VerifyCommandKind::CheckTree(TaskId(10)));
        ops.commands
            .insert(4, VerifyCommandKind::CheckTree(TaskId(20)));

        assert!(ops.has_command(3));
        assert!(ops.is_checking_tree(TaskId(10)));
        assert!(ops.is_checking_tree(TaskId(20)));
        assert!(!ops.is_checking_tree(TaskId(30)));

        let mut run = ops.take_run_commands(TaskId(10));
        run.sort_unstable();
        assert_eq!(run, vec![1, 2]);
        assert!(!ops.has_command(1));
        assert!(!ops.has_command(2));
        assert!(ops.has_command(3));
        assert!(ops.is_checking_tree(TaskId(10)));

        let all = ops.take_commands(TaskId(10));
        assert_eq!(all, vec![3]);
        assert!(!ops.is_checking_tree(TaskId(10)));
        assert!(ops.is_checking_tree(TaskId(20)));
    }

    #[test]
    fn verify_ops_manual_se_consulta_por_tarea() {
        let mut ops = VerifyOps::default();
        assert!(!ops.is_manual(TaskId(1)));
        ops.manual.insert(TaskId(1));
        assert!(ops.is_manual(TaskId(1)));
        assert!(!ops.is_manual(TaskId(2)));
        ops.manual.remove(&TaskId(1));
        assert!(!ops.is_manual(TaskId(1)));
    }

    #[test]
    fn wait_for_agent_quita_la_marca_manual_aunque_el_agente_deje_de_esperar() {
        let mut ops = VerifyOps::default();
        let mut gate = Gate::default();
        let t0 = Instant::now();
        ops.manual.insert(TaskId(1));
        ops.manual.insert(TaskId(2));

        wait_for_agent(&mut ops, &mut gate, 10, TaskId(1), t0);
        assert!(!ops.is_manual(TaskId(1)));
        assert!(gate.has_waiters(TaskId(1)));
        assert!(ops.is_manual(TaskId(2)));
        assert!(!gate.has_waiters(TaskId(2)));

        gate.leave(10);
        assert!(!gate.has_waiters(TaskId(1)));
        assert!(!ops.is_manual(TaskId(1)));
        assert_eq!(gate.take_clients(TaskId(1)).clients, vec![10]);
    }

    #[test]
    fn save_manual_verification_solo_si_pasa_reinicia_los_fallos_y_descarta_el_guardado() {
        let result = |outcome| Verification {
            outcome,
            head: Some("abc".into()),
            finished: 10,
            steps: Vec::new(),
        };
        let failure = |message: &str, head: Option<&str>| Failure {
            message: message.into(),
            head: head.map(str::to_string),
        };
        for (outcome, failures, held, last) in [
            (VerifyOutcome::Passed, 0, None, None),
            (
                VerifyOutcome::Failed,
                2,
                Some(HeldKind::Failure(failure("fallo uno", Some("aaa")))),
                Some(failure("ultimo fallo", Some("bbb"))),
            ),
        ] {
            for ready in [None, Some(5)] {
                let mut task = Task::new(TaskId(1), "T".into(), String::new(), 1);
                task.verify_failures = 2;
                task.ready = ready;
                let mut gate = Gate::default();
                gate.hold(TaskId(1), failure("fallo uno", Some("aaa")));
                gate.hold(TaskId(2), failure("fallo dos", Some("ccc")));
                gate.keep_last(TaskId(1), failure("ultimo fallo", Some("bbb")));
                gate.keep_last(TaskId(2), failure("ultimo dos", Some("ddd")));

                save_manual_verification(&mut task, &mut gate, result(outcome));

                assert_eq!(task.verify_failures, failures);
                assert_eq!(task.ready, ready);
                assert_eq!(task.verification, Some(result(outcome)));
                assert_eq!(gate.take_held(TaskId(1)), held);
                assert!(gate.holds(TaskId(2)));
                assert_eq!(gate.take_last(TaskId(1)), last);
                assert_eq!(
                    gate.take_last(TaskId(2)),
                    Some(failure("ultimo dos", Some("ddd")))
                );
            }
        }
    }

    #[test]
    fn save_manual_verification_conserva_una_revision_retenida_al_pasar() {
        let passed = Verification {
            outcome: VerifyOutcome::Passed,
            head: Some("abc".into()),
            finished: 10,
            steps: Vec::new(),
        };
        let mut task = Task::new(TaskId(1), "T".into(), String::new(), 1);
        task.verify_failures = 2;
        let mut gate = Gate::default();
        gate.hold_review(TaskId(1));
        gate.keep_last(
            TaskId(1),
            Failure {
                message: "ultimo fallo".into(),
                head: Some("bbb".into()),
            },
        );

        save_manual_verification(&mut task, &mut gate, passed.clone());

        assert_eq!(task.verify_failures, 0);
        assert_eq!(task.verification, Some(passed));
        assert!(gate.holds_review(TaskId(1)));
        assert_eq!(gate.take_last(TaskId(1)), None);
    }

    #[test]
    fn end_head_usa_el_commit_de_done_y_el_arbol_para_otros_finales() {
        let tree_with_head = clean_tree("tree123");
        let tree_without_head = TreeState {
            head: None,
            dirty: false,
            edited: false,
        };
        let done_with_head = VerifyEnd::Done {
            verification: Verification {
                outcome: VerifyOutcome::Failed,
                head: Some("done456".into()),
                finished: 10,
                steps: Vec::new(),
            },
            outputs: Vec::new(),
        };
        let done_without_head = VerifyEnd::Done {
            verification: Verification {
                outcome: VerifyOutcome::Failed,
                head: None,
                finished: 10,
                steps: Vec::new(),
            },
            outputs: Vec::new(),
        };

        assert_eq!(
            end_head(&done_with_head, Some(&tree_with_head)).as_deref(),
            Some("done456")
        );
        assert_eq!(end_head(&done_with_head, None).as_deref(), Some("done456"));
        assert_eq!(end_head(&done_without_head, Some(&tree_with_head)), None);

        for other in [
            VerifyEnd::AlreadyPassed,
            VerifyEnd::Dirty,
            VerifyEnd::Changed,
            VerifyEnd::Unreadable("sin git".into()),
        ] {
            assert_eq!(
                end_head(&other, Some(&tree_with_head)).as_deref(),
                Some("tree123")
            );
            assert_eq!(end_head(&other, Some(&tree_without_head)), None);
            assert_eq!(end_head(&other, None), None);
        }
    }

    #[test]
    fn verify_ops_compare_no_se_cancela_con_take_run_commands_pero_si_con_take_commands() {
        let mut ops = VerifyOps::default();
        ops.commands.insert(1, VerifyCommandKind::Tree(TaskId(10)));
        ops.commands.insert(2, VerifyCommandKind::Step(TaskId(10)));
        ops.commands
            .insert(3, VerifyCommandKind::Compare(TaskId(10)));
        ops.commands
            .insert(4, VerifyCommandKind::Compare(TaskId(20)));

        assert!(ops.is_comparing(TaskId(10)));
        assert!(ops.is_comparing(TaskId(20)));
        assert!(!ops.is_comparing(TaskId(30)));

        let mut run = ops.take_run_commands(TaskId(10));
        run.sort_unstable();
        assert_eq!(run, vec![1, 2]);
        assert!(ops.has_command(3));
        assert!(ops.is_comparing(TaskId(10)));

        assert_eq!(ops.take_commands(TaskId(10)), vec![3]);
        assert!(!ops.has_command(3));
        assert!(!ops.is_comparing(TaskId(10)));
        assert!(ops.is_comparing(TaskId(20)));
    }

    #[test]
    fn verify_ops_waiting_path_conserva_dos_tareas_y_quita_solo_la_cancelada() {
        let mut ops = VerifyOps::default();
        let paso1 = VerifyAction::RunStep {
            task: TaskId(1),
            index: 0,
            command: cmd("Tests", "cargo test"),
        };
        let paso2 = VerifyAction::RunStep {
            task: TaskId(2),
            index: 1,
            command: cmd("Lint", "cargo clippy"),
        };

        ops.defer_for_path(paso1.clone());
        ops.defer_for_path(paso2.clone());
        ops.drop_waiting_path(TaskId(1));

        assert_eq!(ops.take_waiting_path(), vec![paso2.clone()]);
        assert!(ops.take_waiting_path().is_empty());

        ops.defer_for_path(paso1.clone());
        ops.defer_for_path(paso2.clone());
        assert_eq!(ops.take_waiting_path(), vec![paso1, paso2]);
        assert!(ops.take_waiting_path().is_empty());
    }
}
