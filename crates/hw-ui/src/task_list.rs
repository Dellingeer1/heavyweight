use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use hw_core::{
    AgentStatus, PaneId, PrNeed, PrPhase, Session, Task, TaskId, TaskKind, TaskStatus, Workspace,
    WorkspaceId, WorkspaceView,
};

use crate::ci_view::{CiInput, can_send_ci};
use crate::reviewer_view::{ReviewerActions, ReviewerInput, reviewer_actions};
use crate::task_close::{ALREADY_FINISHED, CloseKind, close_block_reason, confirm_message};
use crate::verify_view::{VerifyActions, VerifyInput, verify_actions};
use crate::{App, keys, view};

pub(crate) const TASK_LIST_KEYS: &[(&str, &str)] = &[
    ("↑↓  jk", "Mover selección"),
    ("⌥↑  ⌥↓", "Mover una tarea pendiente"),
    ("↩", "Entrar a la tarea"),
    ("l", "Lanzar la tarea con su descripción como prompt"),
    ("r", "Refinar una pendiente o crear el PR"),
    ("v", "Ver los cambios"),
    ("o", "Abrir el PR en GitHub"),
    ("M", "Aprobar y mergear el PR"),
    ("n", "Nueva tarea"),
    ("e", "Editar una tarea pendiente"),
    ("p", "Ir a las terminales del proyecto"),
    ("h", "Ver las terminadas o las abiertas"),
    ("t", "Filtrar las pendientes por tipo"),
    ("⌫  d", "Borrar una tarea pendiente o terminada"),
    ("c", "Terminar la tarea"),
    ("x", "Descartar la tarea y sus cambios"),
];

pub(crate) const TASK_DETAIL_KEYS: &[(&str, &str)] = &[
    (
        "l",
        "Lanzar la tarea pendiente con su descripción como prompt",
    ),
    ("e", "Editar la tarea pendiente"),
    (
        "r",
        "Refinar la pendiente o pedir la revisión de otro agente",
    ),
    ("↩", "Aceptar la propuesta del refinador"),
    ("⌫  d", "Descartar la propuesta"),
    ("a", "Iniciar el agente sin prompt"),
    ("v", "Ver los cambios"),
    ("t", "Verificar la tarea"),
    ("s", "Omitir la verificación"),
    ("g", "Ver el registro de la verificación"),
    ("u", "Cancelar la revisión, u omitir o usar el revisor"),
    ("i", "Enviar al agente el fallo del CI"),
    ("c", "Terminar la tarea"),
    ("o", "Abrir el PR"),
    ("↑  ↓", "Desplazar el texto de la ficha"),
    ("Esc", "Volver a la terminal desde la ficha"),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DetailKey {
    Launch { with_prompt: bool },
    Edit,
    Refine,
    AcceptProposal,
    DiscardProposal,
    ScrollLines(isize),
    ScrollPages(isize),
    Review,
    Verify,
    VerifySkip,
    VerifyLog,
    Reviewer,
    CiSend,
    Finish,
    OpenPr,
    Close,
}

fn is_pending(task: &Task) -> bool {
    task.status == TaskStatus::Pending
}

pub(crate) fn can_review_in_detail(task: &Task) -> bool {
    task.is_launched()
}

pub(crate) fn detail_verify_actions(
    task: &Task,
    missing_worktree: bool,
    busy: bool,
    input: &VerifyInput<'_>,
) -> VerifyActions {
    if busy || task.is_closed() || missing_worktree || !task.has_workdir() {
        return VerifyActions {
            run: false,
            skip: false,
            log: false,
            configure: false,
        };
    }
    verify_actions(input)
}

pub(crate) fn detail_reviewer_actions(
    task: &Task,
    missing_worktree: bool,
    busy: bool,
    input: &ReviewerInput<'_>,
) -> ReviewerActions {
    if busy || task.is_closed() || missing_worktree || !task.has_workdir() {
        return ReviewerActions {
            run: false,
            stop: false,
            skip: None,
        };
    }
    reviewer_actions(input)
}

pub(crate) fn detail_ci_send(
    task: &Task,
    missing_worktree: bool,
    busy: bool,
    input: &CiInput<'_>,
) -> bool {
    if busy || task.is_closed() || missing_worktree || !task.has_workdir() {
        return false;
    }
    can_send_ci(input)
}

pub(crate) fn task_detail_key(
    mods: u8,
    key: Option<&str>,
    text: Option<&str>,
) -> Option<DetailKey> {
    if mods == 0 && key == Some("escape") {
        return Some(DetailKey::Close);
    }
    if mods == 0
        && let Some(k @ ("pageup" | "pagedown")) = key
    {
        return Some(DetailKey::ScrollPages(if k == "pageup" { -1 } else { 1 }));
    }
    match task_list_token(mods, key, text).as_deref() {
        Some("l") => Some(DetailKey::Launch { with_prompt: true }),
        Some("e") => Some(DetailKey::Edit),
        Some("r") => Some(DetailKey::Refine),
        Some("enter") => Some(DetailKey::AcceptProposal),
        Some("backspace" | "d") => Some(DetailKey::DiscardProposal),
        Some("a") => Some(DetailKey::Launch { with_prompt: false }),
        Some("up" | "k") => Some(DetailKey::ScrollLines(-1)),
        Some("down" | "j") => Some(DetailKey::ScrollLines(1)),
        Some("v") => Some(DetailKey::Review),
        Some("t") => Some(DetailKey::Verify),
        Some("s") => Some(DetailKey::VerifySkip),
        Some("g") => Some(DetailKey::VerifyLog),
        Some("u") => Some(DetailKey::Reviewer),
        Some("i") => Some(DetailKey::CiSend),
        Some("c") => Some(DetailKey::Finish),
        Some("o") => Some(DetailKey::OpenPr),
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

pub(crate) fn valid_selection(selected: Option<TaskId>, visible: &[TaskId]) -> Option<TaskId> {
    selected
        .filter(|id| visible.contains(id))
        .or_else(|| visible.first().copied())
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListScope {
    Project(WorkspaceId),
    Dashboard,
}

pub(crate) type ShownText = (TaskId, Option<u64>);

#[derive(Debug, Default, Clone)]
struct DetailScroll {
    shown: Option<ShownText>,
    first: usize,
    max: usize,
    page: usize,
    row_h: f32,
    wheel_rows: f32,
}

#[derive(Debug, Default, Clone)]
pub struct TaskListState {
    pub selected: Option<TaskId>,
    pub pending_delete: Option<TaskId>,
    pub(crate) pending_close: Option<(TaskId, CloseKind)>,
    scope: Option<ListScope>,
    in_list: bool,
    shown_card: Option<TaskId>,
    missing_worktrees: HashSet<TaskId>,
    show_finished: bool,
    kind_filter: Option<TaskKind>,
    next_finished: Option<bool>,
    viewing_finished: bool,
    scroll: usize,
    max_scroll: usize,
    wheel_rows: f32,
    reveal: bool,
    detail_scroll: DetailScroll,
}

fn scrolled(wheel_rows: &mut f32, rows: f32, first: usize, max: usize) -> usize {
    *wheel_rows += rows;
    let whole = wheel_rows.trunc();
    *wheel_rows -= whole;
    (first as f32 + whole).clamp(0.0, max as f32) as usize
}

pub(crate) fn first_visible_row(
    capacity: usize,
    scroll: usize,
    reveal: Option<(usize, usize)>,
) -> usize {
    let Some((first, last)) = reveal.filter(|_| capacity > 0) else {
        return scroll;
    };
    scroll.max((last + 1).saturating_sub(capacity)).min(first)
}

impl TaskListState {
    pub(crate) fn new(workspace: Option<WorkspaceId>) -> Self {
        Self {
            scope: workspace.map(ListScope::Project),
            ..Self::default()
        }
    }

    pub(crate) fn show_finished(&self) -> bool {
        self.show_finished
    }

    pub(crate) fn open_next_in(&mut self, finished: bool) {
        self.next_finished = Some(finished);
    }

    pub(crate) fn set_show_finished(&mut self, show: bool) {
        self.show_finished = show;
        self.restart_list();
    }

    pub(crate) fn kind_filter(&self) -> Option<TaskKind> {
        self.kind_filter
    }

    pub(crate) fn cycle_kind_filter(&mut self) {
        self.kind_filter = match self.kind_filter {
            None => Some(TaskKind::Idea),
            Some(TaskKind::Idea) => Some(TaskKind::Feature),
            Some(TaskKind::Feature) => Some(TaskKind::Fix),
            Some(TaskKind::Fix) => None,
        };
        self.restart_list();
    }

    pub(crate) fn clear_kind_filter(&mut self) {
        if self.kind_filter.take().is_some() {
            self.restart_list();
        }
    }

    fn restart_list(&mut self) {
        self.pending_delete = None;
        self.pending_close = None;
        self.scroll_to_top();
    }

    pub(crate) fn select(&mut self, id: Option<TaskId>) {
        self.selected = id;
        self.reveal = true;
    }

    fn scroll_to_top(&mut self) {
        self.scroll = 0;
        self.wheel_rows = 0.0;
        self.reveal = true;
    }

    pub(crate) fn scroll_by(&mut self, rows: f32) -> bool {
        let next = scrolled(&mut self.wheel_rows, rows, self.scroll, self.max_scroll);
        std::mem::replace(&mut self.scroll, next) != next
    }

    pub(crate) fn scroll_detail(&mut self, id: TaskId, rows: f32) -> bool {
        let detail = &mut self.detail_scroll;
        if detail.shown.is_none_or(|(shown, _)| shown != id) {
            return false;
        }
        let next = scrolled(&mut detail.wheel_rows, rows, detail.first, detail.max);
        std::mem::replace(&mut detail.first, next) != next
    }

    pub(crate) fn detail_page(&self) -> usize {
        self.detail_scroll.page.max(1)
    }

    pub(crate) fn detail_row_h(&self) -> f32 {
        self.detail_scroll.row_h.max(1.0)
    }

    pub(crate) fn detail_rows(
        &mut self,
        shown: ShownText,
        total: usize,
        capacity: usize,
        row_h: f32,
    ) -> Range<usize> {
        if self.detail_scroll.shown != Some(shown) {
            self.detail_scroll = DetailScroll {
                shown: Some(shown),
                ..DetailScroll::default()
            };
        }
        let detail = &mut self.detail_scroll;
        detail.max = total.saturating_sub(capacity);
        detail.page = capacity;
        detail.row_h = row_h;
        detail.first = detail.first.min(detail.max);
        detail.first..(detail.first + capacity).min(total)
    }

    pub(crate) fn visible_rows(
        &mut self,
        total: usize,
        capacity: usize,
        selected: Option<(usize, usize)>,
    ) -> Range<usize> {
        self.max_scroll = total.saturating_sub(capacity);
        let reveal = selected.filter(|_| std::mem::take(&mut self.reveal));
        self.scroll = first_visible_row(capacity, self.scroll.min(self.max_scroll), reveal);
        self.scroll..(self.scroll + capacity).min(total)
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
        self.select(Some(next));
        changed
    }

    pub(crate) fn cancel_delete(&mut self) -> bool {
        self.pending_delete.take().is_some()
    }

    pub(crate) fn request_delete(&mut self, task: &Task) -> DeleteStep {
        let unlaunched = task.status == TaskStatus::Pending && task.worktree.is_none();
        if !unlaunched && !task.is_closed() {
            self.pending_delete = None;
            return DeleteStep::NotDeletable;
        }
        if self.pending_delete == Some(task.id) {
            self.pending_delete = None;
            return DeleteStep::Confirm(task.id);
        }
        self.pending_delete = Some(task.id);
        let place = if task.is_closed() {
            " del historial"
        } else {
            ""
        };
        DeleteStep::Arm(format!("⌫ otra vez para borrar «{}»{place}", task.title))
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
        merged: bool,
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
        CloseStep::Arm(confirm_message(
            kind,
            task,
            main_agent,
            merged,
            kind.repeat_key(),
        ))
    }

    pub(crate) fn sync_context(
        &mut self,
        scope: Option<ListScope>,
        view: Option<WorkspaceView>,
        viewing_finished: bool,
    ) -> bool {
        let in_list = view == Some(WorkspaceView::List);
        let scope_changed = self.scope != scope;
        let opened = in_list && scope.is_some() && (!self.in_list || scope_changed);
        if !in_list || scope_changed {
            self.pending_delete = None;
            self.pending_close = None;
        }
        if let Some(WorkspaceView::Task(id)) = view {
            self.selected = Some(id);
        } else if scope_changed && scope != Some(ListScope::Dashboard) {
            self.selected = None;
        }
        let next_finished = self.next_finished.take();
        if opened {
            self.show_finished = next_finished.unwrap_or(self.viewing_finished && !scope_changed);
            self.scroll_to_top();
        } else if in_list
            && let Some(finished) = next_finished
            && self.show_finished != finished
        {
            self.set_show_finished(finished);
        }
        self.viewing_finished = viewing_finished;
        self.scope = scope;
        self.in_list = in_list;
        opened
    }

    pub(crate) fn sync_card(&mut self, card: Option<TaskId>) -> Option<TaskId> {
        if self.shown_card == card {
            return None;
        }
        self.shown_card = card;
        card
    }
}

pub(crate) type VisibleTask<'a> = (&'a Task, Option<AgentStatus>);
pub(crate) type TaskGroup<'a> = (usize, Vec<VisibleTask<'a>>);

pub(crate) fn hidden_by_kind(task: &Task, kind_filter: Option<TaskKind>) -> bool {
    task.status == TaskStatus::Pending && kind_filter.is_some() && task.kind != kind_filter
}

fn sorted_workspace_tasks<'a>(
    ws: &'a Workspace,
    show_finished: bool,
    kind_filter: Option<TaskKind>,
    status: &impl Fn(&Task) -> Option<AgentStatus>,
    need: &impl Fn(TaskId) -> Option<PrNeed>,
) -> Vec<VisibleTask<'a>> {
    if show_finished {
        hw_core::sort_finished(&ws.tasks)
            .into_iter()
            .map(|t| (t, None))
            .collect()
    } else {
        hw_core::sort_for_list(
            ws.tasks
                .iter()
                .filter(|t| !hidden_by_kind(t, kind_filter))
                .map(|t| (t, status(t), need(t.id))),
        )
    }
}

pub(crate) fn session_task_groups(
    session: &Session,
    show_finished: bool,
    kind_filter: Option<TaskKind>,
    status: impl Fn(&Task) -> Option<AgentStatus>,
    need: impl Fn(TaskId) -> Option<PrNeed>,
) -> Vec<TaskGroup<'_>> {
    if session.dashboard {
        session
            .workspaces
            .iter()
            .enumerate()
            .filter_map(|(i, ws)| {
                let tasks = sorted_workspace_tasks(ws, show_finished, kind_filter, &status, &need);
                (!tasks.is_empty()).then_some((i, tasks))
            })
            .collect()
    } else {
        let Some(ws) = session.workspaces.get(session.active) else {
            return Vec::new();
        };
        let tasks = sorted_workspace_tasks(ws, show_finished, kind_filter, &status, &need);
        if tasks.is_empty() {
            Vec::new()
        } else {
            vec![(session.active, tasks)]
        }
    }
}

pub(crate) fn open_principal_in_session(session: &mut Session, selected: Option<TaskId>) {
    if session.dashboard
        && let Some(id) = selected
        && let Some(wi) = session
            .workspaces
            .iter()
            .position(|w| w.tasks.iter().any(|t| t.id == id))
    {
        session.activate_workspace(wi);
    }
    session.set_view(WorkspaceView::Principal);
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

pub(crate) fn move_key(mods: u8, key: Option<&str>) -> Option<isize> {
    if mods != keys::MOD_ALT {
        return None;
    }
    match key {
        Some("up") => Some(-1),
        Some("down") => Some(1),
        _ => None,
    }
}

impl App {
    pub(crate) fn in_task_list(&self) -> bool {
        self.session.dashboard
            || self
                .session
                .active_workspace()
                .is_some_and(|w| w.view == WorkspaceView::List)
    }

    pub(crate) fn empty_task_view(&self) -> Option<TaskId> {
        if self.session.dashboard {
            return None;
        }
        let ws = self.session.active_workspace()?;
        match ws.view {
            WorkspaceView::Task(id)
                if ws.active_tab().is_none() || ws.showing_task_card() == Some(id) =>
            {
                Some(id)
            }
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
        let with_prompt = match task_detail_key(mods, key, text) {
            Some(DetailKey::Launch { with_prompt }) => with_prompt,
            Some(DetailKey::Edit) => {
                self.open_edit_modal(id);
                return;
            }
            Some(DetailKey::Refine) => {
                if self.session.task(id).is_some_and(is_pending) {
                    self.refine_task(id);
                } else if self.task_reviewer_actions(id).run {
                    self.request_review(id);
                }
                return;
            }
            Some(DetailKey::AcceptProposal) => {
                self.accept_proposal(id);
                return;
            }
            Some(DetailKey::DiscardProposal) => {
                self.request_discard_proposal(id, "⌫ otra vez");
                return;
            }
            Some(DetailKey::ScrollLines(lines)) => {
                self.scroll_task_detail(id, lines as f32);
                return;
            }
            Some(DetailKey::ScrollPages(pages)) => {
                let lines = pages as f32 * self.task_list.detail_page() as f32;
                self.scroll_task_detail(id, lines);
                return;
            }
            Some(DetailKey::Review) => {
                if self.session.task(id).is_some_and(can_review_in_detail) {
                    self.open_review(id);
                }
                return;
            }
            Some(DetailKey::Verify) => {
                if self.task_verify_actions(id).run {
                    self.rerun_verification(id);
                }
                return;
            }
            Some(DetailKey::VerifySkip) => {
                if self.task_verify_actions(id).skip {
                    self.skip_verification(id);
                }
                return;
            }
            Some(DetailKey::VerifyLog) => {
                if self.task_verify_actions(id).log {
                    self.open_verification_log(id, None);
                }
                return;
            }
            Some(DetailKey::Reviewer) => {
                let actions = self.task_reviewer_actions(id);
                if actions.stop {
                    self.stop_review(id);
                } else if actions.skip.is_some() {
                    self.toggle_skip_review(id);
                }
                return;
            }
            Some(DetailKey::CiSend) => {
                if self.task_can_send_ci(id) {
                    self.request_ci_send(id);
                }
                return;
            }
            Some(DetailKey::Finish) => {
                self.request_finish_task(id, CloseKind::Close.repeat_key());
                return;
            }
            Some(DetailKey::OpenPr) => {
                self.open_task_pr(id);
                return;
            }
            Some(DetailKey::Close) => {
                if self
                    .session
                    .active_workspace_mut()
                    .is_some_and(Workspace::close_task_card)
                {
                    self.after_layout_change();
                }
                return;
            }
            None => return,
        };
        if self
            .session
            .active_workspace()
            .and_then(Workspace::showing_task_card)
            == Some(id)
            && !self.session.task(id).is_some_and(is_pending)
        {
            return;
        }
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

    pub(crate) fn ci_input<'a>(&'a self, task: &'a Task) -> CiInput<'a> {
        let open = !task.is_closed();
        CiInput {
            status: self.pr_states.get(task.id),
            waiting: open && self.ci.is_waiting(task.id),
            holding: open && self.ci.holds_failure(task.id),
            sent: task.ci_sent.as_deref(),
            failures: task.ci_failures,
            attempts: self.config.tasks.verify_attempts as u32,
        }
    }

    pub(crate) fn reviewer_input<'a>(&'a self, task: &'a Task) -> ReviewerInput<'a> {
        let open = !task.is_closed();
        ReviewerInput {
            on: !self.config.roles.reviewer.trim().is_empty(),
            own_worktree: task.worktree.is_some(),
            running: open.then(|| self.reviewer.label(task.id)).flatten(),
            holding: open && self.verify_gate.holds_review(task.id),
            review: task.review.as_ref(),
            tree: open.then(|| self.tree_state(task.id)).flatten(),
            ready: task.ready.is_some(),
            skip: task.skip_review,
        }
    }

    fn task_reviewer_actions(&self, id: TaskId) -> ReviewerActions {
        let Some(task) = self.session.task(id) else {
            return ReviewerActions {
                run: false,
                stop: false,
                skip: None,
            };
        };
        let input = self.reviewer_input(task);
        detail_reviewer_actions(
            task,
            self.task_list.is_missing(id),
            self.task_busy(id),
            &input,
        )
    }

    fn task_can_send_ci(&self, id: TaskId) -> bool {
        let Some(task) = self.session.task(id) else {
            return false;
        };
        let input = self.ci_input(task);
        detail_ci_send(
            task,
            self.task_list.is_missing(id),
            self.task_busy(id),
            &input,
        )
    }

    fn task_verify_actions(&self, id: TaskId) -> VerifyActions {
        let Some(task) = self.session.task(id) else {
            return VerifyActions {
                run: false,
                skip: false,
                log: false,
                configure: false,
            };
        };
        let phase = self.verify.runs.phase(id);
        let commands = self
            .task_project_root(id)
            .and_then(|root| self.projects.commands(&root))
            .map(<[_]>::len);
        let input = VerifyInput {
            phase: phase.as_ref(),
            verification: task.verification.as_ref(),
            tree: self.tree_state(id),
            commands,
            projects_error: self.projects.error().is_some(),
            ready: task.ready.is_some(),
            failures: task.verify_failures,
            attempts: self.config.tasks.verify_attempts as u32,
        };
        detail_verify_actions(
            task,
            self.task_list.is_missing(id),
            self.task_busy(id),
            &input,
        )
    }

    pub(crate) fn scroll_task_detail(&mut self, id: TaskId, lines: f32) {
        if self.task_list.scroll_detail(id, lines) {
            self.needs_redraw = true;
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

    pub(crate) fn task_groups(&self) -> Vec<TaskGroup<'_>> {
        session_task_groups(
            &self.session,
            self.task_list.show_finished,
            self.task_list.kind_filter,
            |t| self.task_live_status(t),
            |id| self.pr_states.need(id),
        )
    }

    pub(crate) fn visible_tasks(&self) -> Vec<VisibleTask<'_>> {
        self.task_groups()
            .into_iter()
            .flat_map(|(_, tasks)| tasks)
            .collect()
    }

    pub(crate) fn toggle_finished_tasks(&mut self) {
        if !self.in_task_list() {
            return;
        }
        self.task_list
            .set_show_finished(!self.task_list.show_finished);
        self.reselect_visible_task();
        self.after_layout_change();
    }

    pub(crate) fn cycle_task_kind_filter(&mut self) {
        if !self.in_task_list() || self.task_list.show_finished {
            return;
        }
        self.task_list.cycle_kind_filter();
        self.reselect_visible_task();
        self.needs_redraw = true;
    }

    pub(crate) fn reselect_visible_task(&mut self) {
        let visible: Vec<TaskId> = self
            .visible_tasks()
            .into_iter()
            .map(|(t, _)| t.id)
            .collect();
        let next = valid_selection(self.task_list.selected, &visible);
        self.task_list.select(next);
    }

    pub(crate) fn prune_task_list(&mut self) {
        let (scope, view) = if self.session.dashboard {
            (Some(ListScope::Dashboard), Some(WorkspaceView::List))
        } else {
            match self.session.active_workspace() {
                Some(ws) => (Some(ListScope::Project(ws.id)), Some(ws.view)),
                None => (None, None),
            }
        };
        let viewing_finished = self
            .viewed_task()
            .and_then(|id| self.session.task(id))
            .is_some_and(Task::is_closed);
        if self.task_list.sync_context(scope, view, viewing_finished) {
            let launches = &self.launches;
            let close_ops = &self.close_ops;
            let skip = |id| launches.is_launching(id) || close_ops.is_closing(id);
            if self.session.dashboard {
                self.task_list.refresh_missing_worktrees(
                    self.session.workspaces.iter().flat_map(|w| &w.tasks),
                    skip,
                    Path::is_dir,
                );
            } else if let Some(ws) = self.session.active_workspace() {
                self.task_list
                    .refresh_missing_worktrees(&ws.tasks, skip, Path::is_dir);
            }
        }
        if self.in_task_list() {
            let visible: Vec<TaskId> = self
                .visible_tasks()
                .into_iter()
                .map(|(t, _)| t.id)
                .collect();
            let next = valid_selection(self.task_list.selected, &visible);
            if next != self.task_list.selected {
                self.task_list.select(next);
            }
        }
        if let Some(id) = self.task_list.sync_card(self.empty_task_view()) {
            self.refresh_task_tree(id);
        }
    }

    pub(crate) fn toggle_task_list(&mut self) {
        if self.session.toggle_task_list() {
            self.after_layout_change();
        }
    }

    pub(crate) fn open_dashboard(&mut self) {
        if !self.session.dashboard && self.session.toggle_dashboard() {
            self.after_layout_change();
        }
    }

    pub(crate) fn open_dashboard_project(&mut self, i: usize) {
        if i < self.session.workspaces.len() {
            self.session.activate_workspace(i);
            self.session.set_view(WorkspaceView::List);
            self.after_layout_change();
        }
    }

    pub(crate) fn open_task(&mut self, id: TaskId) {
        if self.session.open_task_view(id) {
            self.task_list.select(Some(id));
            self.after_layout_change();
        }
    }

    pub(crate) fn open_principal(&mut self) {
        let selected = self.selected_visible_task();
        open_principal_in_session(&mut self.session, selected);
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
        if let Some(delta) = move_key(mods, key) {
            self.move_selected_task(delta);
            return;
        }
        let Some(token) = token else {
            return;
        };
        if self.task_list.show_finished
            && matches!(token.as_str(), "l" | "e" | "r" | "v" | "c" | "x")
        {
            if self.selected_visible_task().is_some() {
                self.toast(ALREADY_FINISHED);
            }
            return;
        }
        match token.as_str() {
            "h" => self.toggle_finished_tasks(),
            "t" => self.cycle_task_kind_filter(),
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
                    && self.session.open_task_view(id)
                {
                    self.after_layout_change();
                }
            }
            "l" => self.launch_selected_task(),
            "r" => {
                if let Some(id) = self.selected_visible_task() {
                    if self.session.task(id).is_some_and(is_pending) {
                        self.refine_task(id);
                    } else {
                        self.create_pr(id);
                    }
                }
            }
            "v" => {
                if let Some(id) = self.selected_visible_task() {
                    self.open_review(id);
                }
            }
            "o" => {
                if let Some(id) = self.selected_visible_task() {
                    self.open_task_pr(id);
                }
            }
            "M" => {
                if let Some(id) = self.selected_visible_task() {
                    self.request_merge(id, "M otra vez");
                }
            }
            "n" => self.open_task_modal(),
            "e" => {
                if let Some(id) = self.selected_visible_task() {
                    self.open_edit_modal(id);
                }
            }
            "p" => self.open_principal(),
            "backspace" | "d" => self.delete_selected_task(),
            "c" | "x" => {
                if let Some(kind) = close_kind {
                    self.close_selected_task(kind);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn selected_visible_task(&self) -> Option<TaskId> {
        let id = self.task_list.selected?;
        self.visible_tasks()
            .iter()
            .any(|(t, _)| t.id == id)
            .then_some(id)
    }

    fn move_selected_task(&mut self, delta: isize) {
        let Some(id) = self.selected_visible_task() else {
            return;
        };
        if self.task_list.show_finished {
            self.toast(ALREADY_FINISHED);
            return;
        }
        if self
            .session
            .task(id)
            .is_some_and(|t| t.status != TaskStatus::Pending)
        {
            self.toast("Solo se ordenan las tareas pendientes");
            return;
        }
        let kind_filter = self.task_list.kind_filter;
        if self
            .session
            .move_pending_task(id, delta, |t| !hidden_by_kind(t, kind_filter))
        {
            self.task_list.select(Some(id));
            self.schedule_save();
            self.needs_redraw = true;
        }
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
        let merged = self
            .pr_states
            .get(id)
            .is_some_and(|s| s.phase == PrPhase::Merged);
        let step = {
            let Some(task) = self.session.task(id) else {
                self.task_list.cancel_close();
                return;
            };
            let main_agent = self.main_agent_status(task);
            self.task_list
                .request_close(task, kind, busy, main_agent, merged)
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
        if !ids.contains(&sel) {
            self.task_list.cancel_delete();
            return;
        }
        let step = {
            let Some(task) = self.session.task(sel) else {
                self.task_list.cancel_delete();
                return;
            };
            self.task_list.request_delete(task)
        };
        match step {
            DeleteStep::NotDeletable => {
                self.toast("Solo se pueden borrar tareas pendientes o terminadas");
            }
            DeleteStep::Arm(msg) => {
                self.toast(msg);
            }
            DeleteStep::Confirm(id) => {
                if self.kill_task_panes(id) {
                    self.update_badge();
                }
                if self.session.remove_task(id).is_some() {
                    self.task_list.clear_missing(id);
                    self.task_list.select(neighbor_after_removal(&ids, id));
                    self.toast = None;
                    self.places.forget_task(id);
                    self.forget_verification(id);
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
        st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::List),
            false,
        );
        assert_eq!(st.pending_delete, Some(TaskId(7)));

        st.sync_context(
            Some(ListScope::Project(ws2)),
            Some(WorkspaceView::List),
            false,
        );
        assert_eq!(st.pending_delete, None);

        st.pending_delete = Some(TaskId(8));
        st.sync_context(
            Some(ListScope::Project(ws2)),
            Some(WorkspaceView::Principal),
            false,
        );
        assert_eq!(st.pending_delete, None);
    }

    #[test]
    fn sync_context_detecta_apertura_y_cambio_de_proyecto() {
        let ws1 = WorkspaceId(1);
        let ws2 = WorkspaceId(2);
        let mut st = TaskListState::new(Some(ws1));

        assert!(st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::List),
            false
        ));
        assert!(!st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::List),
            false
        ));
        assert!(!st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::Principal),
            false
        ));
        assert!(!st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::Principal),
            false
        ));
        assert!(st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::List),
            false
        ));
        assert!(!st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::List),
            false
        ));

        assert!(st.sync_context(
            Some(ListScope::Project(ws2)),
            Some(WorkspaceView::List),
            false
        ));
        assert!(!st.sync_context(
            Some(ListScope::Project(ws2)),
            Some(WorkspaceView::List),
            false
        ));

        assert!(!st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::Principal),
            false
        ));
        assert!(st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::List),
            false
        ));

        assert!(!st.sync_context(None, None, false));
        assert!(!st.sync_context(None, Some(WorkspaceView::List), false));
    }

    #[test]
    fn las_terminadas_se_ven_al_volver_de_su_ficha_y_no_al_abrir_la_lista() {
        let ws1 = Some(ListScope::Project(WorkspaceId(1)));
        let ws2 = Some(ListScope::Project(WorkspaceId(2)));
        let list = Some(WorkspaceView::List);
        let task = Some(WorkspaceView::Task(TaskId(9)));
        let mut st = TaskListState::new(Some(WorkspaceId(1)));
        st.sync_context(ws1, list, false);
        assert!(!st.show_finished());

        st.set_show_finished(true);
        st.sync_context(ws1, list, false);
        assert!(st.show_finished());

        st.sync_context(ws1, task, true);
        assert!(st.sync_context(ws1, list, false));
        assert!(st.show_finished());
        assert_eq!(st.selected, Some(TaskId(9)));

        st.sync_context(ws1, Some(WorkspaceView::Principal), false);
        st.sync_context(ws1, list, false);
        assert!(!st.show_finished());

        st.set_show_finished(true);
        st.sync_context(ws2, list, false);
        assert!(!st.show_finished());

        st.sync_context(ws2, task, true);
        st.sync_context(ws1, list, false);
        assert!(!st.show_finished());
    }

    #[test]
    fn una_terminada_se_borra_del_historial_en_dos_pasos() {
        let closed = launched(7, "Hecha", TaskStatus::Closed);
        let mut st = TaskListState::default();
        assert_eq!(
            st.request_delete(&closed),
            DeleteStep::Arm("⌫ otra vez para borrar «Hecha» del historial".into())
        );
        assert_eq!(st.request_delete(&closed), DeleteStep::Confirm(TaskId(7)));
    }

    #[test]
    fn la_fila_visible_solo_se_mueve_lo_necesario() {
        assert_eq!(first_visible_row(4, 3, None), 3);
        assert_eq!(first_visible_row(4, 3, Some((5, 5))), 3);
        assert_eq!(first_visible_row(4, 3, Some((1, 1))), 1);
        assert_eq!(first_visible_row(4, 3, Some((7, 7))), 4);
        assert_eq!(first_visible_row(4, 6, Some((4, 5))), 4);
        assert_eq!(first_visible_row(1, 0, Some((4, 5))), 4);
        assert_eq!(first_visible_row(0, 2, Some((7, 7))), 2);
    }

    #[test]
    fn la_rueda_desplaza_y_la_seleccion_se_revela_una_vez() {
        let mut st = TaskListState::default();
        assert_eq!(st.visible_rows(10, 4, None), 0..4);
        assert!(!st.scroll_by(0.6));
        assert!(st.scroll_by(0.6));
        assert_eq!(st.visible_rows(10, 4, None), 1..5);
        assert!(st.scroll_by(50.0));
        assert_eq!(st.visible_rows(10, 4, None), 6..10);
        assert!(!st.scroll_by(3.0));

        let ids: Vec<TaskId> = (0..10).map(TaskId).collect();
        st.move_selection(&ids, 1);
        assert_eq!(st.visible_rows(10, 4, Some((0, 0))), 0..4);
        assert!(st.scroll_by(5.0));
        assert_eq!(st.visible_rows(10, 4, Some((0, 0))), 5..9);
        assert_eq!(st.visible_rows(2, 4, Some((0, 0))), 0..2);
        assert_eq!(st.visible_rows(5, 0, Some((2, 2))).len(), 0);

        st.visible_rows(10, 4, None);
        st.scroll_by(9.0);
        st.set_show_finished(true);
        assert_eq!(st.visible_rows(10, 4, None), 0..4);
    }

    #[test]
    fn el_texto_de_la_ficha_se_desplaza_dentro_de_sus_limites() {
        let a = TaskId(1);
        let mut list = TaskListState::default();
        assert!(!list.scroll_detail(a, 3.0));

        assert_eq!(list.detail_rows((a, None), 30, 10, 20.0), 0..10);
        assert_eq!((list.detail_page(), list.detail_row_h()), (10, 20.0));
        assert!(!list.scroll_detail(a, -1.0));
        assert!(list.scroll_detail(a, 1.0));
        assert!(!list.scroll_detail(a, 0.6));
        assert!(list.scroll_detail(a, 0.6));
        assert_eq!(list.detail_rows((a, None), 30, 10, 20.0), 2..12);
        assert!(list.scroll_detail(a, 100.0));
        assert!(!list.scroll_detail(a, 1.0));
        assert_eq!(list.detail_rows((a, None), 30, 10, 20.0), 20..30);

        assert_eq!(list.detail_rows((a, None), 30, 4, 20.0), 20..24);
        assert_eq!(list.detail_rows((a, None), 30, 25, 20.0), 5..30);
        assert_eq!(list.detail_rows((a, None), 30, 30, 20.0), 0..30);
        assert!(!list.scroll_detail(a, 1.0));
        assert_eq!(list.detail_rows((a, None), 0, 0, 20.0), 0..0);
        assert_eq!(list.detail_page(), 1);
    }

    #[test]
    fn la_ficha_vuelve_arriba_con_otra_tarea_o_si_cambia_la_propuesta() {
        let (a, b) = (TaskId(1), TaskId(2));
        let mut list = TaskListState::default();
        list.detail_rows((a, None), 30, 10, 20.0);
        for shown in [(a, Some(5)), (a, Some(6)), (a, None), (b, None), (a, None)] {
            assert!(!list.scroll_detail(TaskId(9), 3.0));
            let (current, _) = list.detail_scroll.shown.unwrap();
            assert!(list.scroll_detail(current, 3.0));
            assert_eq!(list.detail_rows(shown, 30, 10, 20.0), 0..10);
        }
    }

    #[test]
    fn sync_context_actualiza_seleccion_al_entrar_a_tarea_y_al_cambiar_proyecto() {
        let ws1 = WorkspaceId(1);
        let ws2 = WorkspaceId(2);
        let mut st = TaskListState::new(Some(ws1));
        st.selected = Some(TaskId(10));
        st.pending_delete = Some(TaskId(10));
        st.pending_close = Some((TaskId(10), CloseKind::Close));

        assert!(!st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::Task(TaskId(20))),
            false
        ));
        assert_eq!(st.selected, Some(TaskId(20)));
        assert_eq!(st.pending_delete, None);
        assert_eq!(st.pending_close, None);

        assert!(st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::List),
            false
        ));
        assert_eq!(st.selected, Some(TaskId(20)));

        assert!(!st.sync_context(
            Some(ListScope::Project(ws2)),
            Some(WorkspaceView::Task(TaskId(30))),
            false
        ));
        assert_eq!(st.selected, Some(TaskId(30)));

        assert!(st.sync_context(
            Some(ListScope::Project(ws2)),
            Some(WorkspaceView::List),
            false
        ));
        assert_eq!(st.selected, Some(TaskId(30)));

        assert!(!st.sync_context(
            Some(ListScope::Project(ws1)),
            Some(WorkspaceView::Principal),
            false
        ));
        assert_eq!(st.selected, None);
    }

    #[test]
    fn sync_context_entre_sin_lista_proyecto_y_vista_global() {
        let p1 = Some(ListScope::Project(WorkspaceId(1)));
        let p2 = Some(ListScope::Project(WorkspaceId(2)));
        let dash = Some(ListScope::Dashboard);
        let list = Some(WorkspaceView::List);
        let principal = Some(WorkspaceView::Principal);
        let mut st = TaskListState::new(Some(WorkspaceId(1)));

        assert!(st.sync_context(p1, list, false));
        st.selected = Some(TaskId(10));
        st.pending_delete = Some(TaskId(10));
        st.pending_close = Some((TaskId(10), CloseKind::Close));

        assert!(st.sync_context(dash, list, false));
        assert_eq!(st.selected, Some(TaskId(10)));
        assert_eq!(st.pending_delete, None);
        assert_eq!(st.pending_close, None);

        st.set_show_finished(true);
        st.pending_delete = Some(TaskId(10));
        assert!(!st.sync_context(dash, list, false));
        assert_eq!(st.selected, Some(TaskId(10)));
        assert_eq!(st.pending_delete, Some(TaskId(10)));
        assert!(st.show_finished());

        assert!(!st.sync_context(p2, Some(WorkspaceView::Task(TaskId(25))), false));
        assert_eq!(st.selected, Some(TaskId(25)));
        assert_eq!(st.pending_delete, None);

        assert!(st.sync_context(dash, list, false));
        assert_eq!(st.selected, Some(TaskId(25)));
        assert!(!st.show_finished());

        assert!(st.sync_context(p1, list, false));
        assert_eq!(st.selected, None);

        st.selected = Some(TaskId(11));
        assert!(!st.sync_context(p1, principal, false));
        assert!(st.sync_context(dash, list, false));
        assert_eq!(st.selected, Some(TaskId(11)));

        assert!(!st.sync_context(None, None, false));
        assert_eq!(st.selected, None);
        assert!(st.sync_context(dash, list, false));
    }

    #[test]
    fn grupos_de_tareas_por_proyecto_y_vista_global() {
        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/a"));
        session.add_workspace(PathBuf::from("/tmp/b"));
        session.add_workspace(PathBuf::from("/tmp/c"));

        let t_a = session
            .add_task_to(session.workspaces[0].id, "A".into(), String::new(), 10)
            .unwrap();
        let t_c_open = session
            .add_task_to(session.workspaces[2].id, "C1".into(), String::new(), 20)
            .unwrap();
        let t_c_closed = session
            .add_task_to(session.workspaces[2].id, "C2".into(), String::new(), 30)
            .unwrap();
        session.task_mut(t_c_closed).unwrap().status = TaskStatus::Closed;

        session.activate_workspace(0);
        let groups = session_task_groups(&session, false, None, |_| None, |_| None);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, 0);
        assert_eq!(
            groups[0].1.iter().map(|(t, _)| t.id).collect::<Vec<_>>(),
            vec![t_a]
        );

        session.activate_workspace(1);
        assert!(session_task_groups(&session, false, None, |_| None, |_| None).is_empty());

        assert!(session.toggle_dashboard());
        let groups = session_task_groups(&session, false, None, |_| None, |_| None);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, 0);
        assert_eq!(
            groups[0].1.iter().map(|(t, _)| t.id).collect::<Vec<_>>(),
            vec![t_a]
        );
        assert_eq!(groups[1].0, 2);
        assert_eq!(
            groups[1].1.iter().map(|(t, _)| t.id).collect::<Vec<_>>(),
            vec![t_c_open]
        );

        let finished = session_task_groups(&session, true, None, |_| None, |_| None);
        assert_eq!(finished.len(), 1);
        assert_eq!(finished[0].0, 2);
        assert_eq!(
            finished[0].1.iter().map(|(t, _)| t.id).collect::<Vec<_>>(),
            vec![t_c_closed]
        );
    }

    #[test]
    fn el_filtro_por_tipo_da_la_vuelta_y_reinicia_la_lista() {
        let mut st = TaskListState::new(Some(WorkspaceId(1)));
        assert_eq!(st.kind_filter(), None);
        for expected in [
            Some(TaskKind::Idea),
            Some(TaskKind::Feature),
            Some(TaskKind::Fix),
            None,
        ] {
            st.pending_delete = Some(TaskId(1));
            st.pending_close = Some((TaskId(1), CloseKind::Close));
            st.max_scroll = 10;
            st.scroll = 4;
            st.cycle_kind_filter();
            assert_eq!(st.kind_filter(), expected);
            assert_eq!(st.pending_delete, None);
            assert_eq!(st.pending_close, None);
            assert_eq!(st.scroll, 0);
        }

        st.scroll = 4;
        st.clear_kind_filter();
        assert_eq!(st.scroll, 4);
        st.cycle_kind_filter();
        st.scroll = 4;
        st.clear_kind_filter();
        assert_eq!((st.kind_filter(), st.scroll), (None, 0));
    }

    #[test]
    fn el_filtro_por_tipo_solo_oculta_pendientes_de_otro_tipo_o_sin_tipo() {
        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/a"));
        session.add_workspace(PathBuf::from("/tmp/b"));
        let ws_a = session.workspaces[0].id;
        let ws_b = session.workspaces[1].id;
        let mut add = |ws, created, status, kind| {
            let id = session
                .add_task_to(ws, format!("T{created}"), String::new(), created)
                .unwrap();
            let task = session.task_mut(id).unwrap();
            task.status = status;
            task.kind = kind;
            id
        };
        let pending_fix = add(ws_a, 10, TaskStatus::Pending, Some(TaskKind::Fix));
        let pending_idea = add(ws_a, 20, TaskStatus::Pending, Some(TaskKind::Idea));
        let pending_untyped = add(ws_a, 30, TaskStatus::Pending, None);
        let active_idea = add(ws_a, 40, TaskStatus::Active, Some(TaskKind::Idea));
        let closed_idea = add(ws_a, 50, TaskStatus::Closed, Some(TaskKind::Idea));
        let other_idea = add(ws_b, 60, TaskStatus::Pending, Some(TaskKind::Idea));

        let ids = |session: &Session, finished, filter| -> Vec<(usize, Vec<TaskId>)> {
            session_task_groups(session, finished, filter, |_| None, |_| None)
                .into_iter()
                .map(|(i, tasks)| (i, tasks.into_iter().map(|(t, _)| t.id).collect()))
                .collect()
        };
        let fix = Some(TaskKind::Fix);

        session.activate_workspace(0);
        assert_eq!(
            ids(&session, false, None),
            vec![(
                0,
                vec![active_idea, pending_fix, pending_idea, pending_untyped]
            )]
        );
        assert_eq!(
            ids(&session, false, fix),
            vec![(0, vec![active_idea, pending_fix])]
        );
        assert_eq!(ids(&session, true, fix), vec![(0, vec![closed_idea])]);
        session.activate_workspace(1);
        assert!(ids(&session, false, fix).is_empty());

        assert!(session.toggle_dashboard());
        assert_eq!(
            ids(&session, false, fix),
            vec![(0, vec![active_idea, pending_fix])]
        );
        assert_eq!(
            ids(&session, false, Some(TaskKind::Idea)),
            vec![(0, vec![active_idea, pending_idea]), (1, vec![other_idea])]
        );
        assert_eq!(ids(&session, true, fix), vec![(0, vec![closed_idea])]);
    }

    #[test]
    fn abrir_principal_en_vista_global_usa_proyecto_de_la_seleccion_o_activo() {
        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/a"));
        session.add_workspace(PathBuf::from("/tmp/b"));
        let t_b = session
            .add_task_to(session.workspaces[1].id, "B".into(), String::new(), 10)
            .unwrap();
        session.activate_workspace(0);
        session.set_view(WorkspaceView::List);
        assert!(session.toggle_dashboard());

        open_principal_in_session(&mut session, Some(t_b));
        assert!(!session.dashboard);
        assert_eq!(session.active, 1);
        assert_eq!(
            session.active_workspace().unwrap().view,
            WorkspaceView::Principal
        );

        session.activate_workspace(0);
        session.set_view(WorkspaceView::List);
        assert!(session.toggle_dashboard());
        open_principal_in_session(&mut session, None);
        assert!(!session.dashboard);
        assert_eq!(session.active, 0);
        assert_eq!(
            session.active_workspace().unwrap().view,
            WorkspaceView::Principal
        );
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
        let launch = |with_prompt| Some(DetailKey::Launch { with_prompt });
        assert_eq!(task_detail_key(0, Some("l"), Some("l")), launch(true));
        assert_eq!(
            task_detail_key(0, Some("e"), Some("e")),
            Some(DetailKey::Edit)
        );
        assert_eq!(
            task_detail_key(0, Some("r"), Some("r")),
            Some(DetailKey::Refine)
        );
        assert_eq!(
            task_detail_key(0, Some("enter"), Some("\r")),
            Some(DetailKey::AcceptProposal)
        );
        for (key, text) in [("backspace", None), ("d", Some("d"))] {
            assert_eq!(
                task_detail_key(0, Some(key), text),
                Some(DetailKey::DiscardProposal)
            );
        }
        assert_eq!(task_detail_key(0, Some("a"), Some("a")), launch(false));
        assert_eq!(
            task_detail_key(0, Some("v"), Some("v")),
            Some(DetailKey::Review)
        );
        assert_eq!(
            task_detail_key(0, Some("t"), Some("t")),
            Some(DetailKey::Verify)
        );
        assert_eq!(
            task_detail_key(0, Some("s"), Some("s")),
            Some(DetailKey::VerifySkip)
        );
        assert_eq!(
            task_detail_key(0, Some("g"), Some("g")),
            Some(DetailKey::VerifyLog)
        );
        assert_eq!(
            task_detail_key(0, Some("u"), Some("u")),
            Some(DetailKey::Reviewer)
        );
        assert_eq!(
            task_detail_key(0, Some("i"), Some("i")),
            Some(DetailKey::CiSend)
        );
        assert_eq!(
            task_detail_key(0, Some("c"), Some("c")),
            Some(DetailKey::Finish)
        );
        assert_eq!(
            task_detail_key(0, Some("o"), Some("o")),
            Some(DetailKey::OpenPr)
        );
        for (key, text, expected) in [
            ("up", None, DetailKey::ScrollLines(-1)),
            ("k", Some("k"), DetailKey::ScrollLines(-1)),
            ("down", None, DetailKey::ScrollLines(1)),
            ("j", Some("j"), DetailKey::ScrollLines(1)),
            ("pageup", None, DetailKey::ScrollPages(-1)),
            ("pagedown", None, DetailKey::ScrollPages(1)),
        ] {
            assert_eq!(task_detail_key(0, Some(key), text), Some(expected));
        }
        for (mods, key, text) in [
            (keys::MOD_SHIFT, "pageup", None),
            (keys::MOD_ALT, "up", None),
            (keys::MOD_CMD, "down", None),
            (keys::MOD_SHIFT, "l", Some("L")),
            (keys::MOD_SHIFT, "e", Some("E")),
            (keys::MOD_SHIFT, "r", Some("R")),
            (keys::MOD_CMD, "r", Some("r")),
            (keys::MOD_SHIFT, "v", Some("V")),
            (keys::MOD_SHIFT, "t", Some("T")),
            (keys::MOD_SHIFT, "s", Some("S")),
            (keys::MOD_SHIFT, "g", Some("G")),
            (keys::MOD_SHIFT, "u", Some("U")),
            (keys::MOD_SHIFT, "i", Some("I")),
            (keys::MOD_CMD, "t", Some("t")),
            (keys::MOD_CMD, "s", Some("s")),
            (keys::MOD_CMD, "g", Some("g")),
            (keys::MOD_CMD, "u", Some("u")),
            (keys::MOD_CMD, "i", Some("i")),
            (keys::MOD_CMD, "l", Some("l")),
            (keys::MOD_CMD, "e", Some("e")),
            (keys::MOD_CMD, "v", Some("v")),
            (keys::MOD_CTRL, "a", Some("a")),
            (0, "x", Some("x")),
            (keys::MOD_SHIFT, "enter", None),
            (keys::MOD_CMD, "enter", None),
            (keys::MOD_ALT, "backspace", None),
            (keys::MOD_SHIFT, "d", Some("D")),
        ] {
            assert_eq!(task_detail_key(mods, Some(key), text), None);
        }
        assert!(TASK_DETAIL_KEYS.contains(&("e", "Editar la tarea pendiente")));
        assert!(TASK_DETAIL_KEYS.contains(&("v", "Ver los cambios")));
        assert!(TASK_DETAIL_KEYS.contains(&("t", "Verificar la tarea")));
        assert!(TASK_DETAIL_KEYS.contains(&("s", "Omitir la verificación")));
        assert!(TASK_DETAIL_KEYS.contains(&("g", "Ver el registro de la verificación")));
        assert!(
            TASK_DETAIL_KEYS.contains(&("u", "Cancelar la revisión, u omitir o usar el revisor"))
        );
        assert!(TASK_DETAIL_KEYS.contains(&("Esc", "Volver a la terminal desde la ficha")));
        assert!(TASK_DETAIL_KEYS.contains(&(
            "r",
            "Refinar la pendiente o pedir la revisión de otro agente"
        )));
        let verify_log = TASK_DETAIL_KEYS
            .iter()
            .position(|(k, _)| *k == "g")
            .unwrap();
        assert_eq!(
            TASK_DETAIL_KEYS[verify_log + 1],
            ("u", "Cancelar la revisión, u omitir o usar el revisor")
        );
        assert_eq!(
            TASK_DETAIL_KEYS[verify_log + 2],
            ("i", "Enviar al agente el fallo del CI")
        );
        let refine = TASK_DETAIL_KEYS
            .iter()
            .position(|(k, _)| *k == "r")
            .unwrap();
        assert_eq!(
            TASK_DETAIL_KEYS[refine + 1..refine + 3],
            [
                ("↩", "Aceptar la propuesta del refinador"),
                ("⌫  d", "Descartar la propuesta"),
            ]
        );
        assert_eq!(
            TASK_DETAIL_KEYS[TASK_DETAIL_KEYS.len() - 2],
            ("↑  ↓", "Desplazar el texto de la ficha")
        );
        assert_eq!(TASK_DETAIL_KEYS.len(), 16);
    }

    #[test]
    fn teclas_del_revisor_solo_actuan_cuando_su_accion_esta_disponible() {
        let base = ReviewerInput {
            on: true,
            own_worktree: true,
            running: None,
            holding: false,
            review: None,
            tree: None,
            ready: false,
            skip: false,
        };
        let none = ReviewerActions {
            run: false,
            stop: false,
            skip: None,
        };

        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        let active = launched(2, "Activa", TaskStatus::Active);
        let with_pr = launched(3, "Con PR", TaskStatus::WithPr);
        let closed = launched(4, "Cerrada", TaskStatus::Closed);

        assert_eq!(detail_reviewer_actions(&pending, false, false, &base), none);
        assert_eq!(detail_reviewer_actions(&closed, false, false, &base), none);
        assert_eq!(detail_reviewer_actions(&active, true, false, &base), none);
        assert_eq!(detail_reviewer_actions(&active, false, true, &base), none);

        let can_run_and_skip = ReviewerActions {
            run: true,
            stop: false,
            skip: Some(true),
        };
        assert_eq!(
            detail_reviewer_actions(&active, false, false, &base),
            can_run_and_skip
        );
        assert_eq!(
            detail_reviewer_actions(&with_pr, false, false, &base),
            can_run_and_skip
        );

        let skipped = ReviewerInput { skip: true, ..base };
        assert_eq!(
            detail_reviewer_actions(&active, false, false, &skipped),
            ReviewerActions {
                run: true,
                stop: false,
                skip: Some(false),
            }
        );

        let ready = ReviewerInput {
            ready: true,
            ..base
        };
        assert_eq!(
            detail_reviewer_actions(&active, false, false, &ready),
            ReviewerActions {
                run: true,
                stop: false,
                skip: None,
            }
        );

        let running = ReviewerInput {
            running: Some("codex"),
            ..base
        };
        assert_eq!(
            detail_reviewer_actions(&active, false, false, &running),
            ReviewerActions {
                run: false,
                stop: true,
                skip: None,
            }
        );

        let holding = ReviewerInput {
            holding: true,
            ..base
        };
        assert_eq!(
            detail_reviewer_actions(&active, false, false, &holding),
            ReviewerActions {
                run: false,
                stop: true,
                skip: None,
            }
        );

        let off = ReviewerInput { on: false, ..base };
        assert_eq!(detail_reviewer_actions(&active, false, false, &off), none);
    }

    #[test]
    fn teclas_de_verificacion_solo_actuan_cuando_su_boton_esta_disponible() {
        use hw_core::verify::{StepEnd, Verification, VerifyOutcome, VerifyStep};

        use crate::verify::VerifyPhase;

        let failed = Verification {
            outcome: VerifyOutcome::Failed,
            head: Some("abc1234".into()),
            finished: 50,
            steps: vec![VerifyStep {
                name: "Tests".into(),
                run: None,
                end: StepEnd::Failed,
                code: Some(1),
                secs: 4,
            }],
        };
        let input = VerifyInput {
            phase: None,
            verification: Some(&failed),
            tree: None,
            commands: Some(1),
            projects_error: false,
            ready: false,
            failures: 1,
            attempts: 3,
        };
        let none = VerifyActions {
            run: false,
            skip: false,
            log: false,
            configure: false,
        };

        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        let active = launched(2, "Activa", TaskStatus::Active);
        let with_pr = launched(3, "Con PR", TaskStatus::WithPr);
        let closed = launched(4, "Cerrada", TaskStatus::Closed);

        assert_eq!(detail_verify_actions(&pending, false, false, &input), none);
        assert_eq!(detail_verify_actions(&closed, false, false, &input), none);
        assert_eq!(detail_verify_actions(&active, true, false, &input), none);
        assert_eq!(detail_verify_actions(&active, false, true, &input), none);

        let expected = VerifyActions {
            run: true,
            skip: true,
            log: true,
            configure: false,
        };
        assert_eq!(
            detail_verify_actions(&active, false, false, &input),
            expected
        );
        assert_eq!(
            detail_verify_actions(&with_pr, false, false, &input),
            expected
        );

        let running = VerifyInput {
            phase: Some(&VerifyPhase::Checking),
            verification: None,
            tree: None,
            commands: Some(1),
            projects_error: false,
            ready: false,
            failures: 0,
            attempts: 3,
        };
        assert_eq!(
            detail_verify_actions(&active, false, false, &running),
            VerifyActions {
                run: false,
                skip: true,
                log: false,
                configure: false,
            }
        );
    }

    #[test]
    fn esc_cierra_la_ficha_de_tarea_sin_modificadores() {
        assert_eq!(
            task_detail_key(0, Some("escape"), None),
            Some(DetailKey::Close)
        );
        assert_eq!(task_detail_key(keys::MOD_CMD, Some("escape"), None), None);
    }

    #[test]
    fn revisar_en_pantalla_de_tarea_solo_si_esta_lanzada() {
        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        let active = launched(2, "Activa", TaskStatus::Active);
        let with_pr = launched(3, "Con PR", TaskStatus::WithPr);
        let closed = launched(4, "Cerrada", TaskStatus::Closed);

        assert!(!can_review_in_detail(&pending));
        assert!(can_review_in_detail(&active));
        assert!(can_review_in_detail(&with_pr));
        assert!(!can_review_in_detail(&closed));
    }

    #[test]
    fn tabla_de_teclas_incluye_pr_diff_y_abrir_pr() {
        assert!(TASK_LIST_KEYS.contains(&("r", "Refinar una pendiente o crear el PR")));
        assert!(TASK_LIST_KEYS.contains(&("v", "Ver los cambios")));
        assert!(TASK_LIST_KEYS.contains(&("o", "Abrir el PR en GitHub")));
        assert!(TASK_LIST_KEYS.contains(&("M", "Aprobar y mergear el PR")));
    }

    #[test]
    fn tabla_de_teclas_incluye_cerrar_y_descartar() {
        assert!(TASK_LIST_KEYS.contains(&("e", "Editar una tarea pendiente")));
        assert!(TASK_LIST_KEYS.contains(&("c", "Terminar la tarea")));
        assert!(TASK_LIST_KEYS.contains(&("x", "Descartar la tarea y sus cambios")));
        assert!(TASK_LIST_KEYS.contains(&("t", "Filtrar las pendientes por tipo")));
        assert_eq!(TASK_LIST_KEYS[1], ("⌥↑  ⌥↓", "Mover una tarea pendiente"));
        assert_eq!(TASK_LIST_KEYS.len(), 16);
    }

    #[test]
    fn solo_option_con_flechas_mueve_una_pendiente() {
        assert_eq!(move_key(keys::MOD_ALT, Some("up")), Some(-1));
        assert_eq!(move_key(keys::MOD_ALT, Some("down")), Some(1));
        for mods in [
            0,
            keys::MOD_SHIFT,
            keys::MOD_CMD,
            keys::MOD_ALT | keys::MOD_SHIFT,
            keys::MOD_ALT | keys::MOD_CMD,
            keys::MOD_ALT | keys::MOD_CTRL,
        ] {
            assert_eq!(move_key(mods, Some("up")), None);
            assert_eq!(move_key(mods, Some("down")), None);
        }
        for key in [Some("left"), Some("k"), Some("j"), Some("enter"), None] {
            assert_eq!(move_key(keys::MOD_ALT, key), None);
        }
    }

    #[test]
    fn mover_con_filtro_pasa_a_la_siguiente_pendiente_que_se_ve() {
        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/a"));
        let ids = [TaskKind::Fix, TaskKind::Idea, TaskKind::Fix].map(|kind| {
            let id = session.add_task("T".into(), String::new(), 10).unwrap();
            session.task_mut(id).unwrap().kind = Some(kind);
            id
        });
        let listed = |session: &Session, filter| -> Vec<TaskId> {
            session_task_groups(session, false, filter, |_| None, |_| None)
                .into_iter()
                .flat_map(|(_, tasks)| tasks)
                .map(|(t, _)| t.id)
                .collect()
        };
        let fix = Some(TaskKind::Fix);
        assert_eq!(listed(&session, fix), vec![ids[0], ids[2]]);

        assert!(session.move_pending_task(ids[0], 1, |t| !hidden_by_kind(t, fix)));
        assert_eq!(listed(&session, fix), vec![ids[2], ids[0]]);
        assert_eq!(listed(&session, None), vec![ids[1], ids[2], ids[0]]);
        assert!(!session.move_pending_task(ids[2], -1, |t| !hidden_by_kind(t, fix)));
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
            st.request_close(&active, CloseKind::Close, false, None, false),
            CloseStep::Arm(
                "c otra vez para terminar «Arreglar login» (quita el worktree y conserva la rama)"
                    .into()
            )
        );
        assert_eq!(st.pending_close, Some((TaskId(1), CloseKind::Close)));

        assert!(st.cancel_close());
        assert_eq!(st.pending_close, None);
        assert!(!st.cancel_close());

        assert_eq!(
            st.request_close(&active, CloseKind::Close, false, None, true),
            CloseStep::Arm(
                "c otra vez para terminar «Arreglar login» (quita el worktree y la rama local, ya mergeada)"
                    .into()
            )
        );
        assert_eq!(
            st.request_close(&active, CloseKind::Close, false, None, true),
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
            st.request_close(&with_pr, CloseKind::Close, false, None, false),
            CloseStep::Arm(_)
        ));
        assert_eq!(
            st.request_close(&with_pr, CloseKind::Discard, false, None, false),
            CloseStep::Arm(
                "x otra vez para descartar «Con PR» (quita el worktree y sus cambios)".into()
            )
        );
        assert_eq!(st.pending_close, Some((TaskId(2), CloseKind::Discard)));

        assert!(matches!(
            st.request_close(&other, CloseKind::Discard, false, None, false),
            CloseStep::Arm(_)
        ));
        assert_eq!(st.pending_close, Some((TaskId(3), CloseKind::Discard)));

        assert_eq!(
            st.request_close(&other, CloseKind::Discard, false, None, false),
            CloseStep::Confirm(TaskId(3), CloseKind::Discard)
        );
    }

    #[test]
    fn cierre_no_permitido_desarma_la_confirmacion() {
        let active = launched(1, "Activa", TaskStatus::Active);
        let pending = Task::new(TaskId(2), "Pendiente".into(), String::new(), 10);
        let mut st = TaskListState::default();

        assert!(matches!(
            st.request_close(&active, CloseKind::Close, false, None, false),
            CloseStep::Arm(_)
        ));
        assert_eq!(
            st.request_close(&pending, CloseKind::Discard, false, None, false),
            CloseStep::NotAllowed("Usa ⌫ para borrar una tarea pendiente")
        );
        assert_eq!(st.pending_close, None);

        assert_eq!(
            st.request_close(&pending, CloseKind::Close, false, None, false),
            CloseStep::Arm("c otra vez para terminar «Pendiente»".into())
        );
        assert_eq!(
            st.request_close(&pending, CloseKind::Close, false, None, false),
            CloseStep::Confirm(TaskId(2), CloseKind::Close)
        );

        assert!(matches!(
            st.request_close(&active, CloseKind::Discard, false, None, false),
            CloseStep::Arm(_)
        ));
        assert_eq!(
            st.request_close(&active, CloseKind::Discard, true, None, false),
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
                Some(AgentStatus::Working),
                false
            ),
            CloseStep::Arm(
                "El agente está trabajando: c otra vez para terminar «Arreglar login» (quita el worktree y conserva la rama)"
                    .into()
            )
        );
        assert_eq!(
            st.request_close(
                &active,
                CloseKind::Close,
                false,
                Some(AgentStatus::Working),
                false
            ),
            CloseStep::Confirm(TaskId(1), CloseKind::Close)
        );

        assert_eq!(
            st.request_close(
                &active,
                CloseKind::Discard,
                false,
                Some(AgentStatus::Working),
                false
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
                Some(AgentStatus::Blocked),
                false
            ),
            CloseStep::Arm(
                "El agente necesita input: c otra vez para terminar «Arreglar login» (quita el worktree y conserva la rama)"
                    .into()
            )
        );
        assert_eq!(
            st.request_close(
                &active,
                CloseKind::Close,
                false,
                Some(AgentStatus::Blocked),
                false
            ),
            CloseStep::Confirm(TaskId(1), CloseKind::Close)
        );

        assert_eq!(
            st.request_close(
                &active,
                CloseKind::Discard,
                false,
                Some(AgentStatus::Blocked),
                false
            ),
            CloseStep::Arm(
                "El agente necesita input: x otra vez para descartar «Arreglar login» (quita el worktree y sus cambios)"
                    .into()
            )
        );
        st.cancel_close();

        assert_eq!(
            st.request_close(
                &active,
                CloseKind::Close,
                false,
                Some(AgentStatus::Idle),
                false
            ),
            CloseStep::Arm(
                "c otra vez para terminar «Arreglar login» (quita el worktree y conserva la rama)"
                    .into()
            )
        );
        st.cancel_close();

        assert_eq!(
            st.request_close(
                &active,
                CloseKind::Discard,
                false,
                Some(AgentStatus::DoneUnseen),
                false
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
        let scope = Some(ListScope::Project(WorkspaceId(1)));
        let mut st = TaskListState::new(Some(WorkspaceId(1)));
        st.pending_close = Some((TaskId(4), CloseKind::Close));
        st.sync_context(scope, Some(WorkspaceView::List), false);
        assert_eq!(st.pending_close, Some((TaskId(4), CloseKind::Close)));
        st.sync_context(scope, Some(WorkspaceView::Principal), false);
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

    #[test]
    fn open_next_in_aplica_al_abrir_y_con_lista_ya_abierta() {
        let scope = Some(ListScope::Project(WorkspaceId(1)));
        let mut st = TaskListState::new(Some(WorkspaceId(1)));

        st.open_next_in(true);
        assert!(st.sync_context(scope, Some(WorkspaceView::List), false));
        assert!(st.show_finished());

        st.open_next_in(false);
        assert!(!st.sync_context(scope, Some(WorkspaceView::List), false));
        assert!(!st.show_finished());

        st.open_next_in(true);
        assert!(!st.sync_context(scope, Some(WorkspaceView::List), false));
        assert!(st.show_finished());

        assert!(!st.sync_context(scope, Some(WorkspaceView::Task(TaskId(1))), true));
        st.open_next_in(false);
        assert!(st.sync_context(scope, Some(WorkspaceView::List), false));
        assert!(!st.show_finished());

        assert!(!st.sync_context(scope, Some(WorkspaceView::Principal), false));
        assert!(st.sync_context(scope, Some(WorkspaceView::List), false));
        assert!(!st.show_finished());
    }

    #[test]
    fn seleccion_valida_en_lista_de_tareas() {
        let visible = [TaskId(1), TaskId(2), TaskId(3)];
        assert_eq!(valid_selection(None, &visible), Some(TaskId(1)));
        assert_eq!(valid_selection(Some(TaskId(2)), &visible), Some(TaskId(2)));
        assert_eq!(valid_selection(Some(TaskId(9)), &visible), Some(TaskId(1)));
        assert_eq!(valid_selection(None, &[]), None);
        assert_eq!(valid_selection(Some(TaskId(1)), &[]), None);
    }

    #[test]
    fn sync_card_solo_dispara_al_abrir_o_cambiar_de_ficha() {
        let mut st = TaskListState::default();
        assert_eq!(st.sync_card(None), None);
        assert_eq!(st.sync_card(Some(TaskId(1))), Some(TaskId(1)));
        assert_eq!(st.sync_card(Some(TaskId(1))), None);
        assert_eq!(st.sync_card(Some(TaskId(2))), Some(TaskId(2)));
        assert_eq!(st.sync_card(Some(TaskId(2))), None);
        assert_eq!(st.sync_card(None), None);
        assert_eq!(st.sync_card(Some(TaskId(2))), Some(TaskId(2)));
    }
}
