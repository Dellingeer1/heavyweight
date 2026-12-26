use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use hw_core::{AgentStatus, PrPhase, PrStatus, Task, TaskId, TaskStatus, git};
use hw_term::CommandSpec;

use crate::App;
use crate::close_guard::PendingClose;
use crate::task_close::{CloseKind, error_detail};
use crate::task_launch::{StepResult, git_env};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MergeStep {
    Status,
    Head,
    View,
    Ready,
    Merge,
    Confirm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MergeNext {
    Run(MergeStep),
    Merged,
    Queued,
    Fail(String),
}

pub(crate) struct MergeState {
    worktree: PathBuf,
    url: String,
    number: u64,
    dirty: bool,
    head: String,
    readied: bool,
}

#[derive(Default)]
pub(crate) struct MergeOps {
    in_flight: HashMap<u64, (TaskId, MergeStep)>,
    tasks: HashMap<TaskId, MergeState>,
}

impl MergeOps {
    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.in_flight.contains_key(&id)
    }

    pub(crate) fn is_merging(&self, task_id: TaskId) -> bool {
        self.tasks.contains_key(&task_id)
    }
}

pub(crate) fn merge_next(step: MergeStep, r: &StepResult, state: &mut MergeState) -> MergeNext {
    match step {
        MergeStep::Status => {
            if !r.ok() {
                MergeNext::Fail("No se pudo leer el estado del worktree".to_string())
            } else {
                state.dirty = git::has_changes(&r.stdout);
                MergeNext::Run(MergeStep::Head)
            }
        }
        MergeStep::Head => {
            let trimmed = r.stdout.trim();
            if !r.ok() || trimmed.is_empty() {
                MergeNext::Fail("No se pudo leer el commit de la rama".to_string())
            } else {
                state.head = trimmed.to_string();
                MergeNext::Run(MergeStep::View)
            }
        }
        MergeStep::View => {
            if !r.ok() {
                return MergeNext::Fail(format!("No se pudo leer el PR: {}", error_detail(r)));
            }
            let Some(status) = hw_core::pr::parse_status(&r.stdout) else {
                return MergeNext::Fail(
                    "No se pudo leer el PR: respuesta inesperada de gh".to_string(),
                );
            };
            if let Some(reason) = status.merge_block(&state.head, state.dirty) {
                return MergeNext::Fail(reason.to_string());
            }
            if status.draft {
                MergeNext::Run(MergeStep::Ready)
            } else {
                MergeNext::Run(MergeStep::Merge)
            }
        }
        MergeStep::Ready => {
            if !r.ok() {
                MergeNext::Fail(format!(
                    "No se pudo quitar el borrador: {}",
                    error_detail(r)
                ))
            } else {
                state.readied = true;
                MergeNext::Run(MergeStep::Merge)
            }
        }
        MergeStep::Merge => {
            if !r.ok() {
                let detalle = error_detail(r);
                let msg = if state.readied {
                    format!("El PR ya no es borrador, pero no se pudo mergear: {detalle}")
                } else {
                    format!("No se pudo mergear: {detalle}")
                };
                MergeNext::Fail(msg)
            } else {
                MergeNext::Run(MergeStep::Confirm)
            }
        }
        MergeStep::Confirm => {
            if r.ok()
                && hw_core::pr::parse_status(&r.stdout).is_some_and(|s| s.phase == PrPhase::Merged)
            {
                MergeNext::Merged
            } else {
                MergeNext::Queued
            }
        }
    }
}

pub(crate) const MERGE_LABEL: &str = "Aprobar y mergear";
pub(crate) const MERGE_TIP: &str = "Aprobar, mergear con squash y terminar la tarea (M)";

pub(crate) fn offers_merge(task: &Task, status: Option<&PrStatus>, merging: bool) -> bool {
    task.pr.is_some()
        && task.status == TaskStatus::WithPr
        && !merging
        && status.is_none_or(|s| s.phase == PrPhase::Open)
}

pub(crate) fn can_merge(
    task: &Task,
    busy: bool,
    agent: Option<AgentStatus>,
) -> Result<(), &'static str> {
    if task.is_closed() {
        return Err("La tarea ya está terminada");
    }
    if task.pr.is_none() {
        return Err("La tarea no tiene PR");
    }
    if !task.use_worktree || task.worktree.is_none() {
        return Err("La tarea no tiene un worktree activo");
    }
    if busy {
        return Err("La tarea tiene una operación en curso");
    }
    if agent == Some(AgentStatus::Working) {
        return Err("El agente está trabajando: espera a que termine");
    }
    if agent == Some(AgentStatus::Blocked) {
        return Err("El agente necesita input: respóndele antes de mergear");
    }
    Ok(())
}

pub(crate) fn merge_confirm_message(
    title: &str,
    number: u64,
    pending_notes: usize,
    repeat: &str,
) -> String {
    let base = format!(
        "{repeat} para aprobar y mergear el PR #{number} de «{title}» (squash; quita el worktree y la rama local)"
    );
    match pending_notes {
        0 => base,
        1 => format!("Tienes 1 comentario sin enviar. {base}"),
        n => format!("Tienes {n} comentarios sin enviar. {base}"),
    }
}

impl App {
    pub(crate) fn request_merge(&mut self, id: TaskId, repeat: &str) {
        let busy = self.task_busy(id);
        let Some(task) = self.session.task(id) else {
            return;
        };
        if let Err(reason) = can_merge(task, busy, self.main_agent_status(task)) {
            self.toast(reason);
            return;
        }
        let Some(pr) = task.pr.clone() else {
            return;
        };
        let Some(worktree) = task.worktree.clone() else {
            return;
        };
        let message =
            merge_confirm_message(&task.title, pr.number, task.pending_notes().len(), repeat);
        if self
            .close_guard
            .confirm(PendingClose::Merge(id), Instant::now())
        {
            self.toast = None;
            let number = pr.number;
            self.merge_ops.tasks.insert(
                id,
                MergeState {
                    worktree,
                    url: pr.url,
                    number,
                    dirty: false,
                    head: String::new(),
                    readied: false,
                },
            );
            self.toast(format!("Mergeando el PR #{number}…"));
            self.run_merge_step(id, MergeStep::Status);
        } else {
            self.toast(message);
        }
    }

    fn run_merge_step(&mut self, task_id: TaskId, step: MergeStep) {
        if self.session.task(task_id).is_none() {
            self.merge_ops.tasks.remove(&task_id);
            self.needs_redraw = true;
            return;
        }
        let Some(state) = self.merge_ops.tasks.get(&task_id) else {
            return;
        };
        let (program, args, cwd, timeout) = match step {
            MergeStep::Status => (
                "git",
                git::status_porcelain_args(),
                Some(state.worktree.clone()),
                Duration::from_secs(15),
            ),
            MergeStep::Head => (
                "git",
                vec!["rev-parse".to_string(), "HEAD".to_string()],
                Some(state.worktree.clone()),
                Duration::from_secs(15),
            ),
            MergeStep::View | MergeStep::Confirm => (
                "gh",
                hw_core::pr::view_args(&state.url),
                None,
                Duration::from_secs(20),
            ),
            MergeStep::Ready => (
                "gh",
                hw_core::pr::ready_args(&state.url),
                None,
                Duration::from_secs(60),
            ),
            MergeStep::Merge => (
                "gh",
                hw_core::pr::merge_args(&state.url, &state.head),
                None,
                Duration::from_secs(60),
            ),
        };
        let mut env = git_env(&self.launches.effective_path());
        if program == "gh" {
            env.push(("GH_PROMPT_DISABLED".to_string(), "1".to_string()));
        }
        let cmd_id = self.next_command_id();
        self.merge_ops.in_flight.insert(cmd_id, (task_id, step));
        self.reactor.run_command(
            cmd_id,
            CommandSpec {
                program: program.to_string(),
                args,
                cwd,
                env,
                timeout: Some(timeout),
            },
        );
    }

    pub(crate) fn merge_command_done(&mut self, id: u64, result: StepResult) -> bool {
        let Some((task_id, step)) = self.merge_ops.in_flight.remove(&id) else {
            return false;
        };
        if self.session.task(task_id).is_none() {
            self.merge_ops.tasks.remove(&task_id);
            self.needs_redraw = true;
            return true;
        }
        let Some(next) = self
            .merge_ops
            .tasks
            .get_mut(&task_id)
            .map(|state| merge_next(step, &result, state))
        else {
            return true;
        };
        match next {
            MergeNext::Run(next_step) => self.run_merge_step(task_id, next_step),
            MergeNext::Merged => {
                let Some(state) = self.merge_ops.tasks.remove(&task_id) else {
                    return true;
                };
                if let Some(status) = hw_core::pr::parse_status(&result.stdout) {
                    self.pr_states.set(task_id, status);
                    self.ci_status_read(task_id, !self.ci.is_waiting(task_id));
                }
                self.toast(format!("PR #{} mergeado", state.number));
                self.close_task(task_id, CloseKind::Close);
            }
            MergeNext::Queued => {
                let Some(state) = self.merge_ops.tasks.remove(&task_id) else {
                    return true;
                };
                self.toast(format!(
                    "GitHub dejó el PR #{} en cola: la tarea sigue abierta",
                    state.number
                ));
                self.recheck_pr(task_id);
            }
            MergeNext::Fail(msg) => {
                self.merge_ops.tasks.remove(&task_id);
                self.toast(msg);
                self.recheck_pr(task_id);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use hw_core::{PrChecks, PrInfo, TaskStatus};

    use super::*;

    fn ok(stdout: &str) -> StepResult {
        StepResult {
            code: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
            timed_out: false,
            cancelled: false,
        }
    }

    fn err(stderr: &str) -> StepResult {
        StepResult {
            code: Some(1),
            stdout: String::new(),
            stderr: stderr.to_string(),
            timed_out: false,
            cancelled: false,
        }
    }

    fn timeout() -> StepResult {
        StepResult {
            code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: true,
            cancelled: false,
        }
    }

    fn estado_inicial() -> MergeState {
        MergeState {
            worktree: PathBuf::from("/tmp/wt"),
            url: "https://github.com/org/repo/pull/12".to_string(),
            number: 12,
            dirty: false,
            head: String::new(),
            readied: false,
        }
    }

    fn tarea_mergeable() -> Task {
        let mut task = Task::new(TaskId(1), "Arreglar bug".into(), String::new(), 0);
        task.status = TaskStatus::WithPr;
        task.use_worktree = true;
        task.worktree = Some(PathBuf::from("/tmp/wt"));
        task.pr = Some(PrInfo {
            number: 12,
            url: "https://github.com/org/repo/pull/12".into(),
        });
        task
    }

    #[test]
    fn merge_next_paso_status_y_head() {
        let mut st = estado_inicial();
        assert_eq!(
            merge_next(MergeStep::Status, &err("fatal"), &mut st),
            MergeNext::Fail("No se pudo leer el estado del worktree".into())
        );

        assert_eq!(
            merge_next(MergeStep::Status, &ok(" M a.rs\n"), &mut st),
            MergeNext::Run(MergeStep::Head)
        );
        assert!(st.dirty);

        assert_eq!(
            merge_next(MergeStep::Status, &ok("   \n"), &mut st),
            MergeNext::Run(MergeStep::Head)
        );
        assert!(!st.dirty);

        assert_eq!(
            merge_next(MergeStep::Head, &err("fatal"), &mut st),
            MergeNext::Fail("No se pudo leer el commit de la rama".into())
        );
        assert_eq!(
            merge_next(MergeStep::Head, &ok("  \n"), &mut st),
            MergeNext::Fail("No se pudo leer el commit de la rama".into())
        );
        assert_eq!(
            merge_next(MergeStep::Head, &ok("abc123\n"), &mut st),
            MergeNext::Run(MergeStep::View)
        );
        assert_eq!(st.head, "abc123");
    }

    #[test]
    fn merge_next_view_evalua_errores_bloqueos_en_orden_y_borrador() {
        let mut st = estado_inicial();
        st.head = "abc123".into();

        assert_eq!(
            merge_next(MergeStep::View, &err("sin red"), &mut st),
            MergeNext::Fail("No se pudo leer el PR: sin red".into())
        );
        assert_eq!(
            merge_next(MergeStep::View, &timeout(), &mut st),
            MergeNext::Fail("No se pudo leer el PR: tiempo agotado".into())
        );
        assert_eq!(
            merge_next(MergeStep::View, &ok("no es json"), &mut st),
            MergeNext::Fail("No se pudo leer el PR: respuesta inesperada de gh".into())
        );

        let con_checks_fallidos = r#"{
            "state": "OPEN",
            "isDraft": false,
            "headRefOid": "otro",
            "statusCheckRollup": [{"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "FAILURE"}]
        }"#;
        st.dirty = true;
        assert_eq!(
            merge_next(MergeStep::View, &ok(con_checks_fallidos), &mut st),
            MergeNext::Fail("Hay cambios sin commitear: pide al agente que los suba al PR".into())
        );

        st.dirty = false;
        assert_eq!(
            merge_next(MergeStep::View, &ok(con_checks_fallidos), &mut st),
            MergeNext::Fail(
                "La rama local y el PR no coinciden: pide al agente que suba sus commits".into()
            )
        );

        st.head = "otro".into();
        assert_eq!(
            merge_next(MergeStep::View, &ok(con_checks_fallidos), &mut st),
            MergeNext::Fail("Las comprobaciones del PR fallaron".into())
        );

        let borrador = r#"{
            "state": "OPEN",
            "isDraft": true,
            "headRefOid": "otro",
            "statusCheckRollup": [{"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS"}]
        }"#;
        assert_eq!(
            merge_next(MergeStep::View, &ok(borrador), &mut st),
            MergeNext::Run(MergeStep::Ready)
        );

        let listo = r#"{
            "state": "OPEN",
            "isDraft": false,
            "headRefOid": "otro",
            "statusCheckRollup": []
        }"#;
        assert_eq!(
            merge_next(MergeStep::View, &ok(listo), &mut st),
            MergeNext::Run(MergeStep::Merge)
        );
    }

    #[test]
    fn merge_next_ready_merge_y_confirm() {
        let mut st = estado_inicial();
        assert_eq!(
            merge_next(MergeStep::Ready, &err("permiso denegado"), &mut st),
            MergeNext::Fail("No se pudo quitar el borrador: permiso denegado".into())
        );
        assert!(!st.readied);

        assert_eq!(
            merge_next(MergeStep::Merge, &err("falló merge"), &mut st),
            MergeNext::Fail("No se pudo mergear: falló merge".into())
        );

        assert_eq!(
            merge_next(MergeStep::Ready, &ok(""), &mut st),
            MergeNext::Run(MergeStep::Merge)
        );
        assert!(st.readied);

        assert_eq!(
            merge_next(MergeStep::Merge, &err("rama protegida"), &mut st),
            MergeNext::Fail(
                "El PR ya no es borrador, pero no se pudo mergear: rama protegida".into()
            )
        );

        assert_eq!(
            merge_next(MergeStep::Merge, &ok(""), &mut st),
            MergeNext::Run(MergeStep::Confirm)
        );

        assert_eq!(
            merge_next(MergeStep::Confirm, &ok(r#"{"state": "MERGED"}"#), &mut st),
            MergeNext::Merged
        );
        assert_eq!(
            merge_next(MergeStep::Confirm, &ok(r#"{"state": "OPEN"}"#), &mut st),
            MergeNext::Queued
        );
        assert_eq!(
            merge_next(MergeStep::Confirm, &ok("basura"), &mut st),
            MergeNext::Queued
        );
        assert_eq!(
            merge_next(MergeStep::Confirm, &err("sin red"), &mut st),
            MergeNext::Queued
        );
    }

    #[test]
    fn can_merge_valida_en_orden() {
        let mut task = tarea_mergeable();
        assert_eq!(can_merge(&task, false, None), Ok(()));
        assert_eq!(can_merge(&task, false, Some(AgentStatus::Idle)), Ok(()));
        assert_eq!(
            can_merge(&task, false, Some(AgentStatus::DoneUnseen)),
            Ok(())
        );

        assert_eq!(
            can_merge(&task, false, Some(AgentStatus::Blocked)),
            Err("El agente necesita input: respóndele antes de mergear")
        );
        assert_eq!(
            can_merge(&task, false, Some(AgentStatus::Working)),
            Err("El agente está trabajando: espera a que termine")
        );
        assert_eq!(
            can_merge(&task, true, Some(AgentStatus::Working)),
            Err("La tarea tiene una operación en curso")
        );

        task.worktree = None;
        assert_eq!(
            can_merge(&task, true, Some(AgentStatus::Working)),
            Err("La tarea no tiene un worktree activo")
        );

        task.worktree = Some(PathBuf::from("/tmp/wt"));
        task.use_worktree = false;
        assert_eq!(
            can_merge(&task, true, Some(AgentStatus::Working)),
            Err("La tarea no tiene un worktree activo")
        );

        task.pr = None;
        assert_eq!(
            can_merge(&task, true, Some(AgentStatus::Working)),
            Err("La tarea no tiene PR")
        );

        task.status = TaskStatus::Closed;
        assert_eq!(
            can_merge(&task, true, Some(AgentStatus::Working)),
            Err("La tarea ya está terminada")
        );
    }

    #[test]
    fn merge_confirm_message_con_cero_uno_y_dos_comentarios() {
        assert_eq!(
            merge_confirm_message("Arreglar bug", 12, 0, "M otra vez"),
            "M otra vez para aprobar y mergear el PR #12 de «Arreglar bug» (squash; quita el worktree y la rama local)"
        );
        assert_eq!(
            merge_confirm_message("Arreglar bug", 12, 1, "M otra vez"),
            "Tienes 1 comentario sin enviar. M otra vez para aprobar y mergear el PR #12 de «Arreglar bug» (squash; quita el worktree y la rama local)"
        );
        assert_eq!(
            merge_confirm_message("Arreglar bug", 12, 2, "M otra vez"),
            "Tienes 2 comentarios sin enviar. M otra vez para aprobar y mergear el PR #12 de «Arreglar bug» (squash; quita el worktree y la rama local)"
        );
    }

    #[test]
    fn offers_merge_evalua_pr_estado_merge_en_curso_y_fase() {
        let pr_status = |phase: PrPhase| PrStatus {
            phase,
            draft: false,
            checks: PrChecks::None,
            list: Vec::new(),
            changes_requested: false,
            approved: false,
            conflict: false,
            head: String::new(),
        };

        let task = tarea_mergeable();
        assert!(offers_merge(&task, None, false));
        assert!(offers_merge(&task, Some(&pr_status(PrPhase::Open)), false));
        assert!(!offers_merge(
            &task,
            Some(&pr_status(PrPhase::Merged)),
            false
        ));
        assert!(!offers_merge(
            &task,
            Some(&pr_status(PrPhase::Closed)),
            false
        ));
        assert!(!offers_merge(&task, None, true));
        assert!(!offers_merge(&task, Some(&pr_status(PrPhase::Open)), true));

        let mut sin_pr = tarea_mergeable();
        sin_pr.pr = None;
        assert!(!offers_merge(&sin_pr, None, false));

        for status in [TaskStatus::Pending, TaskStatus::Active, TaskStatus::Closed] {
            let mut otra = tarea_mergeable();
            otra.status = status;
            assert!(!offers_merge(&otra, None, false));
            assert!(!offers_merge(&otra, Some(&pr_status(PrPhase::Open)), false));
        }
    }
}
