use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use hw_core::{PrNeed, PrStatus, TaskId, TaskStatus};
use hw_term::CommandSpec;

use crate::App;
use crate::task_launch::{StepResult, git_env};

pub(crate) const PR_REFRESH_MIN: Duration = Duration::from_secs(60);

const PR_STATUS_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(crate) struct PrStates {
    known: HashMap<TaskId, PrStatus>,
    checked: HashMap<TaskId, Instant>,
    queue: VecDeque<TaskId>,
    in_flight: Option<(u64, TaskId, bool)>,
}

impl PrStates {
    pub(crate) fn get(&self, id: TaskId) -> Option<&PrStatus> {
        self.known.get(&id)
    }

    pub(crate) fn set(&mut self, id: TaskId, status: PrStatus) {
        self.known.insert(id, status);
        self.checked.insert(id, Instant::now());
    }

    pub(crate) fn need(&self, id: TaskId) -> Option<PrNeed> {
        self.get(id).and_then(PrStatus::need)
    }

    pub(crate) fn has_command(&self, id: u64) -> bool {
        self.in_flight.is_some_and(|(cmd_id, _, _)| cmd_id == id)
    }

    pub(crate) fn is_due(&self, id: TaskId, now: Instant) -> bool {
        self.checked
            .get(&id)
            .is_none_or(|&at| now.saturating_duration_since(at) >= PR_REFRESH_MIN)
    }

    pub(crate) fn enqueue(&mut self, id: TaskId, now: Instant, force: bool) -> bool {
        if !force && !self.is_due(id, now) {
            return false;
        }
        if self.queue.contains(&id) {
            return false;
        }
        if !force && self.in_flight.is_some_and(|(_, task_id, _)| task_id == id) {
            return false;
        }
        self.queue.push_back(id);
        true
    }

    pub(crate) fn retain(&mut self, ids: &HashSet<TaskId>) {
        self.known.retain(|id, _| ids.contains(id));
        self.checked.retain(|id, _| ids.contains(id));
        self.queue.retain(|id| ids.contains(id));
    }

    pub(crate) fn forget(&mut self, id: TaskId) {
        self.known.remove(&id);
        self.checked.remove(&id);
        self.queue.retain(|&queued| queued != id);
    }
}

impl App {
    pub(crate) fn refresh_pr_states(&mut self) {
        let list_or_review = self.in_task_list() || self.review.is_some();
        let empty_task = if list_or_review {
            None
        } else {
            self.empty_task_view()
        };
        if !list_or_review && empty_task.is_none() {
            return;
        }
        let now = Instant::now();
        let mut ids = HashSet::new();
        let mut ordered = Vec::new();
        for ws in &self.session.workspaces {
            for task in &ws.tasks {
                if task.status == TaskStatus::WithPr && task.pr.is_some() && ids.insert(task.id) {
                    ordered.push(task.id);
                }
            }
        }
        self.pr_states.retain(&ids);
        if let Some(id) = empty_task {
            if ids.contains(&id) {
                self.pr_states.enqueue(id, now, false);
            }
        } else {
            for id in ordered {
                self.pr_states.enqueue(id, now, false);
            }
        }
        self.run_next_pr_status();
    }

    pub(crate) fn recheck_pr(&mut self, id: TaskId) {
        self.pr_states.enqueue(id, Instant::now(), true);
        self.run_next_pr_status();
    }

    pub(crate) fn run_next_pr_status(&mut self) {
        if self.pr_states.in_flight.is_some() || self.pr_states.queue.is_empty() {
            return;
        }
        if !self.ensure_login_path() {
            return;
        }
        while let Some(task_id) = self.pr_states.queue.pop_front() {
            let Some(url) = self
                .session
                .task(task_id)
                .filter(|t| t.status == TaskStatus::WithPr)
                .and_then(|t| t.pr.as_ref())
                .map(|pr| pr.url.clone())
            else {
                continue;
            };
            let cmd_id = self.next_command_id();
            let settles = !self.ci.is_waiting(task_id);
            self.pr_states.in_flight = Some((cmd_id, task_id, settles));
            self.pr_states.checked.insert(task_id, Instant::now());
            let mut env = git_env(&self.launches.effective_path());
            env.push(("GH_PROMPT_DISABLED".to_string(), "1".to_string()));
            self.reactor.run_command(
                cmd_id,
                CommandSpec {
                    program: "gh".to_string(),
                    args: hw_core::pr::view_args(&url),
                    cwd: None,
                    env,
                    timeout: Some(PR_STATUS_TIMEOUT),
                },
            );
            break;
        }
    }

    pub(crate) fn pr_status_done(&mut self, id: u64, result: StepResult) -> bool {
        let Some((cmd_id, task_id, settles)) = self.pr_states.in_flight else {
            return false;
        };
        if cmd_id != id {
            return false;
        }
        self.pr_states.in_flight = None;
        let still_with_pr = self
            .session
            .task(task_id)
            .is_some_and(|t| t.status == TaskStatus::WithPr && t.pr.is_some());
        if result.ok() {
            if let Some(status) = hw_core::pr::parse_status(&result.stdout) {
                if still_with_pr {
                    if self.pr_states.known.get(&task_id) != Some(&status) {
                        self.pr_states.known.insert(task_id, status);
                        self.needs_redraw = true;
                    }
                    self.ci_status_read(task_id, settles && !self.ci.is_waiting(task_id));
                }
            } else {
                log::debug!("estado de PR inválido para tarea {}", task_id.0);
            }
        } else {
            let first_line = result
                .stderr
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("");
            log::debug!("gh pr view falló para tarea {}: {first_line}", task_id.0);
        }
        self.run_next_pr_status();
        true
    }
}

#[cfg(test)]
mod tests {
    use hw_core::{PrChecks, PrPhase};

    use super::*;

    fn pr_status(checks: PrChecks) -> PrStatus {
        PrStatus {
            phase: PrPhase::Open,
            draft: false,
            checks,
            list: Vec::new(),
            changes_requested: false,
            approved: false,
            conflict: false,
            head: "abc".to_string(),
        }
    }

    #[test]
    fn get_need_y_has_command_reflejan_el_estado_actual() {
        let mut st = PrStates::default();
        let t1 = TaskId(1);
        let t2 = TaskId(2);
        assert_eq!(st.get(t1), None);
        assert_eq!(st.need(t1), None);
        assert!(!st.has_command(42));

        let failed = pr_status(PrChecks::Failed);
        st.known.insert(t1, failed.clone());
        st.known.insert(t2, pr_status(PrChecks::Passed));
        st.in_flight = Some((42, t1, true));

        assert_eq!(st.get(t1), Some(&failed));
        assert_eq!(st.need(t1), Some(PrNeed::ChecksFailed));
        assert_eq!(st.need(t2), None);
        assert!(st.has_command(42));
        assert!(!st.has_command(43));
    }

    #[test]
    fn is_due_respeta_el_minimo_entre_consultas() {
        let mut st = PrStates::default();
        let t1 = TaskId(1);
        let t0 = Instant::now();

        assert!(st.is_due(t1, t0));

        st.checked.insert(t1, t0);
        assert!(!st.is_due(t1, t0));
        assert!(!st.is_due(t1, t0 + PR_REFRESH_MIN - Duration::from_secs(1)));
        assert!(st.is_due(t1, t0 + PR_REFRESH_MIN));
        assert!(st.is_due(t1, t0 + PR_REFRESH_MIN + Duration::from_secs(5)));
    }

    #[test]
    fn enqueue_evita_duplicados_y_respeta_en_curso_salvo_force() {
        let mut st = PrStates::default();
        let t1 = TaskId(1);
        let t0 = Instant::now();

        assert!(st.enqueue(t1, t0, false));
        assert!(!st.enqueue(t1, t0, false));
        assert!(!st.enqueue(t1, t0, true));
        assert_eq!(st.queue, VecDeque::from([t1]));

        st.queue.clear();
        st.checked.insert(t1, t0);
        assert!(!st.enqueue(t1, t0 + Duration::from_secs(10), false));
        assert!(st.enqueue(t1, t0 + Duration::from_secs(10), true));
        assert_eq!(st.queue, VecDeque::from([t1]));

        st.queue.clear();
        st.checked.clear();
        st.in_flight = Some((7, t1, true));
        assert!(!st.enqueue(t1, t0, false));
        assert!(st.enqueue(t1, t0, true));
        assert!(!st.enqueue(t1, t0, true));
        assert_eq!(st.queue, VecDeque::from([t1]));
    }

    #[test]
    fn retain_y_forget_limpian_estado_fechas_y_cola() {
        let mut st = PrStates::default();
        let t1 = TaskId(1);
        let t2 = TaskId(2);
        let t3 = TaskId(3);
        let t0 = Instant::now();

        for id in [t1, t2, t3] {
            st.known.insert(id, pr_status(PrChecks::Passed));
            st.checked.insert(id, t0);
            st.queue.push_back(id);
        }

        let keep = HashSet::from([t1, t3]);
        st.retain(&keep);
        assert!(st.get(t1).is_some());
        assert!(st.get(t2).is_none());
        assert!(st.get(t3).is_some());
        assert!(st.is_due(t2, t0));
        assert!(!st.is_due(t1, t0));
        assert_eq!(st.queue, VecDeque::from([t1, t3]));

        st.forget(t1);
        assert!(st.get(t1).is_none());
        assert!(st.is_due(t1, t0));
        assert_eq!(st.queue, VecDeque::from([t3]));
    }
}
