use std::collections::HashSet;
use std::path::Path;

use hw_core::{AgentStatus, PaneId, Task, TaskId, TaskStatus, WorkspaceId, WorkspaceView};

use crate::task_close::{CloseKind, close_block_reason, confirm_message};
use crate::{App, keys, view};

pub(crate) const TASK_LIST_KEYS: &[(&str, &str)] = &[
    ("↑↓  jk", "Mover selección"),
    ("↩", "Entrar a la tarea"),
    ("l", "Lanzar la tarea con su descripción como prompt"),
    ("r", "Crear el PR"),
    ("v", "Ver los cambios"),
    ("o", "Abrir el PR en GitHub"),
    ("n", "Nueva tarea"),
    ("p", "Ir a las terminales del proyecto"),
    ("⌫  d", "Borrar tarea pendiente"),
    ("c", "Cerrar la tarea (quita el worktree)"),
    ("x", "Descartar la tarea y sus cambios"),
];

pub(crate) const TASK_DETAIL_KEYS: &[(&str, &str)] = &[
    (
        "l",
        "Lanzar la tarea pendiente con su descripción como prompt",
    ),
    ("a", "Iniciar el agente sin prompt"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskDetailAction {
    Launch { with_prompt: bool },
    Relaunch,
    OpenAgent,
    Ignore,
}

pub(crate) fn can_relaunch(task: &Task, missing_worktree: bool) -> bool {
    missing_worktree
        && task.use_worktree
        && task.is_launched()
        && task.worktree.is_some()
        && task.branch.as_deref().is_some_and(|b| !b.is_empty())
}

pub(crate) fn worktree_to_check(task: &Task, skip: bool) -> Option<&Path> {
    if skip || !task.use_worktree || !task.is_launched() {
        return None;
    }
    task.worktree.as_deref()
}

pub(crate) fn decide_task_detail_action(
    task: &Task,
    busy: bool,
    missing_worktree: bool,
    with_prompt: bool,
) -> TaskDetailAction {
    if busy || task.status == TaskStatus::Closed {
        return TaskDetailAction::Ignore;
    }
    if task.status == TaskStatus::Pending && task.worktree.is_none() {
        return TaskDetailAction::Launch { with_prompt };
    }
    if with_prompt {
        if can_relaunch(task, missing_worktree) {
            return TaskDetailAction::Relaunch;
        }
        return TaskDetailAction::Ignore;
    }
    if !missing_worktree && task.has_workdir() {
        return TaskDetailAction::OpenAgent;
    }
    TaskDetailAction::Ignore
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchAction {
    Launch,
    Relaunch,
    AlreadyLaunched,
    Ignore,
}

pub(crate) fn decide_launch(task: &Task, busy: bool, missing_worktree: bool) -> LaunchAction {
    if busy {
        return LaunchAction::Ignore;
    }
    if task.status == TaskStatus::Pending && task.worktree.is_none() {
        LaunchAction::Launch
    } else if can_relaunch(task, missing_worktree) {
        LaunchAction::Relaunch
    } else {
        LaunchAction::AlreadyLaunched
    }
}

pub(crate) fn task_detail_launch(mods: u8, key: Option<&str>, text: Option<&str>) -> Option<bool> {
    match task_list_token(mods, key, text).as_deref() {
        Some("l") => Some(true),
        Some("a") => Some(false),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeleteStep {
    NotDeletable,
    Arm(String),
    Confirm(TaskId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CloseStep {
    NotAllowed(&'static str),
    Arm(String),
    Confirm(TaskId, CloseKind),
}

pub(crate) fn neighbor_after_removal(ids: &[TaskId], removed: TaskId) -> Option<TaskId> {
    let idx = ids.iter().position(|&id| id == removed)?;
    ids.get(idx + 1)
        .or_else(|| idx.checked_sub(1).and_then(|i| ids.get(i)))
        .copied()
}

pub(crate) fn close_kind_for(token: Option<&str>) -> Option<CloseKind> {
    match token {
        Some("c") => Some(CloseKind::Close),
        Some("x") => Some(CloseKind::Discard),
        _ => None,
    }
}

pub(crate) fn main_tab_agent_status(
    task: &Task,
    pane_status: impl Fn(PaneId) -> Option<AgentStatus>,
) -> Option<AgentStatus> {
    let tab = task.tabs.iter().find(|t| Some(t.id) == task.main_tab)?;
    view::most_urgent(tab.tree.leaves().into_iter().filter_map(pane_status))
}

#[derive(Debug, Default, Clone)]
pub struct TaskListState {
    pub selected: Option<TaskId>,
    pub pending_delete: Option<TaskId>,
    pub(crate) pending_close: Option<(TaskId, CloseKind)>,
    workspace: Option<WorkspaceId>,
    in_list: bool,
    missing_worktrees: HashSet<TaskId>,
}

impl TaskListState {
    pub(crate) fn new(workspace: Option<WorkspaceId>) -> Self {
        Self {
            selected: None,
            pending_delete: None,
            pending_close: None,
            workspace,
            in_list: false,
            missing_worktrees: HashSet::new(),
        }
    }

    pub(crate) fn is_missing(&self, id: TaskId) -> bool {
        self.missing_worktrees.contains(&id)
    }

    pub(crate) fn mark_missing(&mut self, id: TaskId) -> bool {
        self.missing_worktrees.insert(id)
    }

    pub(crate) fn clear_missing(&mut self, id: TaskId) -> bool {
        self.missing_worktrees.remove(&id)
    }

    pub(crate) fn refresh_missing_worktrees<'a>(
        &mut self,
        tasks: impl IntoIterator<Item = &'a Task>,
        skip: impl Fn(TaskId) -> bool,
        mut is_dir: impl FnMut(&Path) -> bool,
    ) {
        for task in tasks {
            if skip(task.id) {
                continue;
            }
            let Some(path) = worktree_to_check(task, false) else {
                self.missing_worktrees.remove(&task.id);
                continue;
            };
            if is_dir(path) {
                self.missing_worktrees.remove(&task.id);
            } else {
                self.missing_worktrees.insert(task.id);
            }
        }
    }

    pub(crate) fn move_selection(&mut self, ids: &[TaskId], delta: isize) -> bool {
        if ids.is_empty() {
            return self.selected.take().is_some();
        }
        let next = match self
            .selected
            .and_then(|sel| ids.iter().position(|&id| id == sel))
        {
            Some(idx) if delta < 0 => ids[idx.saturating_sub(1)],
            Some(idx) if delta > 0 => ids[(idx + 1).min(ids.len() - 1)],
            Some(idx) => ids[idx],
            None => ids[0],
        };
        let changed = self.selected != Some(next);
        self.selected = Some(next);
        changed
    }

    pub(crate) fn cancel_delete(&mut self) -> bool {
        self.pending_delete.take().is_some()
    }

    pub(crate) fn request_delete(&mut self, task: &Task) -> DeleteStep {
        if task.status != TaskStatus::Pending || task.worktree.is_some() {
            self.pending_delete = None;
            return DeleteStep::NotDeletable;
        }
        if self.pending_delete == Some(task.id) {
            self.pending_delete = None;
            return DeleteStep::Confirm(task.id);
        }
        self.pending_delete = Some(task.id);
        DeleteStep::Arm(format!("⌫ otra vez para borrar «{}»", task.title))
    }

    pub(crate) fn cancel_close(&mut self) -> bool {
        self.pending_close.take().is_some()
    }

    pub(crate) fn request_close(
        &mut self,
        task: &Task,
        kind: CloseKind,
        busy: bool,
        main_agent: Option<AgentStatus>,
    ) -> CloseStep {
        if let Some(reason) = close_block_reason(task, kind, busy) {
            self.pending_close = None;
            return CloseStep::NotAllowed(reason);
        }
        if self.pending_close == Some((task.id, kind)) {
            self.pending_close = None;
            return CloseStep::Confirm(task.id, kind);
        }
        self.pending_close = Some((task.id, kind));
        CloseStep::Arm(confirm_message(kind, task, main_agent))
    }

    pub(crate) fn sync_context(
        &mut self,
        workspace: Option<WorkspaceId>,
        view: Option<WorkspaceView>,
    ) -> bool {
        let in_list = view == Some(WorkspaceView::List);
        let workspace_changed = self.workspace != workspace;
        let opened = in_list && workspace.is_some() && (!self.in_list || workspace_changed);
        if !in_list || workspace_changed {
            self.pending_delete = None;
            self.pending_close = None;
        }
        if let Some(WorkspaceView::Task(id)) = view {
            self.selected = Some(id);
        } else if workspace_changed {
            self.selected = None;
        }
        self.workspace = workspace;
        self.in_list = in_list;
        opened
    }
}

fn task_list_token(mods: u8, key: Option<&str>, text: Option<&str>) -> Option<String> {
    if mods & (keys::MOD_CMD | keys::MOD_CTRL | keys::MOD_ALT) != 0 {
        return None;
    }
    match key {
        Some(k @ ("up" | "down" | "enter" | "backspace")) if mods == 0 => Some(k.to_string()),
        _ => text.map(str::to_string),
    }
}

impl App {
    pub(crate) fn in_task_list(&self) -> bool {
        self.session
            .active_workspace()
            .is_some_and(|w| w.view == WorkspaceView::List)
    }

    pub(crate) fn empty_task_view(&self) -> Option<TaskId> {
        let ws = self.session.active_workspace()?;
        match ws.view {
            WorkspaceView::Task(id) if ws.active_tab().is_none() => Some(id),
            _ => None,
        }
    }

    pub(crate) fn task_detail_input(
        &mut self,
        id: TaskId,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
    ) {
        let Some(with_prompt) = task_detail_launch(mods, key, text) else {
            return;
        };
        let busy = self.task_busy(id);
        let missing = self.task_list.is_missing(id);
        let Some(task) = self.session.task(id) else {
            return;
        };
        match decide_task_detail_action(task, busy, missing, with_prompt) {
            TaskDetailAction::Launch { with_prompt } => {
                self.launch_task(id, with_prompt);
            }
            TaskDetailAction::Relaunch => {
                self.relaunch_task(id);
            }
            TaskDetailAction::OpenAgent => {
                self.open_task_agent(id);
            }
            TaskDetailAction::Ignore => {}
        }
    }

    pub(crate) fn task_live_status(&self, task: &Task) -> Option<AgentStatus> {
        view::most_urgent(
            task.tabs
                .iter()
                .flat_map(|t| t.tree.leaves())
                .filter_map(|p| self.panes.get(&p))
                .filter_map(|pu| pu.agent.as_ref())
                .map(|a| a.status()),
        )
    }

    pub(crate) fn visible_tasks(&self) -> Vec<(&Task, Option<AgentStatus>)> {
        let Some(ws) = self.session.active_workspace() else {
            return Vec::new();
        };
        hw_core::sort_for_list(ws.tasks.iter().map(|t| (t, self.task_live_status(t))))
    }

    pub(crate) fn prune_task_list(&mut self) {
        let (ws_id, view) = match self.session.active_workspace() {
            Some(ws) => (Some(ws.id), Some(ws.view)),
            None => (None, None),
        };
        if self.task_list.sync_context(ws_id, view)
            && let Some(ws) = self.session.active_workspace()
        {
            let launches = &self.launches;
            let close_ops = &self.close_ops;
            self.task_list.refresh_missing_worktrees(
                &ws.tasks,
                |id| launches.is_launching(id) || close_ops.is_closing(id),
                Path::is_dir,
            );
        }
    }

    pub(crate) fn toggle_task_list(&mut self) {
        if self.session.toggle_task_list() {
            self.after_layout_change();
        }
    }

    pub(crate) fn open_task(&mut self, id: TaskId) {
        if self.visible_tasks().iter().any(|(t, _)| t.id == id) {
            self.task_list.selected = Some(id);
            self.session.set_view(WorkspaceView::Task(id));
            self.after_layout_change();
        }
    }

    pub(crate) fn open_principal(&mut self) {
        self.session.set_view(WorkspaceView::Principal);
        self.after_layout_change();
    }

    pub(crate) fn task_list_input(&mut self, mods: u8, key: Option<&str>, text: Option<&str>) {
        let token = task_list_token(mods, key, text);
        let is_delete = matches!(token.as_deref(), Some("backspace" | "d"));
        if !is_delete && self.task_list.cancel_delete() {
            self.needs_redraw = true;
        }
        let close_kind = close_kind_for(token.as_deref());
        if close_kind.is_none() && self.task_list.cancel_close() {
            self.needs_redraw = true;
        }
        let Some(token) = token else {
            return;
        };
        match token.as_str() {
            "up" | "k" => {
                let ids: Vec<TaskId> = self
                    .visible_tasks()
                    .into_iter()
                    .map(|(t, _)| t.id)
                    .collect();
                if self.task_list.move_selection(&ids, -1) {
                    self.needs_redraw = true;
                }
            }
            "down" | "j" => {
                let ids: Vec<TaskId> = self
                    .visible_tasks()
                    .into_iter()
                    .map(|(t, _)| t.id)
                    .collect();
                if self.task_list.move_selection(&ids, 1) {
                    self.needs_redraw = true;
                }
            }
            "enter" => {
                if let Some(id) = self.task_list.selected
                    && self.visible_tasks().iter().any(|(t, _)| t.id == id)
                {
                    self.session.set_view(WorkspaceView::Task(id));
                    self.after_layout_change();
                }
            }
            "l" => self.launch_selected_task(),
            "r" => {
                if let Some(id) = self.selected_visible_task() {
                    self.create_pr(id);
                }
            }
            "v" => {
                if let Some(id) = self.selected_visible_task() {
                    self.show_task_diff(id);
                }
            }
            "o" => {
                if let Some(id) = self.selected_visible_task() {
                    self.open_task_pr(id);
                }
            }
            "n" => self.open_task_modal(),
            "p" => {
                self.session.set_view(WorkspaceView::Principal);
                self.after_layout_change();
            }
            "backspace" | "d" => self.delete_selected_task(),
            "c" | "x" => {
                if let Some(kind) = close_kind {
                    self.close_selected_task(kind);
                }
            }
            _ => {}
        }
    }

    fn selected_visible_task(&self) -> Option<TaskId> {
        let id = self.task_list.selected?;
        self.visible_tasks()
            .iter()
            .any(|(t, _)| t.id == id)
            .then_some(id)
    }

    fn launch_selected_task(&mut self) {
        let Some(id) = self.task_list.selected else {
            return;
        };
        if !self.visible_tasks().iter().any(|(t, _)| t.id == id) {
            return;
        }
        let busy = self.task_busy(id);
        let missing = self.task_list.is_missing(id);
        let Some(task) = self.session.task(id) else {
            return;
        };
        match decide_launch(task, busy, missing) {
            LaunchAction::Launch => {
                self.launch_task(id, true);
            }
            LaunchAction::Relaunch => {
                self.relaunch_task(id);
            }
            LaunchAction::AlreadyLaunched => {
                self.toast("La tarea ya está lanzada");
            }
            LaunchAction::Ignore => {}
        }
    }

    fn close_selected_task(&mut self, kind: CloseKind) {
        let Some(id) = self.selected_visible_task() else {
            self.task_list.cancel_close();
            return;
        };
        let busy = self.task_busy(id);
        let step = {
            let Some(task) = self.session.task(id) else {
                self.task_list.cancel_close();
                return;
            };
            let main_agent = main_tab_agent_status(task, |p| {
                self.panes
                    .get(&p)
                    .and_then(|pu| pu.agent.as_ref())
                    .map(|a| a.status())
            });
            self.task_list.request_close(task, kind, busy, main_agent)
        };
        match step {
            CloseStep::NotAllowed(msg) => self.toast(msg),
            CloseStep::Arm(msg) => self.toast(msg),
            CloseStep::Confirm(id, kind) => {
                self.toast = None;
                self.close_task(id, kind);
            }
        }
    }

    fn delete_selected_task(&mut self) {
        let Some(sel) = self.task_list.selected else {
            self.task_list.cancel_delete();
            return;
        };
        let ids: Vec<TaskId> = self
            .visible_tasks()
            .into_iter()
            .map(|(t, _)| t.id)
            .collect();
        let Some(idx) = ids.iter().position(|&id| id == sel) else {
            self.task_list.cancel_delete();
            return;
        };
        let step = {
            let Some(task) = self.session.task(sel) else {
                self.task_list.cancel_delete();
                return;
            };
            self.task_list.request_delete(task)
        };
        match step {
            DeleteStep::NotDeletable => {
                self.toast("Por ahora solo se pueden borrar tareas pendientes");
            }
            DeleteStep::Arm(msg) => {
                self.toast(msg);
            }
            DeleteStep::Confirm(id) => {
                if self.session.remove_task(id).is_some() {
                    self.task_list.clear_missing(id);
                    self.task_list.selected = ids
                        .get(idx + 1)
                        .or_else(|| idx.checked_sub(1).and_then(|i| ids.get(i)))
                        .copied();
                    self.toast = None;
                    self.after_layout_change();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn mover_seleccion_sin_seleccion_en_bordes_y_con_id_inexistente() {
        let ids = [TaskId(10), TaskId(20), TaskId(30)];
        let mut st = TaskListState::default();

        assert!(st.move_selection(&ids, 1));
        assert_eq!(st.selected, Some(TaskId(10)));

        assert!(!st.move_selection(&ids, -1));
        assert_eq!(st.selected, Some(TaskId(10)));

        assert!(st.move_selection(&ids, 1));
        assert_eq!(st.selected, Some(TaskId(20)));

        assert!(st.move_selection(&ids, 1));
        assert_eq!(st.selected, Some(TaskId(30)));

        assert!(!st.move_selection(&ids, 1));
        assert_eq!(st.selected, Some(TaskId(30)));

        assert!(st.move_selection(&ids, -1));
        assert_eq!(st.selected, Some(TaskId(20)));

        st.selected = Some(TaskId(999));
        assert!(st.move_selection(&ids, -1));
        assert_eq!(st.selected, Some(TaskId(10)));

        st.selected = None;
        assert!(st.move_selection(&ids, -1));
        assert_eq!(st.selected, Some(TaskId(10)));

        assert!(st.move_selection(&[], 1));
        assert_eq!(st.selected, None);
        assert!(!st.move_selection(&[], 1));
    }

    #[test]
    fn borrado_en_dos_pasos_cancelacion_y_restricciones() {
        let pending = Task::new(TaskId(1), "Arreglar test".into(), String::new(), 10);
        let mut active = Task::new(TaskId(2), "Activa".into(), String::new(), 20);
        active.status = TaskStatus::Active;
        let mut with_wt = Task::new(TaskId(3), "Con worktree".into(), String::new(), 30);
        with_wt.worktree = Some(PathBuf::from("/tmp/wt"));

        let mut st = TaskListState::default();

        assert_eq!(
            st.request_delete(&pending),
            DeleteStep::Arm("⌫ otra vez para borrar «Arreglar test»".into())
        );
        assert_eq!(st.pending_delete, Some(TaskId(1)));

        assert!(st.cancel_delete());
        assert_eq!(st.pending_delete, None);
        assert!(!st.cancel_delete());

        assert_eq!(
            st.request_delete(&pending),
            DeleteStep::Arm("⌫ otra vez para borrar «Arreglar test»".into())
        );
        assert_eq!(st.request_delete(&pending), DeleteStep::Confirm(TaskId(1)));
        assert_eq!(st.pending_delete, None);

        assert_eq!(
            st.request_delete(&pending),
            DeleteStep::Arm("⌫ otra vez para borrar «Arreglar test»".into())
        );
        assert_eq!(st.request_delete(&active), DeleteStep::NotDeletable);
        assert_eq!(st.pending_delete, None);

        assert_eq!(st.request_delete(&with_wt), DeleteStep::NotDeletable);
        assert_eq!(st.pending_delete, None);
    }

    #[test]
    fn sync_context_descarta_borrado_al_cambiar_proyecto_o_vista() {
        let ws1 = WorkspaceId(1);
        let ws2 = WorkspaceId(2);
        let mut st = TaskListState::new(Some(ws1));

        st.pending_delete = Some(TaskId(7));
        st.sync_context(Some(ws1), Some(WorkspaceView::List));
        assert_eq!(st.pending_delete, Some(TaskId(7)));

        st.sync_context(Some(ws2), Some(WorkspaceView::List));
        assert_eq!(st.pending_delete, None);

        st.pending_delete = Some(TaskId(8));
        st.sync_context(Some(ws2), Some(WorkspaceView::Principal));
        assert_eq!(st.pending_delete, None);
    }

    #[test]
    fn sync_context_detecta_apertura_y_cambio_de_proyecto() {
        let ws1 = WorkspaceId(1);
        let ws2 = WorkspaceId(2);
        let mut st = TaskListState::new(Some(ws1));

        assert!(st.sync_context(Some(ws1), Some(WorkspaceView::List)));
        assert!(!st.sync_context(Some(ws1), Some(WorkspaceView::List)));
        assert!(!st.sync_context(Some(ws1), Some(WorkspaceView::Principal)));
        assert!(!st.sync_context(Some(ws1), Some(WorkspaceView::Principal)));
        assert!(st.sync_context(Some(ws1), Some(WorkspaceView::List)));
        assert!(!st.sync_context(Some(ws1), Some(WorkspaceView::List)));

        assert!(st.sync_context(Some(ws2), Some(WorkspaceView::List)));
        assert!(!st.sync_context(Some(ws2), Some(WorkspaceView::List)));

        assert!(!st.sync_context(Some(ws1), Some(WorkspaceView::Principal)));
        assert!(st.sync_context(Some(ws1), Some(WorkspaceView::List)));

        assert!(!st.sync_context(None, None));
        assert!(!st.sync_context(None, Some(WorkspaceView::List)));
    }

    #[test]
    fn sync_context_actualiza_seleccion_al_entrar_a_tarea_y_al_cambiar_proyecto() {
        let ws1 = WorkspaceId(1);
        let ws2 = WorkspaceId(2);
        let mut st = TaskListState::new(Some(ws1));
        st.selected = Some(TaskId(10));
        st.pending_delete = Some(TaskId(10));
        st.pending_close = Some((TaskId(10), CloseKind::Close));

        assert!(!st.sync_context(Some(ws1), Some(WorkspaceView::Task(TaskId(20)))));
        assert_eq!(st.selected, Some(TaskId(20)));
        assert_eq!(st.pending_delete, None);
        assert_eq!(st.pending_close, None);

        assert!(st.sync_context(Some(ws1), Some(WorkspaceView::List)));
        assert_eq!(st.selected, Some(TaskId(20)));

        assert!(!st.sync_context(Some(ws2), Some(WorkspaceView::Task(TaskId(30)))));
        assert_eq!(st.selected, Some(TaskId(30)));

        assert!(st.sync_context(Some(ws2), Some(WorkspaceView::List)));
        assert_eq!(st.selected, Some(TaskId(30)));

        assert!(!st.sync_context(Some(ws1), Some(WorkspaceView::Principal)));
        assert_eq!(st.selected, None);
    }

    #[test]
    fn seleccion_y_actualizacion_de_worktrees_faltantes() {
        let mut active_ok = Task::new(TaskId(1), "Activa ok".into(), String::new(), 10);
        active_ok.status = TaskStatus::Active;
        active_ok.worktree = Some(PathBuf::from("/tmp/wt/ok"));

        let mut active_missing = Task::new(TaskId(2), "Activa falta".into(), String::new(), 20);
        active_missing.status = TaskStatus::Active;
        active_missing.worktree = Some(PathBuf::from("/tmp/wt/missing-active"));

        let mut with_pr_missing = Task::new(TaskId(3), "PR falta".into(), String::new(), 30);
        with_pr_missing.status = TaskStatus::WithPr;
        with_pr_missing.worktree = Some(PathBuf::from("/tmp/wt/missing-pr"));

        let mut pending_with_wt = Task::new(TaskId(4), "Pendiente".into(), String::new(), 40);
        pending_with_wt.worktree = Some(PathBuf::from("/tmp/wt/pending"));

        let mut closed_with_wt = Task::new(TaskId(5), "Cerrada".into(), String::new(), 50);
        closed_with_wt.status = TaskStatus::Closed;
        closed_with_wt.worktree = Some(PathBuf::from("/tmp/wt/closed"));

        let mut active_no_wt = Task::new(TaskId(6), "Sin ruta".into(), String::new(), 60);
        active_no_wt.status = TaskStatus::Active;

        let mut launching_missing = Task::new(TaskId(7), "Lanzando".into(), String::new(), 70);
        launching_missing.status = TaskStatus::Active;
        launching_missing.worktree = Some(PathBuf::from("/tmp/wt/launching"));

        let mut closing_missing = Task::new(TaskId(8), "Cerrando".into(), String::new(), 80);
        closing_missing.status = TaskStatus::WithPr;
        closing_missing.worktree = Some(PathBuf::from("/tmp/wt/closing"));

        assert_eq!(
            worktree_to_check(&active_ok, false),
            Some(Path::new("/tmp/wt/ok"))
        );
        assert_eq!(worktree_to_check(&active_ok, true), None);
        assert_eq!(
            worktree_to_check(&with_pr_missing, false),
            Some(Path::new("/tmp/wt/missing-pr"))
        );
        assert_eq!(worktree_to_check(&pending_with_wt, false), None);
        assert_eq!(worktree_to_check(&closed_with_wt, false), None);
        assert_eq!(worktree_to_check(&active_no_wt, false), None);

        let tasks = [
            active_ok,
            active_missing,
            with_pr_missing,
            pending_with_wt,
            closed_with_wt,
            active_no_wt,
            launching_missing,
            closing_missing,
        ];

        let mut st = TaskListState::default();
        st.mark_missing(TaskId(1));
        st.mark_missing(TaskId(5));
        st.mark_missing(TaskId(7));
        st.mark_missing(TaskId(99));

        let mut checked = Vec::new();
        st.refresh_missing_worktrees(
            &tasks,
            |id| matches!(id, TaskId(7) | TaskId(8)),
            |path| {
                checked.push(path.to_path_buf());
                path == Path::new("/tmp/wt/ok")
            },
        );

        assert_eq!(
            checked,
            vec![
                PathBuf::from("/tmp/wt/ok"),
                PathBuf::from("/tmp/wt/missing-active"),
                PathBuf::from("/tmp/wt/missing-pr"),
            ]
        );
        assert!(!st.is_missing(TaskId(1)));
        assert!(st.is_missing(TaskId(2)));
        assert!(st.is_missing(TaskId(3)));
        assert!(!st.is_missing(TaskId(4)));
        assert!(!st.is_missing(TaskId(5)));
        assert!(!st.is_missing(TaskId(6)));
        assert!(st.is_missing(TaskId(7)));
        assert!(!st.is_missing(TaskId(8)));
        assert!(st.is_missing(TaskId(99)));
    }

    #[test]
    fn lanzar_con_l_segun_estado_worktree_marca_y_en_curso() {
        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        let mut active = Task::new(TaskId(2), "Activa".into(), String::new(), 20);
        active.status = TaskStatus::Active;
        active.worktree = Some(PathBuf::from("/tmp/wt/active"));
        active.branch = Some("hw/activa".into());
        let mut with_pr = Task::new(TaskId(3), "Con PR".into(), String::new(), 30);
        with_pr.status = TaskStatus::WithPr;
        with_pr.worktree = Some(PathBuf::from("/tmp/wt/pr"));
        with_pr.branch = Some("hw/con-pr".into());
        let mut closed = Task::new(TaskId(4), "Cerrada".into(), String::new(), 40);
        closed.status = TaskStatus::Closed;
        closed.worktree = Some(PathBuf::from("/tmp/wt/closed"));
        closed.branch = Some("hw/cerrada".into());
        let mut with_wt = Task::new(TaskId(5), "Con worktree".into(), String::new(), 50);
        with_wt.worktree = Some(PathBuf::from("/tmp/wt"));
        with_wt.branch = Some("hw/wt".into());
        let mut active_no_branch = Task::new(TaskId(6), "Sin rama".into(), String::new(), 60);
        active_no_branch.status = TaskStatus::Active;
        active_no_branch.worktree = Some(PathBuf::from("/tmp/wt/no-branch"));
        let mut active_no_wt = Task::new(TaskId(7), "Sin wt".into(), String::new(), 70);
        active_no_wt.status = TaskStatus::Active;
        active_no_wt.branch = Some("hw/sin-wt".into());

        assert_eq!(decide_launch(&pending, false, false), LaunchAction::Launch);
        assert_eq!(decide_launch(&pending, false, true), LaunchAction::Launch);
        assert_eq!(decide_launch(&pending, true, false), LaunchAction::Ignore);
        assert_eq!(
            decide_launch(&active, false, false),
            LaunchAction::AlreadyLaunched
        );
        assert_eq!(decide_launch(&active, false, true), LaunchAction::Relaunch);
        assert_eq!(decide_launch(&active, true, false), LaunchAction::Ignore);
        assert_eq!(decide_launch(&active, true, true), LaunchAction::Ignore);
        assert_eq!(
            decide_launch(&with_pr, false, false),
            LaunchAction::AlreadyLaunched
        );
        assert_eq!(decide_launch(&with_pr, false, true), LaunchAction::Relaunch);
        assert_eq!(
            decide_launch(&closed, false, false),
            LaunchAction::AlreadyLaunched
        );
        assert_eq!(
            decide_launch(&closed, false, true),
            LaunchAction::AlreadyLaunched
        );
        assert_eq!(
            decide_launch(&with_wt, false, false),
            LaunchAction::AlreadyLaunched
        );
        assert_eq!(
            decide_launch(&with_wt, false, true),
            LaunchAction::AlreadyLaunched
        );
        assert_eq!(
            decide_launch(&active_no_branch, false, true),
            LaunchAction::AlreadyLaunched
        );
        assert_eq!(
            decide_launch(&active_no_wt, false, true),
            LaunchAction::AlreadyLaunched
        );
    }

    #[test]
    fn teclas_en_tarea_sin_tabs() {
        assert_eq!(task_detail_launch(0, Some("l"), Some("l")), Some(true));
        assert_eq!(task_detail_launch(0, Some("a"), Some("a")), Some(false));
        assert_eq!(
            task_detail_launch(keys::MOD_SHIFT, Some("l"), Some("L")),
            None
        );
        assert_eq!(
            task_detail_launch(keys::MOD_CMD, Some("l"), Some("l")),
            None
        );
        assert_eq!(
            task_detail_launch(keys::MOD_CTRL, Some("a"), Some("a")),
            None
        );
        assert_eq!(task_detail_launch(0, Some("x"), Some("x")), None);
        assert_eq!(task_detail_launch(0, Some("enter"), None), None);
    }

    #[test]
    fn tabla_de_teclas_incluye_pr_diff_y_abrir_pr() {
        assert!(TASK_LIST_KEYS.contains(&("r", "Crear el PR")));
        assert!(TASK_LIST_KEYS.contains(&("v", "Ver los cambios")));
        assert!(TASK_LIST_KEYS.contains(&("o", "Abrir el PR en GitHub")));
    }

    #[test]
    fn tabla_de_teclas_incluye_cerrar_y_descartar() {
        assert!(TASK_LIST_KEYS.contains(&("c", "Cerrar la tarea (quita el worktree)")));
        assert!(TASK_LIST_KEYS.contains(&("x", "Descartar la tarea y sus cambios")));
        assert_eq!(TASK_LIST_KEYS.len(), 11);
    }

    #[test]
    fn tecla_c_cierra_y_x_descarta() {
        assert_eq!(close_kind_for(Some("c")), Some(CloseKind::Close));
        assert_eq!(close_kind_for(Some("x")), Some(CloseKind::Discard));
        assert_eq!(close_kind_for(Some("C")), None);
        assert_eq!(close_kind_for(Some("d")), None);
        assert_eq!(close_kind_for(None), None);
    }

    fn launched(id: u64, title: &str, status: TaskStatus) -> Task {
        let mut task = Task::new(TaskId(id), title.into(), String::new(), 10);
        task.status = status;
        task.worktree = Some(PathBuf::from("/tmp/wt"));
        task.branch = Some("hw/tarea".into());
        task
    }

    #[test]
    fn cierre_en_dos_pasos_y_cancelacion() {
        let active = launched(1, "Arreglar login", TaskStatus::Active);
        let mut st = TaskListState::default();

        assert_eq!(
            st.request_close(&active, CloseKind::Close, false, None),
            CloseStep::Arm("c otra vez para cerrar «Arreglar login» (quita el worktree)".into())
        );
        assert_eq!(st.pending_close, Some((TaskId(1), CloseKind::Close)));

        assert!(st.cancel_close());
        assert_eq!(st.pending_close, None);
        assert!(!st.cancel_close());

        assert!(matches!(
            st.request_close(&active, CloseKind::Close, false, None),
            CloseStep::Arm(_)
        ));
        assert_eq!(
            st.request_close(&active, CloseKind::Close, false, None),
            CloseStep::Confirm(TaskId(1), CloseKind::Close)
        );
        assert_eq!(st.pending_close, None);
    }

    #[test]
    fn descarte_en_dos_pasos_y_cambio_de_tipo_rearma() {
        let with_pr = launched(2, "Con PR", TaskStatus::WithPr);
        let other = launched(3, "Otra", TaskStatus::Active);
        let mut st = TaskListState::default();

        assert!(matches!(
            st.request_close(&with_pr, CloseKind::Close, false, None),
            CloseStep::Arm(_)
        ));
        assert_eq!(
            st.request_close(&with_pr, CloseKind::Discard, false, None),
            CloseStep::Arm(
                "x otra vez para descartar «Con PR» (quita el worktree y sus cambios)".into()
            )
        );
        assert_eq!(st.pending_close, Some((TaskId(2), CloseKind::Discard)));

        assert!(matches!(
            st.request_close(&other, CloseKind::Discard, false, None),
            CloseStep::Arm(_)
        ));
        assert_eq!(st.pending_close, Some((TaskId(3), CloseKind::Discard)));

        assert_eq!(
            st.request_close(&other, CloseKind::Discard, false, None),
            CloseStep::Confirm(TaskId(3), CloseKind::Discard)
        );
    }

    #[test]
    fn cierre_no_permitido_desarma_la_confirmacion() {
        let active = launched(1, "Activa", TaskStatus::Active);
        let pending = Task::new(TaskId(2), "Pendiente".into(), String::new(), 10);
        let mut st = TaskListState::default();

        assert!(matches!(
            st.request_close(&active, CloseKind::Close, false, None),
            CloseStep::Arm(_)
        ));
        assert_eq!(
            st.request_close(&pending, CloseKind::Close, false, None),
            CloseStep::NotAllowed("Solo se pueden cerrar tareas lanzadas")
        );
        assert_eq!(st.pending_close, None);

        assert_eq!(
            st.request_close(&pending, CloseKind::Discard, false, None),
            CloseStep::NotAllowed("Usa ⌫ para borrar una tarea pendiente")
        );

        assert!(matches!(
            st.request_close(&active, CloseKind::Discard, false, None),
            CloseStep::Arm(_)
        ));
        assert_eq!(
            st.request_close(&active, CloseKind::Discard, true, None),
            CloseStep::NotAllowed("La tarea tiene una operación en curso")
        );
        assert_eq!(st.pending_close, None);
    }

    #[test]
    fn cierre_avisa_si_agente_principal_trabaja_o_espera_input() {
        let active = launched(1, "Arreglar login", TaskStatus::Active);
        let mut st = TaskListState::default();

        assert_eq!(
            st.request_close(
                &active,
                CloseKind::Close,
                false,
                Some(AgentStatus::Working)
            ),
            CloseStep::Arm(
                "El agente está trabajando: c otra vez para cerrar «Arreglar login» (quita el worktree)"
                    .into()
            )
        );
        assert_eq!(
            st.request_close(&active, CloseKind::Close, false, Some(AgentStatus::Working)),
            CloseStep::Confirm(TaskId(1), CloseKind::Close)
        );

        assert_eq!(
            st.request_close(
                &active,
                CloseKind::Discard,
                false,
                Some(AgentStatus::Working)
            ),
            CloseStep::Arm(
                "El agente está trabajando: x otra vez para descartar «Arreglar login» (quita el worktree y sus cambios)"
                    .into()
            )
        );
        st.cancel_close();

        assert_eq!(
            st.request_close(
                &active,
                CloseKind::Close,
                false,
                Some(AgentStatus::Blocked)
            ),
            CloseStep::Arm(
                "El agente necesita input: c otra vez para cerrar «Arreglar login» (quita el worktree)"
                    .into()
            )
        );
        assert_eq!(
            st.request_close(&active, CloseKind::Close, false, Some(AgentStatus::Blocked)),
            CloseStep::Confirm(TaskId(1), CloseKind::Close)
        );

        assert_eq!(
            st.request_close(
                &active,
                CloseKind::Discard,
                false,
                Some(AgentStatus::Blocked)
            ),
            CloseStep::Arm(
                "El agente necesita input: x otra vez para descartar «Arreglar login» (quita el worktree y sus cambios)"
                    .into()
            )
        );
        st.cancel_close();

        assert_eq!(
            st.request_close(&active, CloseKind::Close, false, Some(AgentStatus::Idle)),
            CloseStep::Arm("c otra vez para cerrar «Arreglar login» (quita el worktree)".into())
        );
        st.cancel_close();

        assert_eq!(
            st.request_close(
                &active,
                CloseKind::Discard,
                false,
                Some(AgentStatus::DoneUnseen)
            ),
            CloseStep::Arm(
                "x otra vez para descartar «Arreglar login» (quita el worktree y sus cambios)"
                    .into()
            )
        );
    }

    #[test]
    fn estado_de_agente_de_tab_principal_ignora_otras_tabs_y_maneja_sin_tab_principal() {
        use std::collections::{BTreeMap, HashMap};

        use hw_core::{PaneTree, SplitDir, Tab, TabId};

        let main_tab = Tab {
            id: TabId(10),
            name: None,
            tree: PaneTree::Split {
                dir: SplitDir::Horizontal,
                ratio: 0.5,
                a: Box::new(PaneTree::Leaf(PaneId(1))),
                b: Box::new(PaneTree::Leaf(PaneId(2))),
            },
            focused: PaneId(1),
            zoomed: false,
            panes: BTreeMap::new(),
        };
        let extra_tab = Tab {
            id: TabId(20),
            name: None,
            tree: PaneTree::Leaf(PaneId(3)),
            focused: PaneId(3),
            zoomed: false,
            panes: BTreeMap::new(),
        };

        let mut task = launched(1, "Tarea", TaskStatus::Active);
        task.tabs = vec![main_tab, extra_tab];

        let mut statuses = HashMap::from([(PaneId(3), AgentStatus::Working)]);
        assert_eq!(
            main_tab_agent_status(&task, |p| statuses.get(&p).copied()),
            None
        );

        task.main_tab = Some(TabId(99));
        assert_eq!(
            main_tab_agent_status(&task, |p| statuses.get(&p).copied()),
            None
        );

        task.main_tab = Some(TabId(10));
        assert_eq!(
            main_tab_agent_status(&task, |p| statuses.get(&p).copied()),
            None
        );

        statuses.insert(PaneId(1), AgentStatus::Idle);
        assert_eq!(
            main_tab_agent_status(&task, |p| statuses.get(&p).copied()),
            Some(AgentStatus::Idle)
        );

        statuses.insert(PaneId(2), AgentStatus::Working);
        assert_eq!(
            main_tab_agent_status(&task, |p| statuses.get(&p).copied()),
            Some(AgentStatus::Working)
        );

        statuses.insert(PaneId(1), AgentStatus::Blocked);
        assert_eq!(
            main_tab_agent_status(&task, |p| statuses.get(&p).copied()),
            Some(AgentStatus::Blocked)
        );
    }

    #[test]
    fn sync_context_descarta_cierre_pendiente() {
        let mut st = TaskListState::new(Some(WorkspaceId(1)));
        st.pending_close = Some((TaskId(4), CloseKind::Close));
        st.sync_context(Some(WorkspaceId(1)), Some(WorkspaceView::List));
        assert_eq!(st.pending_close, Some((TaskId(4), CloseKind::Close)));
        st.sync_context(Some(WorkspaceId(1)), Some(WorkspaceView::Principal));
        assert_eq!(st.pending_close, None);
    }

    #[test]
    fn vecino_tras_quitar_prefiere_siguiente_y_luego_anterior() {
        let ids = [TaskId(1), TaskId(2), TaskId(3)];
        assert_eq!(neighbor_after_removal(&ids, TaskId(1)), Some(TaskId(2)));
        assert_eq!(neighbor_after_removal(&ids, TaskId(2)), Some(TaskId(3)));
        assert_eq!(neighbor_after_removal(&ids, TaskId(3)), Some(TaskId(2)));
        assert_eq!(neighbor_after_removal(&[TaskId(1)], TaskId(1)), None);
        assert_eq!(neighbor_after_removal(&ids, TaskId(9)), None);
    }

    #[test]
    fn tarea_sin_worktree_lanzada_nunca_se_marca_ni_se_relanza() {
        let mut task = Task::new(TaskId(1), "En el proyecto".into(), String::new(), 10);
        task.use_worktree = false;
        assert_eq!(decide_launch(&task, false, false), LaunchAction::Launch);
        assert_eq!(
            decide_task_detail_action(&task, false, false, false),
            TaskDetailAction::Launch { with_prompt: false }
        );

        for status in [TaskStatus::Active, TaskStatus::WithPr] {
            task.status = status;
            assert_eq!(worktree_to_check(&task, false), None);
            assert!(!can_relaunch(&task, true));
            assert_eq!(
                decide_launch(&task, false, true),
                LaunchAction::AlreadyLaunched
            );
            assert_eq!(
                decide_task_detail_action(&task, false, false, false),
                TaskDetailAction::OpenAgent
            );
            assert_eq!(
                decide_task_detail_action(&task, false, false, true),
                TaskDetailAction::Ignore
            );
        }
    }

    #[test]
    fn accion_en_detalle_sin_tabs_segun_estado_y_tecla() {
        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        let active_with_wt = launched(2, "Activa", TaskStatus::Active);
        let with_pr = launched(3, "Con PR", TaskStatus::WithPr);
        let closed_with_wt = launched(4, "Cerrada", TaskStatus::Closed);
        let mut closed_without_wt =
            Task::new(TaskId(5), "Cerrada sin wt".into(), String::new(), 10);
        closed_without_wt.status = TaskStatus::Closed;
        let mut active_without_wt = Task::new(TaskId(6), "Sin wt".into(), String::new(), 10);
        active_without_wt.status = TaskStatus::Active;
        let mut active_without_branch = launched(7, "Sin rama", TaskStatus::Active);
        active_without_branch.branch = None;

        assert_eq!(
            decide_task_detail_action(&pending, false, false, true),
            TaskDetailAction::Launch { with_prompt: true }
        );
        assert_eq!(
            decide_task_detail_action(&pending, false, false, false),
            TaskDetailAction::Launch { with_prompt: false }
        );
        assert_eq!(
            decide_task_detail_action(&pending, true, false, true),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&pending, true, false, false),
            TaskDetailAction::Ignore
        );

        assert_eq!(
            decide_task_detail_action(&active_with_wt, false, false, true),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&active_with_wt, false, false, false),
            TaskDetailAction::OpenAgent
        );
        assert_eq!(
            decide_task_detail_action(&active_with_wt, true, false, false),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&active_with_wt, false, true, true),
            TaskDetailAction::Relaunch
        );
        assert_eq!(
            decide_task_detail_action(&active_with_wt, false, true, false),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&active_with_wt, true, true, true),
            TaskDetailAction::Ignore
        );

        assert_eq!(
            decide_task_detail_action(&with_pr, false, false, true),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&with_pr, false, false, false),
            TaskDetailAction::OpenAgent
        );
        assert_eq!(
            decide_task_detail_action(&with_pr, false, true, true),
            TaskDetailAction::Relaunch
        );
        assert_eq!(
            decide_task_detail_action(&with_pr, false, true, false),
            TaskDetailAction::Ignore
        );

        assert_eq!(
            decide_task_detail_action(&closed_with_wt, false, false, true),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&closed_with_wt, false, true, true),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&closed_with_wt, false, false, false),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&closed_without_wt, false, false, false),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&active_without_wt, false, false, true),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&active_without_wt, false, true, true),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&active_without_wt, false, false, false),
            TaskDetailAction::Ignore
        );
        assert_eq!(
            decide_task_detail_action(&active_without_branch, false, true, true),
            TaskDetailAction::Ignore
        );
    }
}
