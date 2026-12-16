use hw_core::{Session, TaskId, WorkspaceId, WorkspaceView};

use crate::App;

const MAX_BACK: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Dashboard {
        finished: bool,
    },
    Project {
        workspace: WorkspaceId,
        view: WorkspaceView,
        finished: bool,
    },
}

#[derive(Debug, Default)]
pub(crate) struct Places {
    back: Vec<Place>,
    forward: Vec<Place>,
    current: Option<Place>,
}

impl Places {
    pub(crate) fn visit(&mut self, place: Place) {
        if self.current == Some(place) {
            return;
        }
        if let Some(prev) = self.current.replace(place) {
            self.back.push(prev);
            trim_back(&mut self.back);
        }
        self.forward.clear();
    }

    pub(crate) fn back(&mut self, is_valid: impl Fn(&Place) -> bool) -> Option<Place> {
        step(
            &mut self.back,
            &mut self.forward,
            &mut self.current,
            is_valid,
        )
    }

    pub(crate) fn forward(&mut self, is_valid: impl Fn(&Place) -> bool) -> Option<Place> {
        let next = step(
            &mut self.forward,
            &mut self.back,
            &mut self.current,
            is_valid,
        );
        trim_back(&mut self.back);
        next
    }

    pub(crate) fn go_up(&mut self, parent: Place) {
        if self.current == Some(parent) {
            return;
        }
        if let Some(prev) = self.current.replace(parent) {
            self.forward.push(prev);
        }
    }

    pub(crate) fn forget_task(&mut self, id: TaskId) {
        if self.current.is_some_and(|p| is_task(&p, id)) {
            self.current = None;
        }
        clean_stack(&mut self.back, id, self.current);
        clean_stack(&mut self.forward, id, self.current);
    }
}

fn step(
    from: &mut Vec<Place>,
    to: &mut Vec<Place>,
    current: &mut Option<Place>,
    is_valid: impl Fn(&Place) -> bool,
) -> Option<Place> {
    while let Some(candidate) = from.pop() {
        if *current == Some(candidate) || !is_valid(&candidate) {
            continue;
        }
        if let Some(prev) = current.replace(candidate)
            && is_valid(&prev)
        {
            to.push(prev);
        }
        return Some(candidate);
    }
    None
}

fn trim_back(back: &mut Vec<Place>) {
    if back.len() > MAX_BACK {
        let extra = back.len() - MAX_BACK;
        back.drain(..extra);
    }
}

fn is_task(place: &Place, id: TaskId) -> bool {
    matches!(
        place,
        Place::Project {
            view: WorkspaceView::Task(task_id),
            ..
        } if *task_id == id
    )
}

fn clean_stack(stack: &mut Vec<Place>, id: TaskId, current: Option<Place>) {
    stack.retain(|p| !is_task(p, id));
    stack.dedup();
    if let Some(cur) = current
        && stack.last() == Some(&cur)
    {
        stack.pop();
    }
}

fn place_is_valid(session: &Session, place: &Place) -> bool {
    match *place {
        Place::Dashboard { .. } => !session.workspaces.is_empty(),
        Place::Project {
            workspace, view, ..
        } => session
            .workspaces
            .iter()
            .find(|w| w.id == workspace)
            .is_some_and(|w| match view {
                WorkspaceView::Task(id) => w.tasks.iter().any(|t| t.id == id),
                WorkspaceView::Principal | WorkspaceView::List => true,
            }),
    }
}

impl App {
    pub(crate) fn current_place(&self) -> Option<Place> {
        if self.session.workspaces.is_empty() {
            return None;
        }
        if self.session.dashboard {
            return Some(Place::Dashboard {
                finished: self.task_list.show_finished(),
            });
        }
        let ws = self.session.active_workspace()?;
        let finished = ws.view == WorkspaceView::List && self.task_list.show_finished();
        Some(Place::Project {
            workspace: ws.id,
            view: ws.view,
            finished,
        })
    }

    pub(crate) fn record_place(&mut self) {
        if let Some(place) = self.current_place() {
            self.places.visit(place);
        }
    }

    pub(crate) fn go_back(&mut self) {
        if self.session.review.is_some() {
            self.close_review();
            return;
        }
        let session = &self.session;
        if let Some(target) = self.places.back(|p| place_is_valid(session, p)) {
            self.show_place(target);
            return;
        }
        if !self.session.dashboard
            && let Some(ws) = self.session.active_workspace()
            && matches!(ws.view, WorkspaceView::Task(_))
        {
            let parent = Place::Project {
                workspace: ws.id,
                view: WorkspaceView::List,
                finished: false,
            };
            self.places.go_up(parent);
            self.show_place(parent);
        }
    }

    pub(crate) fn go_forward(&mut self) {
        if self.session.review.is_some() {
            return;
        }
        let session = &self.session;
        if let Some(target) = self.places.forward(|p| place_is_valid(session, p)) {
            self.show_place(target);
        }
    }

    fn show_place(&mut self, place: Place) {
        match place {
            Place::Dashboard { finished } => {
                self.session.dashboard = true;
                self.task_list.open_next_in(finished);
            }
            Place::Project {
                workspace,
                view,
                finished,
            } => {
                let Some(idx) = self
                    .session
                    .workspaces
                    .iter()
                    .position(|w| w.id == workspace)
                else {
                    return;
                };
                self.session.activate_workspace(idx);
                self.session.set_view(view);
                if view == WorkspaceView::List {
                    self.task_list.open_next_in(finished);
                }
            }
        }
        self.after_layout_change();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dash(finished: bool) -> Place {
        Place::Dashboard { finished }
    }

    fn list(ws: u64) -> Place {
        Place::Project {
            workspace: WorkspaceId(ws),
            view: WorkspaceView::List,
            finished: false,
        }
    }

    fn principal(ws: u64) -> Place {
        Place::Project {
            workspace: WorkspaceId(ws),
            view: WorkspaceView::Principal,
            finished: false,
        }
    }

    fn task(ws: u64, id: u64) -> Place {
        Place::Project {
            workspace: WorkspaceId(ws),
            view: WorkspaceView::Task(TaskId(id)),
            finished: false,
        }
    }

    #[test]
    fn visitas_repetidas_no_duplican_historial() {
        let mut p = Places::default();
        p.visit(dash(false));
        p.visit(dash(false));
        assert_eq!(p.back(|_| true), None);

        p.visit(list(1));
        p.visit(list(1));
        assert_eq!(p.back(|_| true), Some(dash(false)));
        assert_eq!(p.back(|_| true), None);
    }

    #[test]
    fn atras_y_adelante_ida_y_vuelta() {
        let mut p = Places::default();
        p.visit(dash(false));
        p.visit(list(1));
        p.visit(task(1, 10));

        assert_eq!(p.back(|_| true), Some(list(1)));
        assert_eq!(p.back(|_| true), Some(dash(false)));
        assert_eq!(p.back(|_| true), None);

        assert_eq!(p.forward(|_| true), Some(list(1)));
        assert_eq!(p.forward(|_| true), Some(task(1, 10)));
        assert_eq!(p.forward(|_| true), None);
    }

    #[test]
    fn visitar_vacia_pila_adelante() {
        let mut p = Places::default();
        p.visit(dash(false));
        p.visit(list(1));
        p.visit(task(1, 10));

        assert_eq!(p.back(|_| true), Some(list(1)));
        p.visit(principal(2));

        assert_eq!(p.forward(|_| true), None);
        assert_eq!(p.back(|_| true), Some(list(1)));
        assert_eq!(p.back(|_| true), Some(dash(false)));
        assert_eq!(p.back(|_| true), None);
    }

    #[test]
    fn limite_de_cincuenta_descarta_mas_antiguos() {
        let mut p = Places::default();
        for i in 0..=51 {
            p.visit(list(i));
        }

        for expected in (1..=50).rev() {
            assert_eq!(p.back(|_| true), Some(list(expected)));
        }
        assert_eq!(p.back(|_| true), None);
    }

    #[test]
    fn salta_lugares_invalidos() {
        let mut p = Places::default();
        p.visit(dash(false));
        p.visit(list(1));
        p.visit(task(1, 10));
        p.visit(task(1, 20));

        assert_eq!(p.back(|place| *place != task(1, 10)), Some(list(1)));
        assert_eq!(p.forward(|_| true), Some(task(1, 20)));

        assert_eq!(p.back(|place| *place != task(1, 20)), Some(list(1)));
        assert_eq!(p.forward(|_| true), None);
    }

    #[test]
    fn none_sin_destino_mantiene_actual() {
        let mut p = Places::default();
        assert_eq!(p.back(|_| true), None);
        assert_eq!(p.forward(|_| true), None);

        p.visit(dash(false));
        p.visit(list(1));

        assert_eq!(p.back(|_| false), None);
        assert_eq!(p.current, Some(list(1)));
        assert_eq!(p.forward(|_| true), None);
        assert_eq!(p.current, Some(list(1)));
    }

    #[test]
    fn go_up_y_despues_adelante() {
        let mut p = Places::default();
        p.visit(task(1, 10));
        p.go_up(list(1));

        assert_eq!(p.back(|_| true), None);
        assert_eq!(p.forward(|_| true), Some(task(1, 10)));
        assert_eq!(p.back(|_| true), Some(list(1)));
    }

    #[test]
    fn forget_task_colapsa_duplicados_y_limpia_punta() {
        let mut p = Places::default();
        p.visit(dash(false));
        p.visit(task(1, 10));
        p.visit(dash(false));
        p.visit(list(1));
        p.visit(task(1, 10));
        p.visit(list(1));
        p.visit(task(1, 10));
        p.visit(principal(2));

        assert_eq!(p.back(|_| true), Some(task(1, 10)));
        assert_eq!(p.back(|_| true), Some(list(1)));

        p.forget_task(TaskId(10));

        assert_eq!(p.current, Some(list(1)));
        assert_eq!(p.back, vec![dash(false)]);
        assert_eq!(p.forward, vec![principal(2)]);
        assert_eq!(p.back(|_| true), Some(dash(false)));
        assert_eq!(p.back(|_| true), None);
    }

    #[test]
    fn forget_task_con_lugar_actual() {
        let mut p = Places::default();
        p.visit(dash(false));
        p.visit(Place::Project {
            workspace: WorkspaceId(1),
            view: WorkspaceView::Task(TaskId(10)),
            finished: true,
        });
        p.visit(dash(false));
        p.visit(task(1, 10));
        p.visit(task(1, 20));
        assert_eq!(p.back(|_| true), Some(task(1, 10)));

        p.forget_task(TaskId(10));

        assert_eq!(p.current, None);
        assert_eq!(p.back, vec![dash(false)]);
        assert_eq!(p.forward, vec![task(1, 20)]);

        assert_eq!(p.back(|_| true), Some(dash(false)));
        assert_eq!(p.forward(|_| true), Some(task(1, 20)));
        assert_eq!(p.back(|_| true), Some(dash(false)));
    }
}
