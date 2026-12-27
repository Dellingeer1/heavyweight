use alacritty_terminal::term::TermMode;
use hw_core::{AgentState, PaneCtx, PaneId, Task, TaskId};

use crate::App;
use crate::reviewer::settle_sent_review;
use crate::task_modal::unix_now;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SendDecision {
    NoNotes,
    NoAgent,
    Now(PaneId),
    Confirm(PaneId),
    Wait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AckStep {
    Received,
    Lost,
    Waiting,
}

pub(crate) fn ack_step(state: Option<AgentState>) -> AckStep {
    match state {
        Some(AgentState::Working) => AckStep::Received,
        None => AckStep::Lost,
        Some(AgentState::Idle | AgentState::Blocked) => AckStep::Waiting,
    }
}

pub(crate) fn agent_pane(
    task: &Task,
    state_of: impl Fn(PaneId) -> Option<(AgentState, bool)>,
) -> Option<(PaneId, AgentState, bool)> {
    if let Some(main) = task.tabs.iter().find(|t| Some(t.id) == task.main_tab) {
        for pane in main.tree.leaves() {
            if let Some((state, reported)) = state_of(pane) {
                return Some((pane, state, reported));
            }
        }
    }
    for tab in &task.tabs {
        if Some(tab.id) == task.main_tab || Some(tab.id) == task.refine_tab {
            continue;
        }
        for pane in tab.tree.leaves() {
            if let Some((state, reported)) = state_of(pane) {
                return Some((pane, state, reported));
            }
        }
    }
    None
}

pub(crate) fn decide_send(
    pending: usize,
    agent: Option<(PaneId, AgentState, bool)>,
) -> SendDecision {
    if pending == 0 {
        return SendDecision::NoNotes;
    }
    match agent {
        None => SendDecision::NoAgent,
        Some((pane, AgentState::Idle, true)) => SendDecision::Now(pane),
        Some((pane, AgentState::Idle, false)) => SendDecision::Confirm(pane),
        Some((_, AgentState::Working | AgentState::Blocked, _)) => SendDecision::Wait,
    }
}

pub(crate) fn paste_and_submit(message: &str) -> Vec<u8> {
    let clean = message.replace('\x1b', "");
    format!("\x1b[200~{clean}\x1b[201~\r").into_bytes()
}

pub(crate) fn sent_label(count: usize) -> String {
    if count == 1 {
        "1 comentario enviado al agente".to_string()
    } else {
        format!("{count} comentarios enviados al agente")
    }
}

impl App {
    pub(crate) fn has_notes_tracking(&self) -> bool {
        !self.notes_queue.is_empty()
            || !self.notes_unconfirmed.is_empty()
            || self.notes_confirm.is_some()
    }

    fn remove_from_notes_queue(&mut self, id: TaskId) {
        self.notes_queue.retain(|&queued| queued != id);
    }

    fn prune_notes_queue(&mut self) {
        self.notes_queue
            .retain(|&id| self.session.task(id).is_some_and(|t| !t.is_closed()));
        self.notes_unconfirmed
            .retain(|(id, _, _)| self.session.task(*id).is_some_and(|t| !t.is_closed()));
    }

    pub(crate) fn request_send_notes(&mut self, id: TaskId) {
        self.prune_notes_queue();
        let Some(task) = self.session.task(id).filter(|t| !t.is_closed()) else {
            self.notes_confirm = None;
            self.remove_from_notes_queue(id);
            return;
        };
        let pending = task.pending_notes().len();
        let agent = agent_pane(task, |p| {
            self.panes
                .get(&p)
                .and_then(|pu| pu.agent.as_ref())
                .map(|a| (a.state, a.reported))
        });
        match decide_send(pending, agent) {
            SendDecision::NoNotes => {
                self.notes_confirm = None;
                self.remove_from_notes_queue(id);
                self.toast("No hay comentarios pendientes");
            }
            SendDecision::NoAgent => {
                self.notes_confirm = None;
                self.remove_from_notes_queue(id);
                self.toast(
                    "La tarea no tiene un agente activo: inícialo para enviar los comentarios",
                );
            }
            SendDecision::Now(pane) => {
                self.notes_confirm = None;
                self.send_notes(id, pane);
            }
            SendDecision::Confirm(pane) => {
                if self.notes_confirm == Some((id, pane)) {
                    self.notes_confirm = None;
                    self.send_notes(id, pane);
                } else {
                    self.notes_confirm = Some((id, pane));
                    self.toast(
                        "No se puede confirmar que el agente esté listo. Revisa su terminal y pulsa s otra vez para enviar",
                    );
                }
            }
            SendDecision::Wait => {
                self.notes_confirm = None;
                if !self.notes_queue.contains(&id) {
                    self.notes_queue.push(id);
                }
                self.toast("Los comentarios se enviarán cuando el agente termine su turno");
            }
        }
    }

    pub(crate) fn send_notes(&mut self, id: TaskId, pane: PaneId) {
        if self.session.task(id).is_none_or(Task::is_closed) {
            self.remove_from_notes_queue(id);
            return;
        }
        let has_foreground = self
            .panes
            .get(&pane)
            .is_some_and(|pu| pu.handle.has_foreground_process());
        if !has_foreground {
            self.remove_from_notes_queue(id);
            self.toast("La tarea no tiene un agente activo: inícialo para enviar los comentarios");
            return;
        }
        let bracketed = self.panes.get(&pane).is_some_and(|pu| {
            pu.handle
                .term
                .lock()
                .mode()
                .contains(TermMode::BRACKETED_PASTE)
        });
        if !bracketed {
            self.toast("El agente todavía no acepta texto: inténtalo de nuevo");
            return;
        }
        let (ids, message) = {
            let Some(task) = self.session.task(id).filter(|t| !t.is_closed()) else {
                self.remove_from_notes_queue(id);
                return;
            };
            let pending = task.pending_notes();
            let Some(message) = hw_core::notes_message(&pending) else {
                self.remove_from_notes_queue(id);
                return;
            };
            let ids: Vec<u64> = pending.iter().map(|n| n.id).collect();
            (ids, message)
        };
        self.scroll_to_bottom(pane);
        self.reactor.write(pane, paste_and_submit(&message));
        let count = ids.len();
        if let Some(task) = self.session.task_mut(id) {
            task.mark_notes_sent(&ids, unix_now());
            settle_sent_review(task, &mut self.verify_gate);
        }
        self.notes_unconfirmed.retain(|(_, p, _)| *p != pane);
        self.notes_unconfirmed.push((id, pane, ids));
        self.sync_review_notes();
        self.remove_from_notes_queue(id);
        self.schedule_save();
        self.toast(sent_label(count));
    }

    pub(crate) fn notes_agent_changed(&mut self, pane: PaneId) {
        self.prune_notes_queue();
        if self.notes_confirm.is_some_and(|(_, p)| p == pane) {
            self.notes_confirm = None;
        }
        let state = self
            .panes
            .get(&pane)
            .and_then(|pu| pu.agent.as_ref())
            .map(|a| a.state);
        match ack_step(state) {
            AckStep::Received => {
                self.notes_unconfirmed.retain(|(_, p, _)| *p != pane);
            }
            AckStep::Lost => {
                if self.notes_unconfirmed.iter().any(|(_, p, _)| *p == pane) {
                    let mut kept = Vec::with_capacity(self.notes_unconfirmed.len());
                    let mut lost = Vec::new();
                    for entry in self.notes_unconfirmed.drain(..) {
                        if entry.1 == pane {
                            lost.push((entry.0, entry.2));
                        } else {
                            kept.push(entry);
                        }
                    }
                    self.notes_unconfirmed = kept;
                    let mut released = Vec::new();
                    for (id, ids) in lost {
                        let written = self.verify_gate.take_written(id);
                        if let Some(task) = self.session.task_mut(id) {
                            task.reopen_notes(&ids);
                            if written {
                                task.review_pending = true;
                                released.push(id);
                            }
                        }
                    }
                    for id in released {
                        self.release_review(id);
                    }
                    self.schedule_save();
                    self.sync_review_notes();
                    self.toast("El agente se cerró sin recibir los comentarios: siguen pendientes");
                }
            }
            AckStep::Waiting => {}
        }
        let Some(loc) = self.session.locate(pane) else {
            return;
        };
        let PaneCtx::Task(ki) = loc.ctx else {
            return;
        };
        let Some(task) = self
            .session
            .workspaces
            .get(loc.workspace)
            .and_then(|w| w.tasks.get(ki))
        else {
            return;
        };
        let id = task.id;
        if !self.notes_queue.contains(&id) {
            return;
        }
        let pending = task.pending_notes().len();
        let agent = agent_pane(task, |p| {
            self.panes
                .get(&p)
                .and_then(|pu| pu.agent.as_ref())
                .map(|a| (a.state, a.reported))
        });
        match decide_send(pending, agent) {
            SendDecision::Now(target) => self.send_notes(id, target),
            SendDecision::NoAgent => {
                self.remove_from_notes_queue(id);
                self.toast("El agente se cerró: los comentarios siguen pendientes");
            }
            SendDecision::NoNotes => {
                self.remove_from_notes_queue(id);
            }
            SendDecision::Wait | SendDecision::Confirm(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use hw_core::{PaneTree, SplitDir, Tab, TabId};

    use super::*;

    fn tab_simple(id: u64, pane: u64) -> Tab {
        Tab {
            id: TabId(id),
            name: None,
            tree: PaneTree::Leaf(PaneId(pane)),
            focused: PaneId(pane),
            zoomed: false,
            panes: BTreeMap::new(),
        }
    }

    fn tab_dividida(id: u64, primero: u64, segundo: u64) -> Tab {
        Tab {
            id: TabId(id),
            name: None,
            tree: PaneTree::Split {
                dir: SplitDir::Horizontal,
                ratio: 0.5,
                a: Box::new(PaneTree::Leaf(PaneId(primero))),
                b: Box::new(PaneTree::Leaf(PaneId(segundo))),
            },
            focused: PaneId(primero),
            zoomed: false,
            panes: BTreeMap::new(),
        }
    }

    #[test]
    fn agent_pane_prefiere_tab_principal() {
        let mut task = Task::new(TaskId(1), "T".into(), String::new(), 0);
        task.tabs = vec![tab_simple(1, 10), tab_dividida(2, 20, 21)];
        task.main_tab = Some(TabId(2));

        let estados = HashMap::from([
            (PaneId(10), (AgentState::Idle, true)),
            (PaneId(21), (AgentState::Working, true)),
        ]);
        assert_eq!(
            agent_pane(&task, |p| estados.get(&p).copied()),
            Some((PaneId(21), AgentState::Working, true))
        );

        let ambos_en_principal = HashMap::from([
            (PaneId(20), (AgentState::Idle, false)),
            (PaneId(21), (AgentState::Working, true)),
        ]);
        assert_eq!(
            agent_pane(&task, |p| ambos_en_principal.get(&p).copied()),
            Some((PaneId(20), AgentState::Idle, false))
        );
    }

    #[test]
    fn agent_pane_busca_en_otras_tabs_en_orden() {
        let mut task = Task::new(TaskId(1), "T".into(), String::new(), 0);
        task.tabs = vec![tab_simple(1, 10), tab_simple(2, 20), tab_simple(3, 30)];
        task.main_tab = Some(TabId(2));

        let estados = HashMap::from([
            (PaneId(10), (AgentState::Blocked, true)),
            (PaneId(30), (AgentState::Idle, false)),
        ]);
        assert_eq!(
            agent_pane(&task, |p| estados.get(&p).copied()),
            Some((PaneId(10), AgentState::Blocked, true))
        );

        let solo_tercera = HashMap::from([(PaneId(30), (AgentState::Idle, true))]);
        assert_eq!(
            agent_pane(&task, |p| solo_tercera.get(&p).copied()),
            Some((PaneId(30), AgentState::Idle, true))
        );
    }

    #[test]
    fn agent_pane_nunca_elige_al_refinador() {
        let mut task = Task::new(TaskId(1), "T".into(), String::new(), 0);
        task.tabs = vec![tab_dividida(1, 10, 11)];
        task.refine_tab = Some(TabId(1));
        let idle = |_| Some((AgentState::Idle, true));
        assert_eq!(agent_pane(&task, idle), None);

        task.tabs.push(tab_simple(2, 20));
        for main_tab in [None, Some(TabId(2))] {
            task.main_tab = main_tab;
            assert_eq!(
                agent_pane(&task, idle),
                Some((PaneId(20), AgentState::Idle, true))
            );
        }
        let solo_refinador = |p| (p != PaneId(20)).then_some((AgentState::Idle, true));
        assert_eq!(agent_pane(&task, solo_refinador), None);
    }

    #[test]
    fn agent_pane_sin_agente_devuelve_none() {
        let mut task = Task::new(TaskId(1), "T".into(), String::new(), 0);
        task.tabs = vec![tab_simple(1, 10), tab_simple(2, 20)];
        task.main_tab = Some(TabId(1));

        assert_eq!(agent_pane(&task, |_| None), None);
    }

    #[test]
    fn decide_send_cubre_todas_las_decisiones() {
        let pane = PaneId(7);
        assert_eq!(
            decide_send(0, Some((pane, AgentState::Idle, true))),
            SendDecision::NoNotes
        );
        assert_eq!(
            decide_send(0, Some((pane, AgentState::Idle, false))),
            SendDecision::NoNotes
        );
        assert_eq!(decide_send(0, None), SendDecision::NoNotes);
        assert_eq!(decide_send(2, None), SendDecision::NoAgent);
        assert_eq!(
            decide_send(1, Some((pane, AgentState::Idle, true))),
            SendDecision::Now(pane)
        );
        assert_eq!(
            decide_send(1, Some((pane, AgentState::Idle, false))),
            SendDecision::Confirm(pane)
        );
        assert_eq!(
            decide_send(1, Some((pane, AgentState::Working, true))),
            SendDecision::Wait
        );
        assert_eq!(
            decide_send(1, Some((pane, AgentState::Working, false))),
            SendDecision::Wait
        );
        assert_eq!(
            decide_send(3, Some((pane, AgentState::Blocked, true))),
            SendDecision::Wait
        );
        assert_eq!(
            decide_send(3, Some((pane, AgentState::Blocked, false))),
            SendDecision::Wait
        );
    }

    #[test]
    fn ack_step_cubre_todos_los_estados() {
        assert_eq!(ack_step(Some(AgentState::Working)), AckStep::Received);
        assert_eq!(ack_step(None), AckStep::Lost);
        assert_eq!(ack_step(Some(AgentState::Idle)), AckStep::Waiting);
        assert_eq!(ack_step(Some(AgentState::Blocked)), AckStep::Waiting);
    }

    #[test]
    fn paste_and_submit_envuelve_y_elimina_esc() {
        assert_eq!(paste_and_submit("hola"), b"\x1b[200~hola\x1b[201~\r");
        assert_eq!(
            paste_and_submit("a\x1b[201~b\x1bc\nlinea"),
            b"\x1b[200~a[201~bc\nlinea\x1b[201~\r"
        );
    }

    #[test]
    fn sent_label_singular_y_plural() {
        assert_eq!(sent_label(1), "1 comentario enviado al agente");
        assert_eq!(sent_label(3), "3 comentarios enviados al agente");
        assert_eq!(sent_label(0), "0 comentarios enviados al agente");
    }
}
