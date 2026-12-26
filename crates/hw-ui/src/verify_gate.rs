use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use hw_core::{AgentState, PaneId, TaskId};

pub(crate) const DONE_WAIT: Duration = Duration::from_secs(90);

struct Waiter {
    client: u64,
    task: TaskId,
    deadline: Instant,
    gone: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) message: String,
    pub(crate) head: Option<String>,
}

#[cfg(test)]
impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Self {
            message: message.to_string(),
            head: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HeldKind {
    Failure(Failure),
    Review,
}

struct Held {
    kind: HeldKind,
    notified: bool,
    asked: bool,
}

#[derive(Default)]
pub(crate) struct Gate {
    waiters: Vec<Waiter>,
    held: HashMap<TaskId, Held>,
    last: HashMap<TaskId, Failure>,
    written: HashSet<TaskId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    Write(PaneId),
    Later,
    Unreported,
    Lost,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Taken {
    pub(crate) clients: Vec<u64>,
    pub(crate) waiting: bool,
}

impl Gate {
    pub(crate) fn wait(&mut self, client: u64, task: TaskId, now: Instant) {
        let deadline = now + DONE_WAIT;
        if let Some(waiter) = self.waiters.iter_mut().find(|w| w.client == client) {
            waiter.task = task;
            waiter.deadline = deadline;
            waiter.gone = false;
        } else {
            self.waiters.push(Waiter {
                client,
                task,
                deadline,
                gone: false,
            });
        }
    }

    pub(crate) fn expired(&mut self, now: Instant) -> Vec<(u64, TaskId)> {
        let mut out = Vec::new();
        self.waiters.retain(|w| {
            if w.deadline <= now {
                out.push((w.client, w.task));
                false
            } else {
                true
            }
        });
        out
    }

    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.waiters.iter().map(|w| w.deadline).min()
    }

    pub(crate) fn leave(&mut self, client: u64) {
        if let Some(waiter) = self.waiters.iter_mut().find(|w| w.client == client) {
            waiter.gone = true;
        }
    }

    pub(crate) fn has_waiters(&self, task: TaskId) -> bool {
        self.waiters.iter().any(|w| w.task == task && !w.gone)
    }

    pub(crate) fn take_clients(&mut self, task: TaskId) -> Taken {
        let mut clients = Vec::new();
        let mut waiting = false;
        self.waiters.retain(|w| {
            if w.task == task {
                clients.push(w.client);
                if !w.gone {
                    waiting = true;
                }
                false
            } else {
                true
            }
        });
        Taken { clients, waiting }
    }

    pub(crate) fn hold(&mut self, task: TaskId, failure: Failure) {
        self.held.insert(
            task,
            Held {
                kind: HeldKind::Failure(failure),
                notified: false,
                asked: false,
            },
        );
    }

    pub(crate) fn hold_review(&mut self, task: TaskId) {
        self.held.insert(
            task,
            Held {
                kind: HeldKind::Review,
                notified: false,
                asked: false,
            },
        );
    }

    pub(crate) fn take_held(&mut self, task: TaskId) -> Option<HeldKind> {
        self.held.remove(&task).map(|h| h.kind)
    }

    pub(crate) fn holds(&self, task: TaskId) -> bool {
        self.held.contains_key(&task)
    }

    pub(crate) fn holds_failure(&self, task: TaskId) -> bool {
        matches!(
            self.held.get(&task).map(|h| &h.kind),
            Some(HeldKind::Failure(_))
        )
    }

    pub(crate) fn failure_stuck(
        &self,
        task: TaskId,
        agent: Option<(PaneId, AgentState, bool)>,
    ) -> bool {
        self.holds_failure(task) && delivery(agent) == Delivery::Unreported
    }

    pub(crate) fn blocks_wait(
        &self,
        task: TaskId,
        agent: Option<(PaneId, AgentState, bool)>,
    ) -> bool {
        self.holds(task) && !self.failure_stuck(task, agent)
    }

    pub(crate) fn holds_review(&self, task: TaskId) -> bool {
        matches!(
            self.held.get(&task).map(|h| &h.kind),
            Some(HeldKind::Review)
        )
    }

    pub(crate) fn notify_once(&mut self, task: TaskId) -> bool {
        let Some(held) = self.held.get_mut(&task) else {
            return false;
        };
        if held.notified {
            return false;
        }
        held.notified = true;
        true
    }

    pub(crate) fn ask_to_repeat(&mut self, task: TaskId) -> bool {
        if !self.holds_failure(task) || !self.notify_once(task) {
            return false;
        }
        if let Some(held) = self.held.get_mut(&task) {
            held.asked = true;
        }
        true
    }

    pub(crate) fn asked_to_repeat(&self, task: TaskId) -> bool {
        self.held.get(&task).is_some_and(|held| held.asked)
    }

    pub(crate) fn mark_written(&mut self, task: TaskId) {
        self.written.insert(task);
    }

    pub(crate) fn take_written(&mut self, task: TaskId) -> bool {
        self.written.remove(&task)
    }

    pub(crate) fn is_written(&self, task: TaskId) -> bool {
        self.written.contains(&task)
    }

    pub(crate) fn keep_last(&mut self, task: TaskId, failure: Failure) {
        self.last.insert(task, failure);
    }

    pub(crate) fn take_last(&mut self, task: TaskId) -> Option<Failure> {
        self.last.remove(&task)
    }

    pub(crate) fn pending_failure(&self, task: TaskId, ready: bool) -> Option<&Failure> {
        match self.held.get(&task).map(|h| &h.kind) {
            Some(HeldKind::Failure(failure)) => Some(failure),
            _ => self.last.get(&task).filter(|_| ready),
        }
    }

    pub(crate) fn take_failure(&mut self, task: TaskId) -> Option<Failure> {
        let last = self.last.remove(&task);
        if !self.holds_failure(task) {
            return last;
        }
        match self.take_held(task) {
            Some(HeldKind::Failure(failure)) => Some(failure),
            _ => last,
        }
    }

    pub(crate) fn forget(&mut self, task: TaskId) -> Vec<u64> {
        self.held.remove(&task);
        self.last.remove(&task);
        self.written.remove(&task);
        self.take_clients(task).clients
    }
}

pub(crate) fn delivery(agent: Option<(PaneId, AgentState, bool)>) -> Delivery {
    match agent {
        None => Delivery::Lost,
        Some((pane, AgentState::Idle, true)) => Delivery::Write(pane),
        Some((_, AgentState::Idle, false)) => Delivery::Unreported,
        Some(_) => Delivery::Later,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_y_next_deadline_devuelven_el_plazo_mas_proximo() {
        let mut gate = Gate::default();
        assert_eq!(gate.next_deadline(), None);

        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(10);
        let t2 = t0 + Duration::from_secs(20);

        gate.wait(2, TaskId(2), t1);
        gate.wait(1, TaskId(1), t0);
        gate.wait(3, TaskId(1), t2);

        assert_eq!(gate.next_deadline(), Some(t0 + DONE_WAIT));
    }

    #[test]
    fn expired_saca_en_el_plazo_exacto_y_deja_el_resto() {
        let mut gate = Gate::default();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(10);

        gate.wait(1, TaskId(1), t0);
        gate.wait(2, TaskId(1), t0);
        gate.wait(3, TaskId(2), t1);

        let before = t0 + DONE_WAIT - Duration::from_millis(1);
        assert!(gate.expired(before).is_empty());

        let exact = t0 + DONE_WAIT;
        assert_eq!(gate.expired(exact), vec![(1, TaskId(1)), (2, TaskId(1))]);
        assert_eq!(gate.next_deadline(), Some(t1 + DONE_WAIT));

        assert_eq!(gate.expired(t1 + DONE_WAIT), vec![(3, TaskId(2))]);
        assert_eq!(gate.next_deadline(), None);
    }

    #[test]
    fn take_clients_saca_todos_los_de_una_tarea_y_no_toca_otra() {
        let mut gate = Gate::default();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(5);

        gate.wait(10, TaskId(1), t0);
        gate.wait(20, TaskId(2), t1);
        gate.wait(30, TaskId(1), t1);

        assert_eq!(
            gate.take_clients(TaskId(1)),
            Taken {
                clients: vec![10, 30],
                waiting: true,
            }
        );
        assert_eq!(
            gate.take_clients(TaskId(1)),
            Taken {
                clients: Vec::new(),
                waiting: false,
            }
        );
        assert_eq!(gate.next_deadline(), Some(t1 + DONE_WAIT));

        assert_eq!(
            gate.take_clients(TaskId(2)),
            Taken {
                clients: vec![20],
                waiting: true,
            }
        );
        assert_eq!(gate.next_deadline(), None);
    }

    #[test]
    fn leave_saca_de_has_waiters_pero_conserva_take_clients_y_plazo() {
        let mut gate = Gate::default();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(5);

        gate.leave(999);
        assert!(!gate.has_waiters(TaskId(1)));
        assert_eq!(
            gate.take_clients(TaskId(1)),
            Taken {
                clients: Vec::new(),
                waiting: false,
            }
        );

        gate.wait(10, TaskId(1), t0);
        gate.wait(20, TaskId(1), t1);
        assert!(gate.has_waiters(TaskId(1)));

        gate.leave(10);
        assert!(gate.has_waiters(TaskId(1)));

        gate.leave(20);
        assert!(!gate.has_waiters(TaskId(1)));
        assert_eq!(gate.next_deadline(), Some(t0 + DONE_WAIT));
        assert_eq!(
            gate.take_clients(TaskId(1)),
            Taken {
                clients: vec![10, 20],
                waiting: false,
            }
        );
        assert_eq!(gate.next_deadline(), None);

        gate.wait(40, TaskId(3), t0);
        gate.wait(50, TaskId(3), t1);
        gate.leave(40);
        assert_eq!(
            gate.take_clients(TaskId(3)),
            Taken {
                clients: vec![40, 50],
                waiting: true,
            }
        );

        gate.wait(30, TaskId(2), t0);
        gate.leave(30);
        assert!(!gate.has_waiters(TaskId(2)));
        assert_eq!(gate.expired(t0 + DONE_WAIT), vec![(30, TaskId(2))]);
    }

    #[test]
    fn hold_reemplaza_el_mensaje_anterior_y_take_held_lo_consume() {
        let mut gate = Gate::default();

        assert!(!gate.holds(TaskId(1)));
        assert_eq!(gate.take_held(TaskId(1)), None);

        gate.hold(TaskId(1), "primer fallo".into());
        gate.hold(TaskId(2), "fallo dos".into());
        gate.hold(TaskId(1), "segundo fallo".into());

        assert!(gate.holds(TaskId(1)));
        assert!(gate.holds(TaskId(2)));

        assert_eq!(
            gate.take_held(TaskId(1)),
            Some(HeldKind::Failure("segundo fallo".into()))
        );
        assert!(!gate.holds(TaskId(1)));
        assert_eq!(gate.take_held(TaskId(1)), None);

        assert!(gate.holds(TaskId(2)));
        assert_eq!(
            gate.take_held(TaskId(2)),
            Some(HeldKind::Failure("fallo dos".into()))
        );
        assert!(!gate.holds(TaskId(2)));
    }

    #[test]
    fn hold_review_y_holds_review_distinguen_revision_de_fallo() {
        let mut gate = Gate::default();

        assert!(!gate.holds(TaskId(1)));
        assert!(!gate.holds_review(TaskId(1)));

        gate.hold(TaskId(1), "fallo".into());
        assert!(gate.holds(TaskId(1)));
        assert!(!gate.holds_review(TaskId(1)));

        gate.hold_review(TaskId(1));
        assert!(gate.holds(TaskId(1)));
        assert!(gate.holds_review(TaskId(1)));
        assert!(gate.notify_once(TaskId(1)));
        assert!(!gate.notify_once(TaskId(1)));
        assert_eq!(gate.take_held(TaskId(1)), Some(HeldKind::Review));
        assert!(!gate.holds(TaskId(1)));
        assert!(!gate.holds_review(TaskId(1)));

        gate.hold_review(TaskId(2));
        assert!(gate.holds_review(TaskId(2)));
        gate.hold(TaskId(2), "otro fallo".into());
        assert!(!gate.holds_review(TaskId(2)));
        assert_eq!(
            gate.take_held(TaskId(2)),
            Some(HeldKind::Failure("otro fallo".into()))
        );
    }

    #[test]
    fn notify_once_avisa_una_sola_vez_por_mensaje_guardado() {
        let mut gate = Gate::default();

        assert!(!gate.notify_once(TaskId(1)));
        gate.hold(TaskId(1), "primer fallo".into());
        assert!(gate.notify_once(TaskId(1)));
        assert!(!gate.notify_once(TaskId(1)));

        gate.hold(TaskId(1), "segundo fallo".into());
        assert!(gate.notify_once(TaskId(1)));
        assert!(!gate.notify_once(TaskId(1)));

        assert_eq!(
            gate.take_held(TaskId(1)),
            Some(HeldKind::Failure("segundo fallo".into()))
        );
        assert!(!gate.notify_once(TaskId(1)));
    }

    #[test]
    fn ask_to_repeat_marca_solo_un_fallo_y_un_fallo_nuevo_vuelve_a_preguntar() {
        let mut gate = Gate::default();
        let task = TaskId(1);

        assert!(!gate.ask_to_repeat(task));
        assert!(!gate.asked_to_repeat(task));

        gate.hold(task, "fallo".into());
        assert!(!gate.asked_to_repeat(task));
        assert!(gate.ask_to_repeat(task));
        assert!(!gate.ask_to_repeat(task));
        assert!(gate.asked_to_repeat(task));
        assert!(!gate.asked_to_repeat(TaskId(2)));

        gate.hold(task, "otro fallo".into());
        assert!(!gate.asked_to_repeat(task));
        assert!(gate.ask_to_repeat(task));
        assert_eq!(gate.take_failure(task), Some("otro fallo".into()));
        assert!(!gate.asked_to_repeat(task));

        gate.hold(task, "con borrador".into());
        assert!(gate.notify_once(task));
        assert!(!gate.asked_to_repeat(task));

        gate.hold_review(task);
        assert!(!gate.ask_to_repeat(task));
        assert!(!gate.asked_to_repeat(task));
    }

    #[test]
    fn mark_written_y_take_written_se_consumen_una_sola_vez() {
        let mut gate = Gate::default();

        assert!(!gate.is_written(TaskId(1)));
        assert!(!gate.take_written(TaskId(1)));
        gate.mark_written(TaskId(1));
        gate.mark_written(TaskId(2));

        assert!(gate.is_written(TaskId(1)));
        assert!(gate.is_written(TaskId(1)));
        assert!(gate.take_written(TaskId(1)));
        assert!(!gate.is_written(TaskId(1)));
        assert!(!gate.take_written(TaskId(1)));
        assert!(gate.is_written(TaskId(2)));
        assert!(gate.take_written(TaskId(2)));
        assert!(!gate.is_written(TaskId(2)));
        assert!(!gate.take_written(TaskId(2)));
    }

    #[test]
    fn forget_borra_todo_de_la_tarea_y_devuelve_sus_clientes() {
        let mut gate = Gate::default();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(5);

        gate.wait(1, TaskId(1), t0);
        gate.wait(2, TaskId(1), t0);
        gate.wait(3, TaskId(2), t1);
        gate.hold(TaskId(1), "fallo uno".into());
        gate.hold(TaskId(2), "fallo dos".into());
        gate.mark_written(TaskId(1));
        gate.mark_written(TaskId(2));

        assert_eq!(gate.forget(TaskId(1)), vec![1, 2]);
        assert!(!gate.holds(TaskId(1)));
        assert_eq!(gate.take_held(TaskId(1)), None);
        assert!(!gate.take_written(TaskId(1)));
        assert_eq!(gate.next_deadline(), Some(t1 + DONE_WAIT));

        assert!(gate.holds(TaskId(2)));
        assert_eq!(gate.forget(TaskId(2)), vec![3]);
        assert!(!gate.holds(TaskId(2)));
        assert!(!gate.take_written(TaskId(2)));
        assert_eq!(gate.next_deadline(), None);
    }

    #[test]
    fn keep_last_y_take_last_se_consumen_una_vez_sin_afectar_holds() {
        let mut gate = Gate::default();

        assert_eq!(gate.take_last(TaskId(1)), None);

        gate.keep_last(TaskId(1), "primer fallo".into());
        gate.keep_last(TaskId(2), "fallo dos".into());
        gate.keep_last(TaskId(1), "ultimo fallo".into());

        assert!(!gate.holds(TaskId(1)));
        assert!(!gate.holds(TaskId(2)));

        assert_eq!(gate.take_last(TaskId(1)), Some("ultimo fallo".into()));
        assert_eq!(gate.take_last(TaskId(1)), None);
        assert_eq!(gate.take_last(TaskId(2)), Some("fallo dos".into()));
        assert_eq!(gate.take_last(TaskId(2)), None);

        gate.keep_last(TaskId(1), "borrable".into());
        gate.keep_last(TaskId(2), "otro".into());
        assert!(gate.forget(TaskId(1)).is_empty());
        assert_eq!(gate.take_last(TaskId(1)), None);
        assert_eq!(gate.take_last(TaskId(2)), Some("otro".into()));
    }

    #[test]
    fn pending_failure_y_take_failure_prefieren_el_retenido_y_respetan_la_revision() {
        let mut gate = Gate::default();
        let task = TaskId(1);
        assert_eq!(gate.pending_failure(task, true), None);
        assert_eq!(gate.take_failure(task), None);

        gate.keep_last(task, "ultimo".into());
        gate.keep_last(TaskId(2), "de otra".into());
        assert_eq!(gate.pending_failure(task, false), None);
        assert_eq!(gate.pending_failure(task, true), Some(&"ultimo".into()));

        gate.hold(task, "retenido".into());
        for ready in [false, true] {
            assert_eq!(gate.pending_failure(task, ready), Some(&"retenido".into()));
        }
        assert_eq!(gate.take_failure(task), Some("retenido".into()));
        assert!(!gate.holds(task));
        assert_eq!(gate.pending_failure(task, true), None);

        gate.hold_review(task);
        assert_eq!(gate.pending_failure(task, true), None);
        assert_eq!(gate.take_failure(task), None);
        gate.keep_last(task, "ultimo".into());
        assert_eq!(gate.pending_failure(task, true), Some(&"ultimo".into()));
        assert_eq!(gate.take_failure(task), Some("ultimo".into()));
        assert!(gate.holds_review(task));

        assert_eq!(
            gate.pending_failure(TaskId(2), true),
            Some(&"de otra".into())
        );
    }

    #[test]
    fn delivery_solo_escribe_si_el_agente_reporto_idle() {
        let pane = PaneId(7);

        assert_eq!(delivery(None), Delivery::Lost);
        assert_eq!(
            delivery(Some((pane, AgentState::Idle, true))),
            Delivery::Write(pane)
        );
        assert_eq!(
            delivery(Some((pane, AgentState::Idle, false))),
            Delivery::Unreported
        );
        assert_eq!(
            delivery(Some((pane, AgentState::Working, true))),
            Delivery::Later
        );
        assert_eq!(
            delivery(Some((pane, AgentState::Working, false))),
            Delivery::Later
        );
        assert_eq!(
            delivery(Some((pane, AgentState::Blocked, true))),
            Delivery::Later
        );
        assert_eq!(
            delivery(Some((pane, AgentState::Blocked, false))),
            Delivery::Later
        );
    }

    #[test]
    fn failure_stuck_y_blocks_wait_liberan_espera_solo_para_fallo_sin_reportar_en_reposo() {
        let mut gate = Gate::default();
        let pane = PaneId(7);
        let idle_unreported = Some((pane, AgentState::Idle, false));
        let idle_reported = Some((pane, AgentState::Idle, true));
        let working_unreported = Some((pane, AgentState::Working, false));
        let blocked_unreported = Some((pane, AgentState::Blocked, false));

        assert!(!gate.holds_failure(TaskId(1)));
        assert!(!gate.failure_stuck(TaskId(1), idle_unreported));
        assert!(!gate.blocks_wait(TaskId(1), idle_unreported));
        assert!(!gate.blocks_wait(TaskId(1), None));

        gate.hold(TaskId(1), "fallo".into());
        assert!(gate.holds_failure(TaskId(1)));
        assert!(gate.failure_stuck(TaskId(1), idle_unreported));
        assert!(!gate.blocks_wait(TaskId(1), idle_unreported));

        for agent in [idle_reported, working_unreported, blocked_unreported, None] {
            assert!(!gate.failure_stuck(TaskId(1), agent));
            assert!(gate.blocks_wait(TaskId(1), agent));
        }

        assert!(!gate.holds_failure(TaskId(2)));
        assert!(!gate.failure_stuck(TaskId(2), idle_unreported));
        assert!(!gate.blocks_wait(TaskId(2), idle_unreported));

        gate.hold_review(TaskId(1));
        assert!(!gate.holds_failure(TaskId(1)));
        assert!(!gate.failure_stuck(TaskId(1), idle_unreported));
        assert!(gate.blocks_wait(TaskId(1), idle_unreported));

        assert!(!gate.holds_failure(TaskId(2)));
        assert!(!gate.failure_stuck(TaskId(2), idle_unreported));
        assert!(!gate.blocks_wait(TaskId(2), idle_unreported));
    }
}
