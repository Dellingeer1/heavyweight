use std::collections::HashMap;
use std::time::{Duration, Instant};

use hw_core::ci::{CheckReport, JobRef, ci_message, clean_job_log, job_ref};
use hw_core::pr::{CheckState, PrCheck};
use hw_core::verify::parse_tree_state;
use hw_core::{PaneId, PrPhase, PrStatus, Task, TaskId, TaskStatus};
use hw_term::CommandSpec;

use crate::App;
use crate::note_send::{AckStep, ack_step, paste_and_submit};
use crate::pr_status::PR_REFRESH_MIN;
use crate::task_launch::{StepResult, git_env};
use crate::verify::{HeldDelivery, held_delivery};
use crate::verify_gate::{Delivery, delivery};

const SHORT_WAIT: Duration = Duration::from_secs(10);
const MAX_SHORT_WAITS: u32 = 3;
const CI_LOG_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_CI_LOG_CHECKS: usize = 3;

const WAIT_SCRIPT: &str = r#"url=$1 plazo=$2 reciente=$3 modo=$4
pendientes() {
  gh pr checks "$url" --json bucket --jq 'map(select(.bucket == "pending")) | length' 2>/dev/null
}
terminados() {
  [ "$(pendientes)" = 0 ] || return 1
  [ -n "$reciente" ] || return 0
  reciente=
  sleep 10
  [ "$(pendientes)" = 0 ]
}
escuchar() {
  {
    sh -c 'echo "$$"; exec gh event listen --resource "$1" --event "$2" --timeout "$3" 2>&1 >/dev/null' sh "$url" \
      com.github.pull_request.check_suite.status.changed.v1,com.github.pull_request.state.changed.v1 "$plazo"
    echo "fin $?"
  } | {
    read -r oyente
    while read -r linea; do
      case $linea in
        'fin 0' | 'fin 8') exit 0 ;;
        'fin '*) exit 1 ;;
        'Changes made'*) continue ;;
      esac
      kill -0 "$oyente" 2>/dev/null || continue
      if terminados; then
        kill "$oyente" 2>/dev/null
        exit 0
      fi
    done
    exit 1
  }
}
[ "$modo" = consulta ] || { escuchar && exit 0; }
if [ -n "$reciente" ]; then
  for _ in 1 2 3 4 5 6; do
    [ -z "$(pendientes)" ] || break
    sleep 20
  done
  terminados && exit 0
fi
gh pr checks "$url" --watch --interval 30 >/dev/null 2>&1
exit 0"#;

pub(crate) fn wait_spec(
    url: &str,
    fresh: bool,
    poll: bool,
    mut env: Vec<(String, String)>,
) -> CommandSpec {
    env.push(("GH_PROMPT_DISABLED".to_string(), "1".to_string()));
    env.push(("GH_NO_UPDATE_NOTIFIER".to_string(), "1".to_string()));
    CommandSpec {
        program: "/bin/sh".to_string(),
        args: vec![
            "-c".to_string(),
            WAIT_SCRIPT.to_string(),
            "sh".to_string(),
            url.to_string(),
            if fresh { "2m" } else { "1h" }.to_string(),
            if fresh { "1" } else { "" }.to_string(),
            if poll { "consulta" } else { "eventos" }.to_string(),
        ],
        cwd: None,
        env,
        timeout: None,
    }
}

fn log_spec(job: &JobRef, mut env: Vec<(String, String)>) -> CommandSpec {
    env.push(("GH_PROMPT_DISABLED".to_string(), "1".to_string()));
    CommandSpec {
        program: "gh".to_string(),
        args: hw_core::ci::log_args(job),
        cwd: None,
        env,
        timeout: Some(CI_LOG_TIMEOUT),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CiFailure {
    pub(crate) head: String,
    pub(crate) attempt: Option<u32>,
    pub(crate) checks: Vec<PrCheck>,
    pub(crate) logs: Vec<Option<String>>,
    pub(crate) command: Option<u64>,
    pub(crate) ready: bool,
    pub(crate) compared: bool,
    pub(crate) notified: bool,
}

impl CiFailure {
    fn next_log_job(&mut self, pr_url: Option<&str>) -> Option<JobRef> {
        while let Some(check) = self.checks.get(self.logs.len()) {
            if self.logs.len() < MAX_CI_LOG_CHECKS
                && let Some(job) = pr_url.and_then(|url| job_ref(&check.url, url))
            {
                return Some(job);
            }
            self.logs.push(None);
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SentCi {
    pub(crate) pane: PaneId,
    pub(crate) ready: Option<u64>,
    pub(crate) failures: u32,
}

#[derive(Default)]
pub(crate) struct CiOps {
    waiting: HashMap<TaskId, (u64, Instant)>,
    short_waits: HashMap<TaskId, (u32, Instant)>,
    pub(crate) failures: HashMap<TaskId, CiFailure>,
    pub(crate) sent_to: HashMap<TaskId, SentCi>,
    pub(crate) confirm: Option<(TaskId, PaneId)>,
}

impl CiOps {
    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.waiting.values().any(|&(cmd_id, _)| cmd_id == id)
            || self.failures.values().any(|f| f.command == Some(id))
    }

    pub(crate) fn failure_command(&self, command: u64) -> Option<TaskId> {
        self.failures
            .iter()
            .find_map(|(&id, failure)| (failure.command == Some(command)).then_some(id))
    }

    pub(crate) fn drop_command(&mut self, command: u64) {
        self.waiting.retain(|_, &mut (cmd_id, _)| cmd_id != command);
        for failure in self.failures.values_mut() {
            if failure.command == Some(command) {
                failure.command = None;
            }
        }
    }

    pub(crate) fn holds_failure(&self, id: TaskId) -> bool {
        self.failures.contains_key(&id)
    }

    pub(crate) fn is_waiting(&self, task: TaskId) -> bool {
        self.waiting.contains_key(&task)
    }

    pub(crate) fn begin(&mut self, task: TaskId, command: u64, now: Instant) {
        self.waiting.insert(task, (command, now));
    }

    pub(crate) fn end(&mut self, command: u64, now: Instant) -> Option<TaskId> {
        let task = self
            .waiting
            .iter()
            .find_map(|(&task, &(cmd_id, _))| (cmd_id == command).then_some(task))?;
        let (_, started) = self.waiting.remove(&task)?;
        if now.saturating_duration_since(started) < SHORT_WAIT {
            let count = self
                .short_waits
                .get(&task)
                .map_or(0, |&(n, _)| n)
                .saturating_add(1);
            self.short_waits.insert(task, (count, now));
        } else {
            self.short_waits.remove(&task);
        }
        Some(task)
    }

    pub(crate) fn can_wait(&self, task: TaskId, now: Instant) -> bool {
        if self.is_waiting(task) {
            return false;
        }
        if let Some(&(count, last)) = self.short_waits.get(&task)
            && count >= MAX_SHORT_WAITS
            && now.saturating_duration_since(last) < PR_REFRESH_MIN
        {
            return false;
        }
        true
    }

    pub(crate) fn take(&mut self, task: TaskId) -> Vec<u64> {
        self.short_waits.remove(&task);
        self.sent_to.remove(&task);
        if self.confirm.is_some_and(|(id, _)| id == task) {
            self.confirm = None;
        }
        let mut commands = Vec::new();
        if let Some((id, _)) = self.waiting.remove(&task) {
            commands.push(id);
        }
        if let Some(id) = self.failures.remove(&task).and_then(|f| f.command) {
            commands.push(id);
        }
        commands
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CiStep {
    Stop,
    Wait { poll: bool },
    Settled,
    Ignore,
}

pub(crate) fn ci_step(status: &PrStatus, watching: bool, settles: bool) -> CiStep {
    if status.phase != PrPhase::Open {
        return CiStep::Stop;
    }
    if !settles {
        return CiStep::Ignore;
    }
    if status.is_running() {
        return CiStep::Wait {
            poll: status.waits_on_external(),
        };
    }
    if watching {
        CiStep::Settled
    } else {
        CiStep::Ignore
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CiEnd {
    Nothing,
    Passed,
    Person { message: String, failures: u32 },
    Agent { attempt: u32 },
}

pub(crate) fn ci_end(
    status: &PrStatus,
    title: &str,
    sent: Option<&str>,
    failures: u32,
    attempts: u32,
) -> CiEnd {
    if status.list.is_empty() {
        return CiEnd::Nothing;
    }
    if status.failed_checks().next().is_some() {
        if sent == Some(status.head.as_str()) {
            return CiEnd::Nothing;
        }
        let limit = attempts.max(1);
        let next = failures.saturating_add(1).min(limit);
        if next >= limit {
            let message = if next == 1 {
                format!("El CI falló en «{title}»: ya no vuelve solo al agente")
            } else {
                format!(
                    "El CI falló {next} veces seguidas en «{title}»: ya no vuelve solo al agente"
                )
            };
            return CiEnd::Person {
                message,
                failures: next,
            };
        }
        return CiEnd::Agent { attempt: next };
    }
    if let Some(check) = status
        .list
        .iter()
        .find(|c| matches!(c.state, CheckState::Cancelled | CheckState::ActionRequired))
    {
        let reason = match check.state {
            CheckState::Cancelled => "fue cancelado",
            CheckState::ActionRequired => "pide una acción tuya",
            _ => unreachable!(),
        };
        return CiEnd::Person {
            message: format!("El CI de «{title}» te necesita: {} {reason}", check.label()),
            failures,
        };
    }
    CiEnd::Passed
}

impl App {
    pub(crate) fn watch_new_ci(&mut self, id: TaskId) {
        if self.session.task(id).and_then(|t| t.pr.as_ref()).is_none() {
            return;
        }
        for cmd in self.ci.take(id) {
            self.reactor.cancel_command(cmd);
        }
        if let Some(task) = self.session.task_mut(id) {
            task.ci_watching = true;
        }
        self.schedule_save();
        self.start_ci_wait(id, true, false);
    }

    fn start_ci_wait(&mut self, id: TaskId, fresh: bool, poll: bool) {
        let now = Instant::now();
        if !self.ci.can_wait(id, now) {
            return;
        }
        let Some(url) = self
            .session
            .task(id)
            .and_then(|t| t.pr.as_ref())
            .map(|pr| pr.url.clone())
        else {
            return;
        };
        let cmd_id = self.next_command_id();
        self.ci.begin(id, cmd_id, now);
        let env = git_env(&self.launches.effective_path());
        self.reactor
            .run_command(cmd_id, wait_spec(&url, fresh, poll, env));
    }

    pub(crate) fn ci_command_done(&mut self, command: u64, result: StepResult) {
        if result.cancelled {
            self.ci.drop_command(command);
            return;
        }
        if let Some(id) = self.ci.end(command, Instant::now()) {
            self.recheck_pr(id);
            return;
        }
        let Some(id) = self.ci.failure_command(command) else {
            return;
        };
        let is_ready = {
            let Some(failure) = self.ci.failures.get_mut(&id) else {
                return;
            };
            failure.command = None;
            failure.ready
        };
        if !is_ready {
            let log = if result.ok() {
                Some(clean_job_log(&result.stdout))
            } else {
                let first_line = result
                    .stderr
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .unwrap_or("");
                log::debug!("gh run view falló para tarea {}: {first_line}", id.0);
                None
            };
            if let Some(failure) = self.ci.failures.get_mut(&id) {
                failure.logs.push(log);
            }
            self.next_ci_log(id);
            return;
        }
        let tree = result
            .ok()
            .then(|| parse_tree_state(&result.stdout))
            .flatten();
        if let Some(state) = &tree {
            self.remember_tree(id, state.clone());
        } else if !result.ok() {
            let first_line = result
                .stderr
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("");
            log::debug!(
                "comparación de árbol CI falló para tarea {}: {first_line}",
                id.0
            );
        }
        let matches = self.ci.failures.get(&id).is_some_and(|failure| {
            tree.as_ref()
                .and_then(|t| t.head.as_deref())
                .is_some_and(|head| head == failure.head)
        });
        if matches {
            if let Some(failure) = self.ci.failures.get_mut(&id) {
                failure.compared = true;
            }
            self.deliver_ci(id);
        } else {
            log::info!(
                "fallo de CI descartado para tarea {}: HEAD distinto o no se pudo leer",
                id.0
            );
            self.ci.failures.remove(&id);
        }
    }

    pub(crate) fn ci_status_read(&mut self, id: TaskId, settles: bool) {
        let Some(status) = self.pr_states.get(id) else {
            return;
        };
        let watching = self.session.task(id).is_some_and(|t| t.ci_watching);
        match ci_step(status, watching, settles) {
            CiStep::Stop => self.stop_ci(id),
            CiStep::Wait { poll } => {
                if let Some(task) = self.session.task_mut(id)
                    && !task.ci_watching
                {
                    task.ci_watching = true;
                    self.schedule_save();
                }
                self.start_ci_wait(id, false, poll);
            }
            CiStep::Settled => {
                let end = self.session.task(id).map(|task| {
                    (
                        task.title.clone(),
                        ci_end(
                            status,
                            &task.title,
                            task.ci_sent.as_deref(),
                            task.ci_failures,
                            self.config.tasks.verify_attempts as u32,
                        ),
                    )
                });
                let mut save = false;
                if let Some(task) = self.session.task_mut(id)
                    && task.ci_watching
                {
                    task.ci_watching = false;
                    save = true;
                }
                if let Some((title, end)) = end {
                    match end {
                        CiEnd::Nothing => {}
                        CiEnd::Passed => {
                            if let Some(task) = self.session.task_mut(id)
                                && (task.ci_failures != 0 || task.ci_sent.is_some())
                            {
                                task.ci_failures = 0;
                                task.ci_sent = None;
                                save = true;
                            }
                        }
                        CiEnd::Person { message, failures } => {
                            if let Some(task) = self.session.task_mut(id)
                                && task.ci_failures != failures
                            {
                                task.ci_failures = failures;
                                save = true;
                            }
                            self.toast(message);
                        }
                        CiEnd::Agent { attempt } => {
                            if self.task_agent_pane(id).is_none() {
                                self.toast(format!(
                                    "El CI falló en «{title}» y el agente no está abierto: envíaselo desde la ficha"
                                ));
                            } else {
                                self.start_ci_failure(id, Some(attempt));
                            }
                        }
                    }
                }
                if save {
                    self.schedule_save();
                }
            }
            CiStep::Ignore => {}
        }
    }

    fn start_ci_failure(&mut self, id: TaskId, attempt: Option<u32>) {
        let Some((head, checks)) = self.pr_states.get(id).map(|status| {
            (
                status.head.clone(),
                status.failed_checks().cloned().collect::<Vec<_>>(),
            )
        }) else {
            return;
        };
        if checks.is_empty() {
            return;
        }
        if let Some(prev) = self.ci.failures.remove(&id).and_then(|f| f.command) {
            self.reactor.cancel_command(prev);
        }
        self.ci.failures.insert(
            id,
            CiFailure {
                head,
                attempt,
                checks,
                logs: Vec::new(),
                command: None,
                ready: false,
                compared: false,
                notified: false,
            },
        );
        self.next_ci_log(id);
    }

    fn next_ci_log(&mut self, id: TaskId) {
        let pr_url = self
            .session
            .task(id)
            .and_then(|t| t.pr.as_ref())
            .map(|pr| pr.url.clone());
        let job = {
            let Some(failure) = self.ci.failures.get_mut(&id) else {
                return;
            };
            failure.next_log_job(pr_url.as_deref())
        };
        if let Some(job) = job {
            let cmd_id = self.next_command_id();
            if let Some(failure) = self.ci.failures.get_mut(&id) {
                failure.command = Some(cmd_id);
            }
            let env = git_env(&self.launches.effective_path());
            self.reactor.run_command_tail(cmd_id, log_spec(&job, env));
        } else {
            if let Some(failure) = self.ci.failures.get_mut(&id) {
                failure.ready = true;
            }
            self.deliver_ci(id);
        }
    }

    pub(crate) fn deliver_ci(&mut self, id: TaskId) {
        let Some((attempt, compared)) = self
            .ci
            .failures
            .get(&id)
            .filter(|f| f.ready && f.command.is_none())
            .map(|f| (f.attempt, f.compared))
        else {
            return;
        };
        if self.verify_gate.holds(id)
            || self.reviewer.is_active(id)
            || (self.verify.runs.is_active(id) && !self.verify.is_manual(id))
        {
            if let Some(failure) = self.ci.failures.get_mut(&id) {
                failure.compared = false;
            }
            return;
        }
        let agent = self.task_agent_pane(id);
        let step = delivery(agent);
        let (has_foreground, bracketed, draft) = match step {
            Delivery::Write(pane) => self.pane_delivery_flags(pane),
            Delivery::Later | Delivery::Unreported | Delivery::Lost => (false, false, false),
        };
        match held_delivery(step, has_foreground, bracketed, draft) {
            HeldDelivery::Keep => {
                if let Some(failure) = self.ci.failures.get_mut(&id) {
                    failure.compared = false;
                }
            }
            HeldDelivery::Drop => {
                self.ci.failures.remove(&id);
                self.toast(
                    "El agente se cerró sin recibir el fallo del CI: envíaselo desde la ficha",
                );
            }
            HeldDelivery::Draft => {
                if let Some(failure) = self.ci.failures.get_mut(&id)
                    && !failure.notified
                {
                    failure.notified = true;
                    self.toast(
                        "El CI falló y el agente no lo sabe: hay un mensaje sin enviar en su terminal",
                    );
                }
            }
            HeldDelivery::Unreported => {
                if attempt.is_none() {
                    if let Some((pane, _, _)) = agent {
                        let (has_foreground, bracketed, _) = self.pane_delivery_flags(pane);
                        if has_foreground && bracketed {
                            self.write_ci_failure(id, pane);
                        } else {
                            self.ci.failures.remove(&id);
                            self.toast("El agente todavía no acepta texto: inténtalo de nuevo");
                        }
                    } else {
                        self.ci.failures.remove(&id);
                    }
                } else {
                    self.ci.failures.remove(&id);
                    if let Some(title) = self.session.task(id).map(|t| t.title.clone()) {
                        self.toast(format!(
                            "El CI falló en «{title}», pero el agente no avisa cuándo termina: envíaselo desde la ficha"
                        ));
                    }
                }
            }
            HeldDelivery::Write(pane) => {
                if attempt.is_none() || compared {
                    self.write_ci_failure(id, pane);
                } else {
                    match self.task_active_workdir(id) {
                        Ok(cwd) => {
                            let cmd_id = self.next_command_id();
                            if let Some(failure) = self.ci.failures.get_mut(&id) {
                                failure.command = Some(cmd_id);
                            }
                            let spec = self.tree_state_spec(cwd);
                            self.reactor.run_command(cmd_id, spec);
                        }
                        Err(err) => {
                            log::info!("fallo de CI descartado para tarea {}: {err}", id.0);
                            self.ci.failures.remove(&id);
                        }
                    }
                }
            }
        }
    }

    fn write_ci_failure(&mut self, id: TaskId, pane: PaneId) {
        let Some(failure) = self.ci.failures.remove(&id) else {
            return;
        };
        let labels: Vec<String> = failure.checks.iter().map(PrCheck::label).collect();
        let reports: Vec<CheckReport<'_>> = failure
            .checks
            .iter()
            .enumerate()
            .map(|(i, check)| CheckReport {
                label: &labels[i],
                url: &check.url,
                log: failure.logs.get(i).and_then(Option::as_deref),
            })
            .collect();
        let limit = (self.config.tasks.verify_attempts as u32).max(1);
        let failures = self.session.task(id).map_or(0, |task| task.ci_failures);
        let attempt = failure.attempt.map(|_| (failures + 1).min(limit));
        let message = ci_message(&failure.head, &reports, attempt.map(|n| (n, limit)));

        self.scroll_to_bottom(pane);
        self.reactor.write(pane, paste_and_submit(&message));
        self.verify_gate.mark_written(id);
        if let Some(task) = self.session.task_mut(id) {
            self.ci.sent_to.insert(
                id,
                SentCi {
                    pane,
                    ready: task.ready,
                    failures: task.ci_failures,
                },
            );
            task.clear_ready();
            task.ci_sent = Some(failure.head);
            task.ci_failures = attempt.unwrap_or(0);
        }
        self.schedule_save();
        self.check_task_waiters();
        self.needs_redraw = true;
        self.toast("El agente recibió el fallo del CI");
    }

    pub(crate) fn ci_agent_changed(&mut self, pane: PaneId) {
        if self.ci.confirm.is_some_and(|(_, p)| p == pane) {
            self.ci.confirm = None;
        }
        let state = self
            .panes
            .get(&pane)
            .and_then(|pu| pu.agent.as_ref())
            .map(|a| a.state);
        match ack_step(state) {
            AckStep::Received => {
                self.ci.sent_to.retain(|_, sent| sent.pane != pane);
            }
            AckStep::Lost => {
                let mut lost = Vec::new();
                self.ci.sent_to.retain(|&id, &mut sent| {
                    if sent.pane == pane {
                        lost.push((id, sent));
                        false
                    } else {
                        true
                    }
                });
                if !lost.is_empty() {
                    for (id, sent) in lost {
                        self.verify_gate.take_written(id);
                        if let Some(task) = self.session.task_mut(id) {
                            task.ready = sent.ready;
                            task.ci_failures = sent.failures;
                            task.ci_sent = None;
                        }
                    }
                    self.schedule_save();
                    self.check_task_waiters();
                    self.needs_redraw = true;
                    self.toast(
                        "El agente se cerró sin recibir el fallo del CI: envíaselo desde la ficha",
                    );
                }
            }
            AckStep::Waiting => {}
        }
    }

    pub(crate) fn request_ci_send(&mut self, id: TaskId) {
        if self.session.task(id).is_none_or(Task::is_closed) || self.ci.holds_failure(id) {
            return;
        }
        let Some(status) = self.pr_states.get(id) else {
            return;
        };
        if status.is_running() || status.failed_checks().next().is_none() {
            return;
        }
        let agent = self.task_agent_pane(id);
        match delivery(agent) {
            Delivery::Lost => {
                self.ci.confirm = None;
                self.toast(
                    "La tarea no tiene un agente activo: inícialo para enviar el fallo del CI",
                );
            }
            Delivery::Unreported => {
                let Some((pane, _, _)) = agent else {
                    return;
                };
                if self.ci.confirm == Some((id, pane)) {
                    self.ci.confirm = None;
                    self.start_ci_failure(id, None);
                } else {
                    self.ci.confirm = Some((id, pane));
                    self.toast(
                        "No se puede confirmar que el agente esté listo. Revisa su terminal y pulsa i otra vez para enviar",
                    );
                }
            }
            Delivery::Later => {
                self.ci.confirm = None;
                self.toast("El fallo del CI se enviará cuando el agente termine su turno");
                self.start_ci_failure(id, None);
            }
            Delivery::Write(_) => {
                self.ci.confirm = None;
                self.start_ci_failure(id, None);
            }
        }
    }

    pub(crate) fn stop_ci(&mut self, id: TaskId) {
        for cmd in self.ci.take(id) {
            self.reactor.cancel_command(cmd);
        }
        if let Some(task) = self.session.task_mut(id)
            && task.ci_watching
        {
            task.ci_watching = false;
            self.schedule_save();
        }
    }

    pub(crate) fn open_task_check(&self, id: TaskId, index: usize) {
        if let Some(url) = self
            .pr_states
            .get(id)
            .and_then(|status| status.list.get(index))
            .map(|check| check.url.as_str())
            .filter(|url| !url.is_empty())
        {
            crate::macos::open_url(url);
        }
    }

    pub(crate) fn resume_ci(&mut self) {
        let ids: Vec<TaskId> = self
            .session
            .workspaces
            .iter()
            .flat_map(|ws| ws.tasks.iter())
            .filter(|t| t.status == TaskStatus::WithPr && t.pr.is_some() && t.ci_watching)
            .map(|t| t.id)
            .collect();
        for id in ids {
            self.recheck_pr(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};
    use std::sync::atomic::{AtomicU64, Ordering};

    use hw_core::PrChecks;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("hw-ci-test-{label}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn run_spec(spec: &CommandSpec) -> Output {
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args);
        if let Some(cwd) = &spec.cwd {
            cmd.current_dir(cwd);
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }

    fn status_with(phase: PrPhase, list: Vec<PrCheck>) -> PrStatus {
        PrStatus {
            phase,
            draft: false,
            checks: PrChecks::None,
            list,
            changes_requested: false,
            approved: false,
            conflict: false,
            head: "abc".to_string(),
        }
    }

    fn check(state: CheckState, external: bool) -> PrCheck {
        PrCheck {
            name: "ci".to_string(),
            workflow: String::new(),
            state,
            url: String::new(),
            external,
        }
    }

    #[test]
    fn ci_step_cubre_todos_los_casos() {
        let running_internal = status_with(PrPhase::Open, vec![check(CheckState::Running, false)]);
        let running_external = status_with(
            PrPhase::Open,
            vec![
                check(CheckState::Running, false),
                check(CheckState::Running, true),
            ],
        );
        let passed = status_with(PrPhase::Open, vec![check(CheckState::Passed, false)]);
        let closed = status_with(PrPhase::Closed, vec![check(CheckState::Running, false)]);
        let merged = status_with(PrPhase::Merged, vec![check(CheckState::Passed, false)]);

        assert_eq!(ci_step(&closed, true, true), CiStep::Stop);
        assert_eq!(ci_step(&closed, false, false), CiStep::Stop);
        assert_eq!(ci_step(&merged, true, true), CiStep::Stop);
        assert_eq!(ci_step(&merged, false, false), CiStep::Stop);

        assert_eq!(ci_step(&running_internal, true, false), CiStep::Ignore);
        assert_eq!(ci_step(&running_external, false, false), CiStep::Ignore);
        assert_eq!(ci_step(&passed, true, false), CiStep::Ignore);

        assert_eq!(
            ci_step(&running_internal, false, true),
            CiStep::Wait { poll: false }
        );
        assert_eq!(
            ci_step(&running_internal, true, true),
            CiStep::Wait { poll: false }
        );
        assert_eq!(
            ci_step(&running_external, false, true),
            CiStep::Wait { poll: true }
        );

        assert_eq!(ci_step(&passed, true, true), CiStep::Settled);
        assert_eq!(ci_step(&passed, false, true), CiStep::Ignore);
    }

    #[test]
    fn ci_ops_empieza_termina_frena_reinicia_vence_y_olvida() {
        let mut ops = CiOps::default();
        let t1 = TaskId(1);
        let t2 = TaskId(2);
        let t0 = Instant::now();

        assert!(ops.can_wait(t1, t0));
        assert!(!ops.is_waiting(t1));
        assert!(!ops.has_command(10));
        assert_eq!(ops.end(10, t0), None);
        assert!(ops.take(t1).is_empty());

        ops.begin(t1, 10, t0);
        assert!(ops.is_waiting(t1));
        assert!(ops.has_command(10));
        assert!(!ops.has_command(11));
        assert!(!ops.can_wait(t1, t0));
        assert!(ops.can_wait(t2, t0));

        assert_eq!(ops.end(10, t0 + Duration::from_secs(2)), Some(t1));
        assert!(!ops.is_waiting(t1));
        assert!(!ops.has_command(10));
        assert!(ops.can_wait(t1, t0 + Duration::from_secs(2)));

        let t_a = t0 + Duration::from_secs(3);
        ops.begin(t1, 11, t_a);
        assert_eq!(ops.end(11, t_a + Duration::from_secs(5)), Some(t1));
        assert!(ops.can_wait(t1, t_a + Duration::from_secs(5)));

        let t_b = t_a + Duration::from_secs(6);
        ops.begin(t1, 12, t_b);
        let t_third_end = t_b + Duration::from_secs(9);
        assert_eq!(ops.end(12, t_third_end), Some(t1));
        assert!(!ops.can_wait(t1, t_third_end));
        assert!(!ops.can_wait(t1, t_third_end + PR_REFRESH_MIN - Duration::from_secs(1)));
        assert!(ops.can_wait(t1, t_third_end + PR_REFRESH_MIN));

        let t_after = t_third_end + PR_REFRESH_MIN;
        ops.begin(t1, 13, t_after);
        assert_eq!(ops.end(13, t_after + SHORT_WAIT), Some(t1));
        assert!(ops.can_wait(t1, t_after + SHORT_WAIT));

        let t_c = t_after + SHORT_WAIT + Duration::from_secs(1);
        ops.begin(t1, 14, t_c);
        assert_eq!(ops.end(14, t_c + Duration::from_secs(1)), Some(t1));
        ops.begin(t1, 15, t_c + Duration::from_secs(2));
        assert_eq!(ops.end(15, t_c + Duration::from_secs(3)), Some(t1));
        assert!(ops.can_wait(t1, t_c + Duration::from_secs(3)));

        ops.begin(t1, 16, t_c + Duration::from_secs(4));
        let t_blocked = t_c + Duration::from_secs(5);
        assert_eq!(ops.end(16, t_blocked), Some(t1));
        assert!(!ops.can_wait(t1, t_blocked));

        assert!(ops.take(t1).is_empty());
        assert!(ops.can_wait(t1, t_blocked));

        ops.begin(t1, 17, t_blocked);
        assert_eq!(ops.take(t1), vec![17]);
        assert!(!ops.is_waiting(t1));
        assert!(!ops.has_command(17));
        assert!(ops.can_wait(t1, t_blocked));
    }

    fn named_check(workflow: &str, name: &str, state: CheckState) -> PrCheck {
        PrCheck {
            name: name.to_string(),
            workflow: workflow.to_string(),
            state,
            url: String::new(),
            external: false,
        }
    }

    #[test]
    fn ci_end_cubre_todos_los_casos() {
        let title = "Arreglar login";

        let empty = status_with(PrPhase::Open, Vec::new());
        assert_eq!(ci_end(&empty, title, None, 0, 3), CiEnd::Nothing);

        let passed = status_with(
            PrPhase::Open,
            vec![
                check(CheckState::Passed, false),
                check(CheckState::Skipped, false),
            ],
        );
        assert_eq!(ci_end(&passed, title, None, 0, 3), CiEnd::Passed);

        let failed = status_with(
            PrPhase::Open,
            vec![
                check(CheckState::Failed, false),
                check(CheckState::Passed, false),
            ],
        );
        assert_eq!(
            ci_end(&failed, title, None, 0, 3),
            CiEnd::Agent { attempt: 1 }
        );
        assert_eq!(
            ci_end(&failed, title, None, 1, 3),
            CiEnd::Agent { attempt: 2 }
        );
        assert_eq!(
            ci_end(&failed, title, None, 2, 3),
            CiEnd::Person {
                message: format!(
                    "El CI falló 3 veces seguidas en «{title}»: ya no vuelve solo al agente"
                ),
                failures: 3,
            }
        );
        assert_eq!(
            ci_end(&failed, title, None, 5, 3),
            CiEnd::Person {
                message: format!(
                    "El CI falló 3 veces seguidas en «{title}»: ya no vuelve solo al agente"
                ),
                failures: 3,
            }
        );
        assert_eq!(
            ci_end(&failed, title, None, 0, 1),
            CiEnd::Person {
                message: format!("El CI falló en «{title}»: ya no vuelve solo al agente"),
                failures: 1,
            }
        );
        assert_eq!(
            ci_end(&failed, title, None, 0, 0),
            CiEnd::Person {
                message: format!("El CI falló en «{title}»: ya no vuelve solo al agente"),
                failures: 1,
            }
        );
        assert_eq!(ci_end(&failed, title, Some("abc"), 0, 3), CiEnd::Nothing);
        assert_eq!(
            ci_end(&failed, title, Some("otro"), 0, 3),
            CiEnd::Agent { attempt: 1 }
        );

        let mixed = status_with(
            PrPhase::Open,
            vec![
                named_check("CI", "lint", CheckState::Cancelled),
                named_check("CI", "test", CheckState::Failed),
                named_check("Deploy", "prod", CheckState::ActionRequired),
            ],
        );
        assert_eq!(
            ci_end(&mixed, title, None, 0, 3),
            CiEnd::Agent { attempt: 1 }
        );
        assert_eq!(ci_end(&mixed, title, Some("abc"), 0, 3), CiEnd::Nothing);

        let cancelled = status_with(
            PrPhase::Open,
            vec![
                named_check("", "test", CheckState::Cancelled),
                named_check("Deploy", "prod", CheckState::ActionRequired),
            ],
        );
        assert_eq!(
            ci_end(&cancelled, title, None, 2, 3),
            CiEnd::Person {
                message: format!("El CI de «{title}» te necesita: test fue cancelado"),
                failures: 2,
            }
        );

        let action_required = status_with(
            PrPhase::Open,
            vec![
                named_check("Deploy", "prod", CheckState::ActionRequired),
                named_check("", "test", CheckState::Cancelled),
            ],
        );
        assert_eq!(
            ci_end(&action_required, title, None, 1, 3),
            CiEnd::Person {
                message: format!(
                    "El CI de «{title}» te necesita: Deploy / prod pide una acción tuya"
                ),
                failures: 1,
            }
        );
    }

    #[test]
    fn ci_ops_olvida_el_fallo_y_devuelve_sus_comandos() {
        let mut ops = CiOps::default();
        let t1 = TaskId(1);
        let t2 = TaskId(2);
        let p1 = PaneId(10);
        let p2 = PaneId(20);
        let now = Instant::now();

        let failure = |command| CiFailure {
            head: "abc".to_string(),
            attempt: Some(1),
            checks: vec![check(CheckState::Failed, false)],
            logs: vec![None],
            command,
            ready: false,
            compared: false,
            notified: false,
        };

        ops.begin(t1, 11, now);
        ops.failures.insert(t1, failure(Some(21)));
        ops.sent_to.insert(
            t1,
            SentCi {
                pane: p1,
                ready: Some(100),
                failures: 1,
            },
        );
        ops.confirm = Some((t1, p1));

        ops.failures.insert(t2, failure(None));
        ops.sent_to.insert(
            t2,
            SentCi {
                pane: p2,
                ready: None,
                failures: 0,
            },
        );

        assert!(ops.holds_failure(t1));
        assert!(ops.holds_failure(t2));
        assert!(ops.has_command(11));
        assert!(ops.has_command(21));
        assert!(!ops.has_command(99));

        assert_eq!(ops.take(t1), vec![11, 21]);
        assert!(!ops.holds_failure(t1));
        assert!(!ops.is_waiting(t1));
        assert!(!ops.has_command(11));
        assert!(!ops.has_command(21));
        assert!(!ops.sent_to.contains_key(&t1));
        assert_eq!(ops.confirm, None);

        assert!(ops.holds_failure(t2));
        assert!(ops.sent_to.contains_key(&t2));

        ops.confirm = Some((t2, p2));
        ops.failures.insert(t1, failure(Some(30)));
        assert!(ops.has_command(30));
        assert_eq!(ops.take(t1), vec![30]);
        assert!(!ops.holds_failure(t1));
        assert!(!ops.has_command(30));
        assert_eq!(ops.confirm, Some((t2, p2)));

        assert!(ops.take(t2).is_empty());
        assert!(!ops.holds_failure(t2));
        assert!(!ops.sent_to.contains_key(&t2));
        assert_eq!(ops.confirm, None);
    }

    #[test]
    fn wait_spec_arma_argumentos_y_entorno() {
        let url = "https://github.com/org/repo/pull/42";
        let fresh_events = wait_spec(url, true, false, vec![("PATH".into(), "/usr/bin".into())]);
        assert_eq!(fresh_events.program, "/bin/sh");
        assert_eq!(fresh_events.cwd, None);
        assert_eq!(fresh_events.timeout, None);
        assert_eq!(
            fresh_events.args,
            vec!["-c", WAIT_SCRIPT, "sh", url, "2m", "1", "eventos"]
        );
        assert_eq!(
            fresh_events.env,
            vec![
                ("PATH".into(), "/usr/bin".into()),
                ("GH_PROMPT_DISABLED".into(), "1".into()),
                ("GH_NO_UPDATE_NOTIFIER".into(), "1".into()),
            ]
        );

        let steady_poll = wait_spec(url, false, true, Vec::new());
        assert_eq!(
            steady_poll.args,
            vec!["-c", WAIT_SCRIPT, "sh", url, "1h", "", "consulta"]
        );
        assert_eq!(
            steady_poll.env,
            vec![
                ("GH_PROMPT_DISABLED".into(), "1".into()),
                ("GH_NO_UPDATE_NOTIFIER".into(), "1".into()),
            ]
        );
    }

    #[test]
    fn wait_script_termina_enseguida_y_mata_al_oyente_cuando_no_hay_pendientes() {
        let tmp = TempDir::new("wait-script");
        let pid_file = tmp.path().join("oyente.pid");
        let fake_gh = tmp.path().join("gh");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = event ] && [ \"$2\" = listen ]; then\n  printf '%s\\n' \"$$\" > '{}'\n  printf 'Listening for events.\\n' >&2\n  exec sleep 30\nfi\nif [ \"$1\" = pr ] && [ \"$2\" = checks ]; then\n  printf '0\\n'\n  exit 0\nfi\nexit 1\n",
            pid_file.display()
        );
        std::fs::write(&fake_gh, script).unwrap();
        std::fs::set_permissions(&fake_gh, std::fs::Permissions::from_mode(0o755)).unwrap();

        let base_path = std::env::var("PATH").unwrap_or_default();
        let path_env = format!("{}:{base_path}", tmp.path().display());
        let spec = wait_spec(
            "https://github.com/org/repo/pull/1",
            false,
            false,
            vec![("PATH".into(), path_env)],
        );

        let start = Instant::now();
        let out = run_spec(&spec);
        let elapsed = start.elapsed();

        assert!(
            out.status.success(),
            "wait_script falló: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            elapsed < Duration::from_secs(5),
            "wait_script tardó demasiado: {elapsed:?}"
        );

        let pid_text = std::fs::read_to_string(&pid_file).unwrap();
        let pid = pid_text.trim();
        assert!(!pid.is_empty());

        let mut alive = true;
        for _ in 0..20 {
            let status = Command::new("/bin/kill")
                .args(["-0", pid])
                .status()
                .unwrap();
            if !status.success() {
                alive = false;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!alive, "el proceso oyente {pid} quedó vivo");
    }

    #[test]
    fn log_spec_arma_argumentos_entorno_y_limite() {
        let job = JobRef {
            repo: "github.com/org/repo".into(),
            id: "12345".into(),
        };
        let spec = log_spec(&job, vec![("PATH".into(), "/usr/bin".into())]);
        assert_eq!(spec.program, "gh");
        assert_eq!(
            spec.args,
            vec![
                "run",
                "view",
                "--job",
                "12345",
                "--log-failed",
                "-R",
                "github.com/org/repo",
            ]
        );
        assert_eq!(spec.cwd, None);
        assert_eq!(spec.timeout, Some(Duration::from_secs(60)));
        assert_eq!(
            spec.env,
            vec![
                ("PATH".into(), "/usr/bin".into()),
                ("GH_PROMPT_DISABLED".into(), "1".into()),
            ]
        );
    }

    #[test]
    fn next_log_job_pide_hasta_tres_checks_y_rellena_none_el_resto() {
        let pr_url = "https://github.com/org/repo/pull/7";
        let job_check = |name: &str, url: &str| PrCheck {
            name: name.to_string(),
            workflow: "CI".to_string(),
            state: CheckState::Failed,
            url: url.to_string(),
            external: false,
        };
        let mut failure = CiFailure {
            head: "abc1234".into(),
            attempt: Some(1),
            checks: vec![
                job_check("externo", "https://otro.test/1"),
                job_check("uno", "https://github.com/org/repo/actions/runs/10/job/101"),
                job_check("dos", "https://github.com/org/repo/actions/runs/10/job/102"),
                job_check(
                    "cuarto",
                    "https://github.com/org/repo/actions/runs/10/job/103",
                ),
            ],
            logs: Vec::new(),
            command: None,
            ready: false,
            compared: false,
            notified: false,
        };

        assert_eq!(
            failure.next_log_job(Some(pr_url)),
            Some(JobRef {
                repo: "github.com/org/repo".into(),
                id: "101".into(),
            })
        );
        assert_eq!(failure.logs, vec![None]);
        failure.logs.push(Some("error uno".into()));

        assert_eq!(
            failure.next_log_job(Some(pr_url)),
            Some(JobRef {
                repo: "github.com/org/repo".into(),
                id: "102".into(),
            })
        );
        failure.logs.push(None);

        assert_eq!(failure.next_log_job(Some(pr_url)), None);
        assert_eq!(
            failure.logs,
            vec![None, Some("error uno".into()), None, None]
        );
    }

    #[test]
    fn ci_ops_distingue_y_descarta_comandos_cancelados() {
        let mut ops = CiOps::default();
        let t1 = TaskId(1);
        let t2 = TaskId(2);
        let now = Instant::now();

        ops.begin(t1, 10, now);
        ops.failures.insert(
            t2,
            CiFailure {
                head: "abc".into(),
                attempt: Some(1),
                checks: vec![check(CheckState::Failed, false)],
                logs: Vec::new(),
                command: Some(20),
                ready: false,
                compared: false,
                notified: false,
            },
        );

        assert_eq!(ops.failure_command(10), None);
        assert_eq!(ops.failure_command(20), Some(t2));

        ops.drop_command(10);
        assert!(!ops.is_waiting(t1));
        assert!(!ops.has_command(10));
        assert!(ops.can_wait(t1, now));

        ops.drop_command(20);
        assert!(!ops.has_command(20));
        assert_eq!(ops.failure_command(20), None);
        assert!(ops.holds_failure(t2));
        assert_eq!(ops.failures[&t2].command, None);
    }
}
