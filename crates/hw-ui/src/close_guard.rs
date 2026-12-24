//! Confirmación para cerrar panes con agentes trabajando: el primer intento
//! avisa y repetir la misma acción dentro de `CLOSE_CONFIRM` cierra.

use std::time::{Duration, Instant};

use hw_core::{PaneId, TabId, TaskId, WorkspaceId};

const CLOSE_CONFIRM: Duration = Duration::from_secs(3);

/// Lo que se quiere cerrar. Repetir la acción solo confirma si es lo mismo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingClose {
    Pane(PaneId),
    Tab(TabId),
    Project(WorkspaceId),
    Task(TaskId),
    Merge(TaskId),
    DiscardProposal(TaskId),
    RestoreOriginal(TaskId),
}

#[derive(Debug, PartialEq)]
pub(crate) enum CloseCheck {
    /// Cerrar ahora.
    Close,
    /// Mostrar el aviso y esperar a que se repita la acción.
    Confirm(String),
}

#[derive(Default)]
pub(crate) struct CloseGuard {
    pending: Option<(PendingClose, Instant)>,
}

impl CloseGuard {
    /// `working`: agentes trabajando entre los panes que se cierran (0 si la
    /// confirmación está desactivada). `repeat_hint`: cómo se repite la acción,
    /// por ejemplo "⌘W otra vez".
    pub(crate) fn check(
        &mut self,
        target: PendingClose,
        working: usize,
        repeat_hint: &str,
        now: Instant,
    ) -> CloseCheck {
        if working > 0 {
            let confirmed = self
                .pending
                .is_some_and(|(t, until)| t == target && until > now);
            if !confirmed {
                self.pending = Some((target, now + CLOSE_CONFIRM));
                return CloseCheck::Confirm(if working == 1 {
                    format!("Hay un agente trabajando — {repeat_hint} para cerrar")
                } else {
                    format!("Hay {working} agentes trabajando — {repeat_hint} para cerrar")
                });
            }
        }
        self.pending = None;
        CloseCheck::Close
    }

    pub(crate) fn confirm(&mut self, target: PendingClose, now: Instant) -> bool {
        let confirmed = self.is_armed(target, now);
        self.pending = (!confirmed).then_some((target, now + CLOSE_CONFIRM));
        confirmed
    }

    pub(crate) fn is_armed(&self, target: PendingClose, now: Instant) -> bool {
        self.pending
            .is_some_and(|(t, until)| t == target && until > now)
    }

    pub(crate) fn task_deadline(&self) -> Option<Instant> {
        match self.pending {
            Some((PendingClose::Task(_), until)) => Some(until),
            _ => None,
        }
    }

    /// Cualquier otra acción cancela el aviso pendiente.
    pub(crate) fn cancel(&mut self) {
        self.pending = None;
    }

    /// Olvida el aviso si ya venció.
    pub(crate) fn expire(&mut self, now: Instant) {
        if self.pending.is_some_and(|(_, until)| until <= now) {
            self.pending = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: PendingClose = PendingClose::Pane(PaneId(1));

    #[test]
    fn closes_without_working_agents() {
        let mut g = CloseGuard::default();
        assert_eq!(
            g.check(PANE, 0, "⌘W otra vez", Instant::now()),
            CloseCheck::Close
        );
        assert!(g.pending.is_none());
    }

    #[test]
    fn second_attempt_within_window_closes() {
        let mut g = CloseGuard::default();
        let t0 = Instant::now();
        assert_eq!(
            g.check(PANE, 1, "⌘W otra vez", t0),
            CloseCheck::Confirm("Hay un agente trabajando — ⌘W otra vez para cerrar".into())
        );
        let t1 = t0 + Duration::from_secs(2);
        assert_eq!(g.check(PANE, 1, "⌘W otra vez", t1), CloseCheck::Close);
        assert!(g.pending.is_none());
    }

    #[test]
    fn terminar_una_tarea_pide_repetir_dentro_de_la_ventana() {
        let task = PendingClose::Task(TaskId(3));
        let t0 = Instant::now();
        let mut g = CloseGuard::default();
        assert!(!g.confirm(task, t0));
        assert!(g.is_armed(task, t0));
        assert_eq!(g.task_deadline(), Some(t0 + CLOSE_CONFIRM));
        assert!(g.confirm(task, t0 + Duration::from_secs(1)));
        assert!(!g.is_armed(task, t0));
        assert_eq!(g.task_deadline(), None);

        assert!(!g.confirm(task, t0));
        assert!(!g.confirm(task, t0 + CLOSE_CONFIRM));
        assert!(!g.confirm(PendingClose::Task(TaskId(4)), t0 + CLOSE_CONFIRM));

        g.check(PANE, 1, "x", t0);
        assert_eq!(g.task_deadline(), None);
    }

    #[test]
    fn cada_accion_de_una_tarea_se_confirma_por_separado() {
        let id = TaskId(3);
        let actions = [
            PendingClose::DiscardProposal(id),
            PendingClose::RestoreOriginal(id),
            PendingClose::Task(id),
            PendingClose::Merge(id),
            PendingClose::DiscardProposal(TaskId(4)),
        ];
        let t0 = Instant::now();
        for armed in actions {
            for other in actions.into_iter().filter(|a| *a != armed) {
                let mut g = CloseGuard::default();
                assert!(!g.confirm(armed, t0));
                assert!(!g.confirm(other, t0));
                assert!(!g.confirm(armed, t0));
                assert!(g.confirm(armed, t0));
            }
        }
    }

    #[test]
    fn other_target_expiry_or_cancel_ask_again() {
        let t0 = Instant::now();
        let confirms = |c: CloseCheck| matches!(c, CloseCheck::Confirm(_));

        // Otro destino.
        let mut g = CloseGuard::default();
        g.check(PANE, 1, "x", t0);
        let tab = PendingClose::Tab(TabId(7));
        assert!(confirms(g.check(tab, 1, "x", t0)));

        // El aviso venció.
        let mut g = CloseGuard::default();
        g.check(PANE, 1, "x", t0);
        let late = t0 + CLOSE_CONFIRM;
        g.expire(late);
        assert!(g.pending.is_none());
        assert!(confirms(g.check(PANE, 1, "x", late)));

        // Otra acción en el medio.
        let mut g = CloseGuard::default();
        g.check(PANE, 1, "x", t0);
        g.cancel();
        assert!(confirms(g.check(PANE, 1, "x", t0)));
    }

    #[test]
    fn plural_message() {
        let mut g = CloseGuard::default();
        let c = g.check(
            PendingClose::Project(WorkspaceId(2)),
            3,
            "⌘⇧W otra vez",
            Instant::now(),
        );
        assert_eq!(
            c,
            CloseCheck::Confirm("Hay 3 agentes trabajando — ⌘⇧W otra vez para cerrar".into())
        );
    }
}
