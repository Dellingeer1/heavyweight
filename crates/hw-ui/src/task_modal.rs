use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use hw_core::config::Config;
use hw_core::missing::missing_task;
use hw_core::{
    DEFAULT_PROFILE, LaunchSpecs, MAX_DESCRIPTION_CHARS, Proposal, Session, Task, TaskId, TaskKind,
    TaskStatus, WorkspaceId,
};
use hw_render::FontStyle;
use winit::event_loop::ActiveEventLoop;

use crate::keys::{Action, MOD_ALT, MOD_CMD, MOD_CTRL, MOD_SHIFT};
use crate::line_edit::{EditKey, EditOutcome, LineEdit};
use crate::task_launch::resolve_profile;
use crate::task_list::hidden_by_kind;
use crate::text_area::{AreaKey, AreaOutcome, TextArea};
use crate::{App, macos};

pub(crate) const MAX_TASK_TITLE_CHARS: usize = 200;
pub(crate) const DEFAULT_DESCRIPTION_WIDTH: f32 = 440.0;
pub(crate) const EMPTY_TITLE_TOAST: &str = "La tarea necesita un título";

pub(crate) const TASK_MODAL_KEYS: &[(&str, &str)] = &[
    ("Tab  ⇧Tab", "Cambiar de campo"),
    (
        "↩",
        "Crear o guardar la tarea desde el título o la descripción",
    ),
    ("⇧↩", "Salto de línea en la descripción"),
    ("⌘↩", "Crear o guardar la tarea desde cualquier campo"),
    ("↩  Espacio", "Alternar el interruptor con foco"),
    ("←  →", "Cambiar el proyecto, el tipo o el perfil con foco"),
    (
        "↩  Espacio",
        "Activar Crear o Cancelar (con foco en el botón)",
    ),
    ("Esc", "Cancelar"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectOption {
    pub id: WorkspaceId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileOption {
    pub name: String,
    pub label: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalFocus {
    Project,
    Kind,
    Title,
    Description,
    Worktree,
    Profile,
    Launch,
    Create,
    Cancel,
}

impl ModalFocus {
    pub fn next(self) -> Self {
        match self {
            Self::Project => Self::Kind,
            Self::Kind => Self::Title,
            Self::Title => Self::Description,
            Self::Description => Self::Worktree,
            Self::Worktree => Self::Profile,
            Self::Profile => Self::Launch,
            Self::Launch => Self::Create,
            Self::Create => Self::Cancel,
            Self::Cancel => Self::Project,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Project => Self::Cancel,
            Self::Kind => Self::Project,
            Self::Title => Self::Kind,
            Self::Description => Self::Title,
            Self::Worktree => Self::Description,
            Self::Profile => Self::Worktree,
            Self::Launch => Self::Profile,
            Self::Create => Self::Launch,
            Self::Cancel => Self::Create,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModalOutcome {
    Changed,
    Moved,
    Unchanged,
    Submit {
        title: String,
        description: String,
        use_worktree: bool,
        launch_now: bool,
        profile: Option<String>,
        kind: Option<TaskKind>,
    },
    EmptyTitle,
    Cancel,
    Cut(String),
}

#[derive(Debug, Clone)]
pub struct TaskModal {
    pub workspace: Option<WorkspaceId>,
    pub projects: Vec<ProjectOption>,
    pub capture: bool,
    pub edit: Option<TaskId>,
    pub adjusting: Option<u64>,
    pub kind: Option<TaskKind>,
    pub allows_no_kind: bool,
    pub title: LineEdit,
    pub description: TextArea,
    pub use_worktree: bool,
    pub launch_now: bool,
    pub profiles: Vec<ProfileOption>,
    pub profile: usize,
    pub role_profile: usize,
    pub initial_profile: usize,
    pub stored_profile: Option<String>,
    pub focus: ModalFocus,
    pub description_width: f32,
    pub description_scroll: usize,
}

impl Default for TaskModal {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskModal {
    pub fn new() -> Self {
        Self {
            workspace: None,
            projects: Vec::new(),
            capture: false,
            edit: None,
            adjusting: None,
            kind: Some(TaskKind::Idea),
            allows_no_kind: false,
            title: LineEdit::new("", MAX_TASK_TITLE_CHARS),
            description: TextArea::new("", MAX_DESCRIPTION_CHARS),
            use_worktree: true,
            launch_now: false,
            profiles: Vec::new(),
            profile: 0,
            role_profile: 0,
            initial_profile: 0,
            stored_profile: None,
            focus: ModalFocus::Title,
            description_width: DEFAULT_DESCRIPTION_WIDTH,
            description_scroll: 0,
        }
    }

    pub fn for_edit(
        task: &Task,
        workspace: WorkspaceId,
        profiles: Vec<ProfileOption>,
        role_profile: usize,
    ) -> Self {
        let mut title = LineEdit::new(&task.title, MAX_TASK_TITLE_CHARS);
        title.deselect();
        let text = task
            .proposal
            .as_ref()
            .map_or_else(|| task.description.clone(), Proposal::text);
        let mut description = TextArea::new(&text, MAX_DESCRIPTION_CHARS);
        description.deselect();
        let focus = if task.proposal.is_some() {
            while description.cursor() > 0 {
                description.apply(&AreaKey::Up, f32::INFINITY, |_| 0.0);
            }
            ModalFocus::Description
        } else {
            ModalFocus::Title
        };
        let profile = task
            .profile
            .as_deref()
            .and_then(|name| profiles.iter().position(|opt| opt.name == name))
            .unwrap_or(role_profile);
        Self {
            workspace: Some(workspace),
            projects: Vec::new(),
            capture: false,
            edit: Some(task.id),
            adjusting: task.proposal.as_ref().map(|p| p.created),
            kind: task.kind,
            allows_no_kind: task.kind.is_none(),
            title,
            description,
            use_worktree: task.use_worktree,
            launch_now: false,
            profiles,
            profile,
            role_profile,
            initial_profile: profile,
            stored_profile: task.profile.clone(),
            focus,
            description_width: DEFAULT_DESCRIPTION_WIDTH,
            description_scroll: 0,
        }
    }

    pub fn focus_accepts_text(&self) -> bool {
        matches!(self.focus, ModalFocus::Title | ModalFocus::Description)
    }

    pub fn shows_projects(&self) -> bool {
        self.edit.is_none() && self.projects.len() >= 2
    }

    pub fn shows_profile(&self) -> bool {
        self.profiles.len() >= 2
    }

    pub fn step_focus(&mut self, back: bool) {
        let mut next = if back {
            self.focus.prev()
        } else {
            self.focus.next()
        };
        while (next == ModalFocus::Project && !self.shows_projects())
            || (next == ModalFocus::Profile && !self.shows_profile())
        {
            next = if back { next.prev() } else { next.next() };
        }
        self.focus = next;
    }

    pub fn step_project(&mut self, delta: isize) -> bool {
        if !self.shows_projects() || delta == 0 {
            return false;
        }
        let len = self.projects.len() as isize;
        let cur = self
            .workspace
            .and_then(|id| self.projects.iter().position(|p| p.id == id))
            .unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(len) as usize;
        self.workspace = Some(self.projects[next].id);
        self.focus = ModalFocus::Project;
        true
    }

    pub fn step_kind(&mut self, delta: isize) -> bool {
        if delta == 0 {
            return false;
        }
        let options: Vec<Option<TaskKind>> = self
            .allows_no_kind
            .then_some(None)
            .into_iter()
            .chain(TaskKind::ALL.map(Some))
            .collect();
        let cur = options.iter().position(|k| *k == self.kind).unwrap_or(0) as isize;
        self.kind = options[(cur + delta).rem_euclid(options.len() as isize) as usize];
        self.focus = ModalFocus::Kind;
        true
    }

    pub fn step_profile(&mut self, delta: isize) -> bool {
        let len = self.profiles.len();
        if len < 2 || delta == 0 {
            return false;
        }
        let cur = self.profile.min(len - 1) as isize;
        self.profile = (cur + delta).rem_euclid(len as isize) as usize;
        self.focus = ModalFocus::Profile;
        true
    }

    pub fn insert(&mut self, text: &str) -> bool {
        match self.focus {
            ModalFocus::Title => self.title.insert(text),
            ModalFocus::Description => self.description.insert(text),
            ModalFocus::Project
            | ModalFocus::Kind
            | ModalFocus::Worktree
            | ModalFocus::Profile
            | ModalFocus::Launch
            | ModalFocus::Create
            | ModalFocus::Cancel => false,
        }
    }

    pub fn select_all(&mut self) -> bool {
        match self.focus {
            ModalFocus::Title => {
                if self.title.text().is_empty() {
                    return false;
                }
                self.title.select_all();
                true
            }
            ModalFocus::Description => {
                if self.description.text().is_empty() {
                    return false;
                }
                self.description.select_all();
                true
            }
            ModalFocus::Project
            | ModalFocus::Kind
            | ModalFocus::Worktree
            | ModalFocus::Profile
            | ModalFocus::Launch
            | ModalFocus::Create
            | ModalFocus::Cancel => false,
        }
    }

    pub fn copy_text(&self) -> Option<&str> {
        match self.focus {
            ModalFocus::Title => (self.title.is_all_selected() && !self.title.text().is_empty())
                .then_some(self.title.text()),
            ModalFocus::Description => (self.description.is_all_selected()
                && !self.description.text().is_empty())
            .then_some(self.description.text()),
            ModalFocus::Project
            | ModalFocus::Kind
            | ModalFocus::Worktree
            | ModalFocus::Profile
            | ModalFocus::Launch
            | ModalFocus::Create
            | ModalFocus::Cancel => None,
        }
    }

    pub fn toggle(&mut self, which: ModalFocus) -> bool {
        match which {
            ModalFocus::Worktree => self.use_worktree = !self.use_worktree,
            ModalFocus::Launch => self.launch_now = !self.launch_now,
            _ => return false,
        }
        self.focus = which;
        true
    }

    pub fn try_submit(&mut self) -> ModalOutcome {
        let title = self.title.text().trim();
        if title.is_empty() {
            self.focus = ModalFocus::Title;
            return ModalOutcome::EmptyTitle;
        }
        let profile = if self.edit.is_some() && self.profile == self.initial_profile {
            self.stored_profile.clone()
        } else if self.profile == self.role_profile {
            None
        } else {
            self.profiles.get(self.profile).map(|p| p.name.clone())
        };
        ModalOutcome::Submit {
            title: title.to_string(),
            description: self.description.text().trim().to_string(),
            use_worktree: self.use_worktree,
            launch_now: self.launch_now,
            profile,
            kind: self.kind,
        }
    }

    pub fn handle_key(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        measure: impl Fn(&str) -> f32,
    ) -> ModalOutcome {
        let cmd = mods & MOD_CMD != 0;
        let ctrl = mods & MOD_CTRL != 0;
        let alt = mods & MOD_ALT != 0;
        let shift = mods & MOD_SHIFT != 0;

        if mods == 0 && key == Some("escape") {
            return ModalOutcome::Cancel;
        }
        if mods == MOD_CMD && key == Some("enter") {
            return self.try_submit();
        }
        if key == Some("tab") && !cmd && !ctrl && !alt {
            self.step_focus(shift);
            return ModalOutcome::Moved;
        }

        let is_space = mods == 0 && (key == Some("space") || text == Some(" "));
        let is_plain_enter = mods == 0 && key == Some("enter");
        let is_left = mods == 0 && key == Some("left");
        let is_right = mods == 0 && key == Some("right");
        let effective_text = text.or(if key == Some("space") {
            Some(" ")
        } else {
            None
        });

        match self.focus {
            ModalFocus::Project => {
                let delta = if is_right || is_space || is_plain_enter {
                    1
                } else if is_left {
                    -1
                } else {
                    0
                };
                if delta != 0 && self.step_project(delta) {
                    ModalOutcome::Changed
                } else {
                    ModalOutcome::Unchanged
                }
            }
            ModalFocus::Kind => {
                let delta = if is_right || is_space || is_plain_enter {
                    1
                } else if is_left {
                    -1
                } else {
                    0
                };
                if self.step_kind(delta) {
                    ModalOutcome::Changed
                } else {
                    ModalOutcome::Unchanged
                }
            }
            ModalFocus::Title => {
                if is_plain_enter {
                    return self.try_submit();
                }
                if key == Some("enter") {
                    return ModalOutcome::Unchanged;
                }
                let Some(edit_key) = EditKey::from_parts(mods, key, effective_text) else {
                    return ModalOutcome::Unchanged;
                };
                match self.title.apply(&edit_key) {
                    EditOutcome::Submit { .. } => self.try_submit(),
                    EditOutcome::Cancel => ModalOutcome::Cancel,
                    EditOutcome::Cut(cut) => ModalOutcome::Cut(cut),
                    EditOutcome::Changed => ModalOutcome::Changed,
                    EditOutcome::Moved => ModalOutcome::Moved,
                    EditOutcome::Unchanged => ModalOutcome::Unchanged,
                }
            }
            ModalFocus::Description => {
                if is_plain_enter {
                    return self.try_submit();
                }
                if key == Some("enter") && mods != MOD_SHIFT {
                    return ModalOutcome::Unchanged;
                }
                let Some(area_key) = AreaKey::from_parts(mods, key, effective_text) else {
                    return ModalOutcome::Unchanged;
                };
                match self
                    .description
                    .apply(&area_key, self.description_width, measure)
                {
                    AreaOutcome::Submit => self.try_submit(),
                    AreaOutcome::Cancel => ModalOutcome::Cancel,
                    AreaOutcome::Cut(cut) => ModalOutcome::Cut(cut),
                    AreaOutcome::Changed => ModalOutcome::Changed,
                    AreaOutcome::Moved => ModalOutcome::Moved,
                    AreaOutcome::Unchanged => ModalOutcome::Unchanged,
                }
            }
            ModalFocus::Worktree | ModalFocus::Launch => {
                if (is_space || is_plain_enter) && self.toggle(self.focus) {
                    ModalOutcome::Changed
                } else {
                    ModalOutcome::Unchanged
                }
            }
            ModalFocus::Profile => {
                let delta = if is_right || is_space || is_plain_enter {
                    1
                } else if is_left {
                    -1
                } else {
                    0
                };
                if delta != 0 && self.step_profile(delta) {
                    ModalOutcome::Changed
                } else {
                    ModalOutcome::Unchanged
                }
            }
            ModalFocus::Create => {
                if is_space || is_plain_enter {
                    self.try_submit()
                } else {
                    ModalOutcome::Unchanged
                }
            }
            ModalFocus::Cancel => {
                if is_space || is_plain_enter {
                    ModalOutcome::Cancel
                } else {
                    ModalOutcome::Unchanged
                }
            }
        }
    }
}

pub fn kind_label(kind: Option<TaskKind>) -> &'static str {
    kind.map_or("Sin tipo", TaskKind::label)
}

pub fn profile_options(cfg: &Config, specs: &LaunchSpecs) -> (Vec<ProfileOption>, usize) {
    let options: Vec<ProfileOption> = cfg
        .profile_names()
        .into_iter()
        .map(|name| {
            let label = if name == DEFAULT_PROFILE {
                "Predeterminado".to_string()
            } else {
                name.clone()
            };
            let resolved = resolve_profile(cfg, specs, Some(&name));
            let agent = hw_core::agent::display_name(&resolved.agent);
            let mut parts = Vec::with_capacity(3);
            if !agent.is_empty() {
                parts.push(agent);
            }
            let model = resolved.model.trim();
            if !model.is_empty() {
                parts.push(model.to_string());
            }
            let effort = resolved.effort.trim();
            if !effort.is_empty() {
                parts.push(effort.to_string());
            }
            ProfileOption {
                name,
                label,
                detail: parts.join(" · "),
            }
        })
        .collect();
    let role_name = cfg.task_profile_name(None);
    let index = options
        .iter()
        .position(|opt| opt.name == role_name)
        .unwrap_or(0);
    (options, index)
}

fn fallback_measure(s: &str, scale: f32) -> f32 {
    s.chars().count() as f32 * 8.0 * scale.max(1.0)
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn target_workspace_for_new_task(
    session: &Session,
    selected: Option<TaskId>,
) -> Option<WorkspaceId> {
    if session.dashboard
        && let Some(id) = selected
        && let Some(ws) = session
            .workspaces
            .iter()
            .find(|w| w.tasks.iter().any(|t| t.id == id))
    {
        return Some(ws.id);
    }
    session.active_workspace().map(|w| w.id)
}

pub(crate) fn can_edit_task(task: &Task, busy: bool) -> bool {
    !busy && task.status == TaskStatus::Pending && task.worktree.is_none()
}

pub(crate) fn apply_edit(
    task: &mut Task,
    title: String,
    description: String,
    adjusting: Option<u64>,
    use_worktree: bool,
    profile: Option<String>,
    kind: Option<TaskKind>,
) {
    task.title = title;
    if adjusting.is_some() {
        task.refine_description(description);
        if task.proposal.as_ref().map(|p| p.created) == adjusting {
            task.discard_proposal();
        }
    } else {
        task.description = description;
    }
    task.use_worktree = use_worktree;
    task.profile = profile;
    task.kind = kind;
}

pub(crate) fn created_toast(project: &str, title: &str) -> String {
    if title.chars().count() > 60 {
        let short: String = title.chars().take(59).collect();
        format!("Tarea creada en {project}: {short}…")
    } else {
        format!("Tarea creada en {project}: {title}")
    }
}

impl App {
    fn show_task_modal(&mut self, modal: TaskModal) {
        self.task_list.cancel_delete();
        self.press = None;
        self.link_hover = None;
        self.preedit = None;
        self.nav = None;
        self.shortcuts = None;
        self.task_modal = Some(modal);
        self.needs_redraw = true;
    }

    fn new_task_modal(&self, workspace: WorkspaceId, capture: bool) -> TaskModal {
        let projects = self
            .session
            .workspaces
            .iter()
            .map(|w| ProjectOption {
                id: w.id,
                name: w.name.clone(),
            })
            .collect();
        let (profiles, role_profile) = profile_options(&self.config, &self.launch_specs);
        TaskModal {
            workspace: Some(workspace),
            projects,
            capture,
            use_worktree: self.config.tasks.worktree,
            profiles,
            profile: role_profile,
            role_profile,
            ..TaskModal::new()
        }
    }

    fn open_new_task(&mut self, capture: bool) {
        let Some(workspace) =
            target_workspace_for_new_task(&self.session, self.selected_visible_task())
        else {
            if capture {
                self.toast("Abre un proyecto para crear tareas");
            }
            return;
        };
        let modal = self.new_task_modal(workspace, capture);
        self.show_task_modal(modal);
    }

    pub(crate) fn open_missing_task(&mut self, root: PathBuf) {
        let Some(workspace) = self
            .session
            .workspaces
            .iter()
            .find(|w| w.root == root)
            .map(|w| w.id)
        else {
            return;
        };
        let Some(missing) = self.projects.diagnosis(&root).and_then(missing_task) else {
            return;
        };
        let mut title = LineEdit::new(&missing.title, MAX_TASK_TITLE_CHARS);
        title.deselect();
        let mut description = TextArea::new(&missing.description, MAX_DESCRIPTION_CHARS);
        description.deselect();
        let mut modal = self.new_task_modal(workspace, false);
        modal.kind = Some(TaskKind::Feature);
        modal.title = title;
        modal.description = description;
        modal.launch_now = false;
        modal.focus = ModalFocus::Title;
        self.show_task_modal(modal);
    }

    pub(crate) fn open_task_modal(&mut self) {
        self.open_new_task(false);
    }

    pub(crate) fn capture_task(&mut self) {
        if self.task_modal.is_some() {
            return;
        }
        self.open_new_task(true);
    }

    pub(crate) fn open_edit_modal(&mut self, id: TaskId) {
        let Some((workspace, task)) = self
            .session
            .workspaces
            .iter()
            .find_map(|w| w.tasks.iter().find(|t| t.id == id).map(|t| (w.id, t)))
        else {
            return;
        };
        if !can_edit_task(task, self.task_busy(id)) {
            self.toast("Solo se pueden editar tareas pendientes");
            return;
        }
        let (profiles, role_profile) = profile_options(&self.config, &self.launch_specs);
        let modal = TaskModal::for_edit(task, workspace, profiles, role_profile);
        self.show_task_modal(modal);
    }

    pub(crate) fn submit_task_modal(&mut self) {
        let Some(outcome) = self.task_modal.as_mut().map(TaskModal::try_submit) else {
            return;
        };
        self.apply_task_modal_outcome(outcome);
    }

    pub(crate) fn cancel_task_modal(&mut self) {
        if self.task_modal.is_some() {
            self.apply_task_modal_outcome(ModalOutcome::Cancel);
        }
    }

    pub(crate) fn task_modal_input(
        &mut self,
        mods: u8,
        key: Option<&str>,
        text: Option<&str>,
        el: &ActiveEventLoop,
    ) {
        if let Some(k) = key
            && let Some(a) = self.keymap.lookup_with_text(mods, k, text)
        {
            match a {
                Action::Quit => {
                    self.action(Action::Quit, el);
                    return;
                }
                Action::Copy | Action::Paste | Action::SelectAll => {
                    self.text_field_action(a);
                    return;
                }
                _ => {}
            }
        }
        let is_cut = mods == MOD_CMD && key == Some("x");
        if self.preedit.is_some() && !is_cut {
            return;
        }
        let scale = self.scale;
        let outcome = {
            let Some(modal) = &mut self.task_modal else {
                return;
            };
            if let Some(r) = self.renderer.as_mut() {
                let ts = RefCell::new(&mut r.text);
                modal.handle_key(mods, key, text, |s| {
                    ts.borrow_mut().measure(s, FontStyle::Ui)
                })
            } else {
                modal.handle_key(mods, key, text, |s| fallback_measure(s, scale))
            }
        };
        self.apply_task_modal_outcome(outcome);
    }

    fn apply_task_modal_outcome(&mut self, outcome: ModalOutcome) {
        match outcome {
            ModalOutcome::Submit {
                title,
                description,
                use_worktree,
                launch_now,
                profile,
                kind,
            } => {
                self.preedit = None;
                if let Some(id) = self.task_modal.as_ref().and_then(|m| m.edit) {
                    let busy = self.task_busy(id);
                    if self
                        .session
                        .task(id)
                        .is_none_or(|t| !can_edit_task(t, busy))
                    {
                        self.toast("La tarea ya no está pendiente");
                        return;
                    }
                    let adjusting = self.task_modal.take().and_then(|m| m.adjusting);
                    if let Some(task) = self.session.task_mut(id) {
                        apply_edit(
                            task,
                            title,
                            description,
                            adjusting,
                            use_worktree,
                            profile,
                            kind,
                        );
                    }
                    self.task_list.select(Some(id));
                    if self.in_task_list() {
                        self.reselect_visible_task();
                    }
                    self.schedule_save();
                    if launch_now {
                        self.launch_task(id, true);
                    }
                    self.needs_redraw = true;
                    return;
                }
                let modal = self.task_modal.take();
                let capture = modal.as_ref().is_some_and(|m| m.capture);
                let workspace = modal.and_then(|m| m.workspace);
                let created = match workspace {
                    Some(ws_id) => self
                        .session
                        .add_task_to(ws_id, title, description, unix_now()),
                    None => self.session.add_task(title, description, unix_now()),
                };
                if let Some(id) = created {
                    if let Some(task) = self.session.task_mut(id) {
                        task.use_worktree = use_worktree;
                        task.profile = profile;
                        task.kind = kind;
                    }
                    if !capture {
                        self.task_list.set_show_finished(false);
                        let filter = self.task_list.kind_filter();
                        if self
                            .session
                            .task(id)
                            .is_some_and(|t| hidden_by_kind(t, filter))
                        {
                            self.task_list.clear_kind_filter();
                        }
                    }
                    if self.in_task_list() && self.visible_tasks().iter().any(|(t, _)| t.id == id) {
                        self.task_list.select(Some(id));
                    } else if let Some((project, title)) =
                        self.session.workspaces.iter().find_map(|w| {
                            w.tasks
                                .iter()
                                .find(|t| t.id == id)
                                .map(|t| (w.name.as_str(), t.title.as_str()))
                        })
                    {
                        let msg = created_toast(project, title);
                        self.toast(msg);
                    }
                    self.schedule_save();
                    if launch_now {
                        self.launch_task(id, true);
                    }
                } else {
                    self.toast("El proyecto ya no está abierto");
                }
                self.needs_redraw = true;
            }
            ModalOutcome::EmptyTitle => {
                self.preedit = None;
                self.toast(EMPTY_TITLE_TOAST);
            }
            ModalOutcome::Cancel => {
                self.preedit = None;
                self.task_modal = None;
                self.needs_redraw = true;
            }
            ModalOutcome::Cut(text) => {
                macos::clipboard_set(&text);
                self.needs_redraw = true;
            }
            ModalOutcome::Changed | ModalOutcome::Moved => {
                if self
                    .task_modal
                    .as_ref()
                    .is_some_and(|m| !m.focus_accepts_text())
                {
                    self.preedit = None;
                }
                self.needs_redraw = true;
            }
            ModalOutcome::Unchanged => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mono(s: &str) -> f32 {
        s.chars().count() as f32
    }

    fn key(modal: &mut TaskModal, mods: u8, k: &str, text: Option<&str>) -> ModalOutcome {
        modal.handle_key(mods, Some(k), text, mono)
    }

    #[test]
    fn ciclo_de_foco_con_tab_y_shift_tab() {
        let mut m = TaskModal::new();
        assert_eq!(m.focus, ModalFocus::Title);
        assert!(!m.launch_now);

        let forward = [
            ModalFocus::Description,
            ModalFocus::Worktree,
            ModalFocus::Launch,
            ModalFocus::Create,
            ModalFocus::Cancel,
            ModalFocus::Kind,
            ModalFocus::Title,
        ];
        for expected in forward {
            assert_eq!(key(&mut m, 0, "tab", None), ModalOutcome::Moved);
            assert_eq!(m.focus, expected);
        }

        let backward = [
            ModalFocus::Kind,
            ModalFocus::Cancel,
            ModalFocus::Create,
            ModalFocus::Launch,
            ModalFocus::Worktree,
            ModalFocus::Description,
            ModalFocus::Title,
        ];
        for expected in backward {
            assert_eq!(key(&mut m, MOD_SHIFT, "tab", None), ModalOutcome::Moved);
            assert_eq!(m.focus, expected);
        }

        assert_eq!(key(&mut m, MOD_CMD, "tab", None), ModalOutcome::Unchanged);
        assert_eq!(key(&mut m, MOD_CTRL, "tab", None), ModalOutcome::Unchanged);
        assert_eq!(m.focus, ModalFocus::Title);
        assert_eq!(m.title.text(), "");
    }

    #[test]
    fn enter_en_cada_foco() {
        let mut m = TaskModal::new();
        assert!(m.insert("  Arreglar bug  "));
        m.focus = ModalFocus::Description;
        assert!(m.insert("Detalle"));

        m.focus = ModalFocus::Title;
        assert_eq!(
            key(&mut m, 0, "enter", None),
            ModalOutcome::Submit {
                title: "Arreglar bug".into(),
                description: "Detalle".into(),
                use_worktree: true,
                launch_now: false,
                profile: None,
                kind: Some(TaskKind::Idea),
            }
        );

        m.focus = ModalFocus::Description;
        assert_eq!(
            key(&mut m, 0, "enter", None),
            ModalOutcome::Submit {
                title: "Arreglar bug".into(),
                description: "Detalle".into(),
                use_worktree: true,
                launch_now: false,
                profile: None,
                kind: Some(TaskKind::Idea),
            }
        );

        m.focus = ModalFocus::Launch;
        assert_eq!(key(&mut m, 0, "enter", None), ModalOutcome::Changed);
        assert!(m.launch_now);

        m.focus = ModalFocus::Create;
        assert_eq!(
            key(&mut m, 0, "enter", None),
            ModalOutcome::Submit {
                title: "Arreglar bug".into(),
                description: "Detalle".into(),
                use_worktree: true,
                launch_now: true,
                profile: None,
                kind: Some(TaskKind::Idea),
            }
        );
        assert_eq!(
            key(&mut m, 0, "space", Some(" ")),
            ModalOutcome::Submit {
                title: "Arreglar bug".into(),
                description: "Detalle".into(),
                use_worktree: true,
                launch_now: true,
                profile: None,
                kind: Some(TaskKind::Idea),
            }
        );

        m.focus = ModalFocus::Cancel;
        assert_eq!(key(&mut m, 0, "enter", None), ModalOutcome::Cancel);
        assert_eq!(key(&mut m, 0, "space", None), ModalOutcome::Cancel);
    }

    #[test]
    fn shift_enter_y_flechas_en_descripcion() {
        let mut m = TaskModal::new();
        m.description_width = 20.0;
        assert!(m.insert("Titulo"));
        assert_eq!(
            key(&mut m, MOD_SHIFT, "enter", None),
            ModalOutcome::Unchanged
        );
        assert_eq!(m.title.text(), "Titulo");

        m.focus = ModalFocus::Description;
        assert!(m.insert("linea 1"));
        assert_eq!(key(&mut m, MOD_SHIFT, "enter", None), ModalOutcome::Changed);
        assert!(m.insert("linea 2"));
        assert_eq!(m.description.text(), "linea 1\nlinea 2");

        let end_cursor = m.description.cursor();
        assert_eq!(key(&mut m, 0, "up", None), ModalOutcome::Moved);
        assert_eq!(m.description.cursor(), "linea 1".len());
        assert_eq!(key(&mut m, 0, "down", None), ModalOutcome::Moved);
        assert_eq!(m.description.cursor(), end_cursor);
    }

    #[test]
    fn cmd_enter_y_esc_desde_cualquier_foco() {
        let foci = [
            ModalFocus::Title,
            ModalFocus::Description,
            ModalFocus::Worktree,
            ModalFocus::Profile,
            ModalFocus::Launch,
            ModalFocus::Create,
            ModalFocus::Cancel,
            ModalFocus::Kind,
        ];

        for focus in foci {
            let mut m = TaskModal::new();
            m.insert("Tarea");
            m.focus = focus;
            assert_eq!(key(&mut m, 0, "escape", None), ModalOutcome::Cancel);
            assert_eq!(
                key(&mut m, MOD_CMD, "enter", None),
                ModalOutcome::Submit {
                    title: "Tarea".into(),
                    description: String::new(),
                    use_worktree: true,
                    launch_now: false,
                    profile: None,
                    kind: Some(TaskKind::Idea),
                }
            );
        }
    }

    #[test]
    fn titulo_vacio_no_crea_y_deja_foco_en_titulo() {
        let mut m = TaskModal::new();
        assert!(m.insert("   "));
        m.focus = ModalFocus::Description;
        assert!(m.insert("Descripcion"));

        assert_eq!(key(&mut m, 0, "enter", None), ModalOutcome::EmptyTitle);
        assert_eq!(m.focus, ModalFocus::Title);

        m.focus = ModalFocus::Create;
        assert_eq!(key(&mut m, 0, "enter", None), ModalOutcome::EmptyTitle);
        assert_eq!(m.focus, ModalFocus::Title);

        m.focus = ModalFocus::Create;
        assert_eq!(key(&mut m, 0, "space", None), ModalOutcome::EmptyTitle);
        assert_eq!(m.focus, ModalFocus::Title);

        for focus in [
            ModalFocus::Title,
            ModalFocus::Description,
            ModalFocus::Worktree,
            ModalFocus::Launch,
            ModalFocus::Create,
            ModalFocus::Cancel,
            ModalFocus::Kind,
        ] {
            m.focus = focus;
            assert_eq!(
                key(&mut m, MOD_CMD, "enter", None),
                ModalOutcome::EmptyTitle
            );
            assert_eq!(m.focus, ModalFocus::Title);
        }
    }

    #[test]
    fn texto_al_campo_con_foco_y_descartado_en_los_demas() {
        let mut m = TaskModal::new();
        assert!(m.insert("Titulo"));
        assert_eq!(m.title.text(), "Titulo");
        assert_eq!(m.description.text(), "");

        m.focus = ModalFocus::Description;
        assert!(m.insert("Cuerpo"));
        assert_eq!(m.title.text(), "Titulo");
        assert_eq!(m.description.text(), "Cuerpo");

        for focus in [
            ModalFocus::Worktree,
            ModalFocus::Launch,
            ModalFocus::Create,
            ModalFocus::Cancel,
            ModalFocus::Kind,
        ] {
            m.focus = focus;
            assert!(!m.insert("ignorado"));
            assert_eq!(key(&mut m, 0, "a", Some("a")), ModalOutcome::Unchanged);
            assert!(!m.select_all());
            assert_eq!(m.copy_text(), None);
            assert_eq!(key(&mut m, MOD_CMD, "x", None), ModalOutcome::Unchanged);
        }
        assert_eq!(m.title.text(), "Titulo");
        assert_eq!(m.description.text(), "Cuerpo");

        m.focus = ModalFocus::Title;
        assert!(m.select_all());
        assert_eq!(m.copy_text(), Some("Titulo"));
        assert_eq!(
            key(&mut m, MOD_CMD, "x", None),
            ModalOutcome::Cut("Titulo".into())
        );
        assert_eq!(m.title.text(), "");

        m.focus = ModalFocus::Description;
        assert!(m.select_all());
        assert_eq!(m.copy_text(), Some("Cuerpo"));
        assert_eq!(
            key(&mut m, MOD_CMD, "x", None),
            ModalOutcome::Cut("Cuerpo".into())
        );
        assert_eq!(m.description.text(), "");
    }

    #[test]
    fn interruptor_con_espacio() {
        let mut m = TaskModal::new();
        m.focus = ModalFocus::Launch;
        assert!(!m.launch_now);

        assert_eq!(key(&mut m, 0, "space", Some(" ")), ModalOutcome::Changed);
        assert!(m.launch_now);

        assert_eq!(key(&mut m, 0, "space", None), ModalOutcome::Changed);
        assert!(!m.launch_now);
    }

    #[test]
    fn interruptor_de_worktree_se_alterna_y_viaja_al_crear() {
        let mut m = TaskModal::new();
        m.insert("Tarea");
        assert!(m.use_worktree);

        m.focus = ModalFocus::Worktree;
        assert_eq!(key(&mut m, 0, "space", Some(" ")), ModalOutcome::Changed);
        assert!(!m.use_worktree);
        assert!(!m.launch_now);
        assert_eq!(
            key(&mut m, MOD_CMD, "enter", None),
            ModalOutcome::Submit {
                title: "Tarea".into(),
                description: String::new(),
                use_worktree: false,
                launch_now: false,
                profile: None,
                kind: Some(TaskKind::Idea),
            }
        );
        assert_eq!(key(&mut m, 0, "enter", None), ModalOutcome::Changed);
        assert!(m.use_worktree);

        m.focus = ModalFocus::Title;
        assert!(m.toggle(ModalFocus::Launch));
        assert_eq!(m.focus, ModalFocus::Launch);
        assert!(m.launch_now);
        assert!(!m.toggle(ModalFocus::Create));
        assert_eq!(m.focus, ModalFocus::Launch);
    }

    #[test]
    fn limites_de_caracteres_en_titulo_y_descripcion() {
        let mut m = TaskModal::new();
        assert!(m.insert(&"a".repeat(MAX_TASK_TITLE_CHARS + 50)));
        assert_eq!(m.title.text().chars().count(), MAX_TASK_TITLE_CHARS);

        m.focus = ModalFocus::Description;
        assert!(m.insert(&"b".repeat(MAX_DESCRIPTION_CHARS + 50)));
        assert_eq!(m.description.text().chars().count(), MAX_DESCRIPTION_CHARS);
    }

    #[test]
    fn proyecto_destino_de_nueva_tarea_segun_vista_global_y_seleccion() {
        use std::path::PathBuf;

        let mut session = Session::new();
        assert_eq!(target_workspace_for_new_task(&session, None), None);

        session.add_workspace(PathBuf::from("/tmp/a"));
        session.add_workspace(PathBuf::from("/tmp/b"));
        let ws_a = session.workspaces[0].id;
        let ws_b = session.workspaces[1].id;
        let t_b = session
            .add_task_to(ws_b, "En B".into(), String::new(), 10)
            .unwrap();
        session.activate_workspace(0);

        assert_eq!(
            target_workspace_for_new_task(&session, Some(t_b)),
            Some(ws_a)
        );

        assert!(session.toggle_dashboard());
        assert_eq!(
            target_workspace_for_new_task(&session, Some(t_b)),
            Some(ws_b)
        );
        assert_eq!(target_workspace_for_new_task(&session, None), Some(ws_a));
        assert_eq!(
            target_workspace_for_new_task(&session, Some(TaskId(999))),
            Some(ws_a)
        );
    }

    fn sample_profiles(n: usize) -> Vec<ProfileOption> {
        let all = [
            ProfileOption {
                name: DEFAULT_PROFILE.into(),
                label: "Predeterminado".into(),
                detail: "Claude · opus".into(),
            },
            ProfileOption {
                name: "rapido".into(),
                label: "rapido".into(),
                detail: "Codex · o4-mini · low".into(),
            },
            ProfileOption {
                name: "revision".into(),
                label: "revision".into(),
                detail: "Claude · sonnet".into(),
            },
        ];
        all.into_iter().take(n).collect()
    }

    #[test]
    fn foco_salta_perfil_con_cero_o_un_perfil_y_pasa_con_dos() {
        for count in [0, 1] {
            let mut m = TaskModal::new();
            m.profiles = sample_profiles(count);
            assert!(!m.shows_profile());

            let forward = [
                ModalFocus::Description,
                ModalFocus::Worktree,
                ModalFocus::Launch,
                ModalFocus::Create,
                ModalFocus::Cancel,
                ModalFocus::Kind,
                ModalFocus::Title,
            ];
            for expected in forward {
                assert_eq!(key(&mut m, 0, "tab", None), ModalOutcome::Moved);
                assert_eq!(m.focus, expected);
            }

            let backward = [
                ModalFocus::Kind,
                ModalFocus::Cancel,
                ModalFocus::Create,
                ModalFocus::Launch,
                ModalFocus::Worktree,
                ModalFocus::Description,
                ModalFocus::Title,
            ];
            for expected in backward {
                assert_eq!(key(&mut m, MOD_SHIFT, "tab", None), ModalOutcome::Moved);
                assert_eq!(m.focus, expected);
            }
        }

        let mut m = TaskModal::new();
        m.profiles = sample_profiles(2);
        assert!(m.shows_profile());

        let forward = [
            ModalFocus::Description,
            ModalFocus::Worktree,
            ModalFocus::Profile,
            ModalFocus::Launch,
            ModalFocus::Create,
            ModalFocus::Cancel,
            ModalFocus::Kind,
            ModalFocus::Title,
        ];
        for expected in forward {
            assert_eq!(key(&mut m, 0, "tab", None), ModalOutcome::Moved);
            assert_eq!(m.focus, expected);
        }

        let backward = [
            ModalFocus::Kind,
            ModalFocus::Cancel,
            ModalFocus::Create,
            ModalFocus::Launch,
            ModalFocus::Profile,
            ModalFocus::Worktree,
            ModalFocus::Description,
            ModalFocus::Title,
        ];
        for expected in backward {
            assert_eq!(key(&mut m, MOD_SHIFT, "tab", None), ModalOutcome::Moved);
            assert_eq!(m.focus, expected);
        }
    }

    #[test]
    fn flechas_espacio_y_enter_en_perfil_dan_la_vuelta() {
        let mut m = TaskModal::new();
        m.profiles = sample_profiles(3);
        m.focus = ModalFocus::Profile;
        assert_eq!(m.profile, 0);

        assert_eq!(key(&mut m, 0, "left", None), ModalOutcome::Changed);
        assert_eq!(m.profile, 2);

        assert_eq!(key(&mut m, 0, "right", None), ModalOutcome::Changed);
        assert_eq!(m.profile, 0);

        assert_eq!(key(&mut m, 0, "space", Some(" ")), ModalOutcome::Changed);
        assert_eq!(m.profile, 1);

        assert_eq!(key(&mut m, 0, "enter", None), ModalOutcome::Changed);
        assert_eq!(m.profile, 2);

        assert_eq!(key(&mut m, 0, "right", None), ModalOutcome::Changed);
        assert_eq!(m.profile, 0);

        assert_eq!(key(&mut m, 0, "a", Some("a")), ModalOutcome::Unchanged);
        assert!(!m.insert("x"));
        assert!(!m.select_all());
        assert_eq!(m.copy_text(), None);
    }

    #[test]
    fn submit_devuelve_none_con_perfil_del_rol_y_some_con_otro() {
        let mut m = TaskModal::new();
        m.insert("Tarea");
        m.profiles = sample_profiles(2);
        m.role_profile = 1;
        m.profile = 1;

        assert_eq!(
            m.try_submit(),
            ModalOutcome::Submit {
                title: "Tarea".into(),
                description: String::new(),
                use_worktree: true,
                launch_now: false,
                profile: None,
                kind: Some(TaskKind::Idea),
            }
        );

        assert!(m.step_profile(1));
        assert_eq!(m.profile, 0);
        assert_eq!(
            m.try_submit(),
            ModalOutcome::Submit {
                title: "Tarea".into(),
                description: String::new(),
                use_worktree: true,
                launch_now: false,
                profile: Some(DEFAULT_PROFILE.into()),
                kind: Some(TaskKind::Idea),
            }
        );

        m.role_profile = 0;
        m.profile = 1;
        assert_eq!(
            m.try_submit(),
            ModalOutcome::Submit {
                title: "Tarea".into(),
                description: String::new(),
                use_worktree: true,
                launch_now: false,
                profile: Some("rapido".into()),
                kind: Some(TaskKind::Idea),
            }
        );
    }

    #[test]
    fn profile_options_por_defecto_con_dos_perfiles_y_con_rol_task() {
        let specs = hw_term::agents::Registry::bundled().launch_specs();

        let default_cfg = Config::default();
        let (opts, idx) = profile_options(&default_cfg, &specs);
        assert_eq!(idx, 0);
        assert_eq!(
            opts,
            vec![ProfileOption {
                name: DEFAULT_PROFILE.into(),
                label: "Predeterminado".into(),
                detail: "Claude · opus".into(),
            }]
        );

        let two_cfg = Config::parse(
            r#"
[profiles.rapido]
agent = "codex"
model = "o4-mini"
effort = "low"
"#,
        )
        .unwrap();
        let (opts, idx) = profile_options(&two_cfg, &specs);
        assert_eq!(idx, 0);
        assert_eq!(
            opts,
            vec![
                ProfileOption {
                    name: DEFAULT_PROFILE.into(),
                    label: "Predeterminado".into(),
                    detail: "Claude · opus".into(),
                },
                ProfileOption {
                    name: "rapido".into(),
                    label: "rapido".into(),
                    detail: "Codex · o4-mini · low".into(),
                },
            ]
        );

        let role_cfg = Config::parse(
            r#"
[profiles.rapido]
agent = "codex"
model = "o4-mini"
effort = "low"

[roles]
task = "rapido"
"#,
        )
        .unwrap();
        let (opts, idx) = profile_options(&role_cfg, &specs);
        assert_eq!(idx, 1);
        assert_eq!(opts[idx].name, "rapido");
        assert_eq!(opts[idx].label, "rapido");
        assert_eq!(opts[idx].detail, "Codex · o4-mini · low");
    }

    #[test]
    fn for_edit_conserva_descripcion_larga_y_abre_sin_seleccion() {
        let long_desc = "x".repeat(15_000);
        let mut task = Task::new(TaskId(42), "Titulo".into(), long_desc.clone(), 100);
        task.use_worktree = false;

        let mut m = TaskModal::for_edit(&task, WorkspaceId(7), sample_profiles(2), 0);
        assert_eq!(m.edit, Some(TaskId(42)));
        assert_eq!(m.workspace, Some(WorkspaceId(7)));
        assert_eq!(m.focus, ModalFocus::Title);
        assert!(!m.use_worktree);
        assert!(!m.launch_now);
        assert_eq!(m.title.text(), "Titulo");
        assert!(!m.title.is_all_selected());
        assert_eq!(m.description.text().chars().count(), 15_000);
        assert!(!m.description.is_all_selected());

        assert!(m.insert("!"));
        assert_eq!(m.title.text(), "Titulo!");

        m.focus = ModalFocus::Description;
        assert!(m.insert("!"));
        assert_eq!(m.description.text(), format!("{long_desc}!"));
        assert_eq!(m.description.text().chars().count(), 15_001);
    }

    #[test]
    fn for_edit_conserva_o_cambia_el_perfil_segun_si_se_toca() {
        let profiles = sample_profiles(3);
        let ws = WorkspaceId(1);

        let sin_perfil = Task::new(TaskId(1), "Sin perfil".into(), String::new(), 10);
        let mut m = TaskModal::for_edit(&sin_perfil, ws, profiles.clone(), 0);
        assert_eq!(m.profile, 0);
        assert_eq!(m.initial_profile, 0);
        assert_eq!(m.stored_profile, None);
        assert_eq!(
            m.try_submit(),
            ModalOutcome::Submit {
                title: "Sin perfil".into(),
                description: String::new(),
                use_worktree: true,
                launch_now: false,
                profile: None,
                kind: None,
            }
        );

        let mut con_rapido = Task::new(TaskId(2), "Rapida".into(), String::new(), 10);
        con_rapido.profile = Some("rapido".into());
        let mut m = TaskModal::for_edit(&con_rapido, ws, profiles.clone(), 0);
        assert_eq!(m.profile, 1);
        assert_eq!(m.initial_profile, 1);
        assert_eq!(
            m.try_submit(),
            ModalOutcome::Submit {
                title: "Rapida".into(),
                description: String::new(),
                use_worktree: true,
                launch_now: false,
                profile: Some("rapido".into()),
                kind: None,
            }
        );

        let mut con_borrado = Task::new(TaskId(3), "Borrado".into(), String::new(), 10);
        con_borrado.profile = Some("inexistente".into());
        let mut m = TaskModal::for_edit(&con_borrado, ws, profiles.clone(), 2);
        assert_eq!(m.profile, 2);
        assert_eq!(m.initial_profile, 2);
        assert_eq!(m.stored_profile.as_deref(), Some("inexistente"));
        assert_eq!(
            m.try_submit(),
            ModalOutcome::Submit {
                title: "Borrado".into(),
                description: String::new(),
                use_worktree: true,
                launch_now: false,
                profile: Some("inexistente".into()),
                kind: None,
            }
        );

        let mut m = TaskModal::for_edit(&con_rapido, ws, profiles, 0);
        assert!(m.step_profile(-1));
        assert_eq!(m.profile, 0);
        assert_eq!(
            m.try_submit(),
            ModalOutcome::Submit {
                title: "Rapida".into(),
                description: String::new(),
                use_worktree: true,
                launch_now: false,
                profile: None,
                kind: None,
            }
        );
    }

    #[test]
    fn can_edit_task_solo_permite_pendientes_sin_worktree_ni_operacion() {
        use std::path::PathBuf;

        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        assert!(can_edit_task(&pending, false));
        assert!(!can_edit_task(&pending, true));

        let mut with_wt = Task::new(TaskId(2), "Con wt".into(), String::new(), 10);
        with_wt.worktree = Some(PathBuf::from("/tmp/wt"));
        assert!(!can_edit_task(&with_wt, false));

        for status in [TaskStatus::Active, TaskStatus::WithPr, TaskStatus::Closed] {
            let mut t = Task::new(TaskId(3), "No pendiente".into(), String::new(), 10);
            t.status = status;
            assert!(!can_edit_task(&t, false));
        }
    }

    #[test]
    fn apply_edit_solo_cambia_los_cinco_campos_editables() {
        let mut task = Task::new(TaskId(9), "Viejo".into(), "Desc vieja".into(), 12345);
        task.link = Some("https://example.com/1".into());
        task.by_agent = true;

        apply_edit(
            &mut task,
            "Nuevo".into(),
            "Desc nueva".into(),
            None,
            false,
            Some("rapido".into()),
            Some(TaskKind::Fix),
        );

        assert_eq!(task.title, "Nuevo");
        assert_eq!(task.kind, Some(TaskKind::Fix));
        assert_eq!(task.description, "Desc nueva");
        assert!(!task.use_worktree);
        assert_eq!(task.profile.as_deref(), Some("rapido"));
        assert_eq!(task.id, TaskId(9));
        assert_eq!(task.created, 12345);
        assert_eq!(task.link.as_deref(), Some("https://example.com/1"));
        assert!(task.by_agent);
        assert_eq!(task.status, TaskStatus::Pending);
        assert_eq!(task.original, None);
    }

    fn propuesta(what: &str, created: u64) -> Option<Proposal> {
        Some(Proposal::new(what, "en a.rs", &[], created).unwrap())
    }

    fn guardar(m: &mut TaskModal, task: &mut Task) {
        let ModalOutcome::Submit {
            title,
            description,
            use_worktree,
            profile,
            kind,
            ..
        } = m.try_submit()
        else {
            panic!("el modal debe guardar");
        };
        apply_edit(
            task,
            title,
            description,
            m.adjusting,
            use_worktree,
            profile,
            kind,
        );
    }

    #[test]
    fn ajustar_la_propuesta_conserva_el_original_y_la_quita() {
        let mut task = Task::new(TaskId(1), "t".into(), "lo de antes".into(), 1);
        task.proposal = propuesta("Agregar X", 7);
        let mut m = TaskModal::for_edit(&task, WorkspaceId(1), Vec::new(), 0);
        assert_eq!(m.adjusting, Some(7));
        assert_eq!(m.description.text(), "Agregar X\n\nCómo:\nen a.rs");
        guardar(&mut m, &mut task);
        assert_eq!(task.description, "Agregar X\n\nCómo:\nen a.rs");
        assert_eq!(task.original.as_deref(), Some("lo de antes"));
        assert_eq!(task.proposal, None);
    }

    #[test]
    fn ajustar_empieza_al_inicio_de_la_descripcion_y_editar_en_el_titulo() {
        let mut task = Task::new(TaskId(1), "t".into(), "uno\ndos".into(), 1);
        let m = TaskModal::for_edit(&task, WorkspaceId(1), Vec::new(), 0);
        assert_eq!(m.focus, ModalFocus::Title);
        assert_eq!(m.description.cursor(), "uno\ndos".len());

        task.proposal = propuesta("Agregar X", 7);
        let mut m = TaskModal::for_edit(&task, WorkspaceId(1), Vec::new(), 0);
        assert_eq!(m.focus, ModalFocus::Description);
        assert_eq!(m.description.cursor(), 0);
        assert!(!m.description.is_all_selected());
        m.description.insert("Ya: ");
        assert_eq!(m.description.text(), "Ya: Agregar X\n\nCómo:\nen a.rs");
    }

    #[test]
    fn ajustar_no_quita_una_propuesta_mas_nueva_y_editar_no_la_toca() {
        let mut task = Task::new(TaskId(1), "t".into(), "lo de antes".into(), 1);
        task.proposal = propuesta("Agregar X", 7);
        let mut m = TaskModal::for_edit(&task, WorkspaceId(1), Vec::new(), 0);
        task.proposal = propuesta("Agregar Y", 8);
        guardar(&mut m, &mut task);
        assert_eq!(task.description, "Agregar X\n\nCómo:\nen a.rs");
        assert_eq!(task.proposal, propuesta("Agregar Y", 8));

        let mut task = Task::new(TaskId(2), "t".into(), "lo de antes".into(), 1);
        let mut m = TaskModal::for_edit(&task, WorkspaceId(1), Vec::new(), 0);
        assert_eq!(m.adjusting, None);
        assert_eq!(m.description.text(), "lo de antes");
        task.proposal = propuesta("Agregar X", 7);
        guardar(&mut m, &mut task);
        assert_eq!(task.proposal, propuesta("Agregar X", 7));
        assert_eq!(task.original, None);
    }

    fn sample_projects(n: usize) -> Vec<ProjectOption> {
        let all = [
            ProjectOption {
                id: WorkspaceId(1),
                name: "alfa".into(),
            },
            ProjectOption {
                id: WorkspaceId(2),
                name: "beta".into(),
            },
            ProjectOption {
                id: WorkspaceId(3),
                name: "gamma".into(),
            },
        ];
        all.into_iter().take(n).collect()
    }

    #[test]
    fn ciclo_de_foco_con_y_sin_proyectos_y_perfiles() {
        let cases: &[(usize, usize, &[ModalFocus])] = &[
            (
                0,
                0,
                &[
                    ModalFocus::Description,
                    ModalFocus::Worktree,
                    ModalFocus::Launch,
                    ModalFocus::Create,
                    ModalFocus::Cancel,
                    ModalFocus::Kind,
                    ModalFocus::Title,
                ],
            ),
            (
                2,
                0,
                &[
                    ModalFocus::Description,
                    ModalFocus::Worktree,
                    ModalFocus::Launch,
                    ModalFocus::Create,
                    ModalFocus::Cancel,
                    ModalFocus::Project,
                    ModalFocus::Kind,
                    ModalFocus::Title,
                ],
            ),
            (
                1,
                2,
                &[
                    ModalFocus::Description,
                    ModalFocus::Worktree,
                    ModalFocus::Profile,
                    ModalFocus::Launch,
                    ModalFocus::Create,
                    ModalFocus::Cancel,
                    ModalFocus::Kind,
                    ModalFocus::Title,
                ],
            ),
            (
                2,
                2,
                &[
                    ModalFocus::Description,
                    ModalFocus::Worktree,
                    ModalFocus::Profile,
                    ModalFocus::Launch,
                    ModalFocus::Create,
                    ModalFocus::Cancel,
                    ModalFocus::Project,
                    ModalFocus::Kind,
                    ModalFocus::Title,
                ],
            ),
        ];

        for &(project_count, profile_count, forward) in cases {
            let mut m = TaskModal::new();
            m.projects = sample_projects(project_count);
            m.profiles = sample_profiles(profile_count);
            assert_eq!(m.shows_projects(), project_count >= 2);
            assert_eq!(m.shows_profile(), profile_count >= 2);
            assert_eq!(m.focus, ModalFocus::Title);

            for &expected in forward {
                assert_eq!(key(&mut m, 0, "tab", None), ModalOutcome::Moved);
                assert_eq!(m.focus, expected);
            }

            let mut backward: Vec<ModalFocus> =
                forward[..forward.len() - 1].iter().copied().rev().collect();
            backward.push(ModalFocus::Title);
            for expected in backward {
                assert_eq!(key(&mut m, MOD_SHIFT, "tab", None), ModalOutcome::Moved);
                assert_eq!(m.focus, expected);
            }
        }
    }

    #[test]
    fn step_project_avanza_retrocede_da_la_vuelta_y_respeta_limites() {
        let mut m = TaskModal::new();
        m.projects = sample_projects(3);
        m.workspace = Some(WorkspaceId(1));

        assert!(!m.step_project(0));
        assert_eq!(m.workspace, Some(WorkspaceId(1)));
        assert_eq!(m.focus, ModalFocus::Title);

        assert!(m.step_project(1));
        assert_eq!(m.workspace, Some(WorkspaceId(2)));
        assert_eq!(m.focus, ModalFocus::Project);

        assert!(m.step_project(1));
        assert_eq!(m.workspace, Some(WorkspaceId(3)));

        assert!(m.step_project(1));
        assert_eq!(m.workspace, Some(WorkspaceId(1)));

        assert!(m.step_project(-1));
        assert_eq!(m.workspace, Some(WorkspaceId(3)));

        assert_eq!(key(&mut m, 0, "right", None), ModalOutcome::Changed);
        assert_eq!(m.workspace, Some(WorkspaceId(1)));
        assert_eq!(key(&mut m, 0, "space", Some(" ")), ModalOutcome::Changed);
        assert_eq!(m.workspace, Some(WorkspaceId(2)));
        assert_eq!(key(&mut m, 0, "enter", None), ModalOutcome::Changed);
        assert_eq!(m.workspace, Some(WorkspaceId(3)));
        assert_eq!(key(&mut m, 0, "left", None), ModalOutcome::Changed);
        assert_eq!(m.workspace, Some(WorkspaceId(2)));

        let mut uno = TaskModal::new();
        uno.projects = sample_projects(1);
        uno.workspace = Some(WorkspaceId(1));
        assert!(!uno.shows_projects());
        assert!(!uno.step_project(1));
        assert_eq!(uno.workspace, Some(WorkspaceId(1)));
        assert_eq!(uno.focus, ModalFocus::Title);

        let task = Task::new(TaskId(1), "Editar".into(), String::new(), 10);
        let mut edit = TaskModal::for_edit(&task, WorkspaceId(1), sample_profiles(2), 0);
        edit.projects = sample_projects(3);
        assert!(!edit.shows_projects());
        assert!(!edit.step_project(1));
        assert_eq!(edit.workspace, Some(WorkspaceId(1)));
        assert_eq!(edit.focus, ModalFocus::Title);

        let mut fuera = TaskModal::new();
        fuera.projects = sample_projects(3);
        fuera.workspace = Some(WorkspaceId(99));
        assert!(fuera.step_project(1));
        assert_eq!(fuera.workspace, Some(WorkspaceId(2)));

        fuera.workspace = Some(WorkspaceId(99));
        assert!(fuera.step_project(-1));
        assert_eq!(fuera.workspace, Some(WorkspaceId(3)));
    }

    #[test]
    fn escribir_con_foco_en_proyecto_no_cambia_ningun_texto() {
        let mut m = TaskModal::new();
        m.projects = sample_projects(2);
        m.workspace = Some(WorkspaceId(1));
        assert!(m.insert("Titulo"));
        m.focus = ModalFocus::Description;
        assert!(m.insert("Descripcion"));

        m.focus = ModalFocus::Project;
        assert!(!m.insert("ignorado"));
        assert_eq!(key(&mut m, 0, "a", Some("a")), ModalOutcome::Unchanged);
        assert!(!m.select_all());
        assert_eq!(m.copy_text(), None);
        assert_eq!(key(&mut m, MOD_CMD, "x", None), ModalOutcome::Unchanged);
        assert_eq!(m.title.text(), "Titulo");
        assert_eq!(m.description.text(), "Descripcion");
        assert_eq!(m.workspace, Some(WorkspaceId(1)));
    }

    #[test]
    fn step_kind_recorre_los_tipos_en_circulo() {
        let mut m = TaskModal::new();
        assert_eq!(m.kind, Some(TaskKind::Idea));
        assert!(!m.allows_no_kind);
        assert!(!m.step_kind(0));
        assert_eq!(m.focus, ModalFocus::Title);

        for expected in [TaskKind::Feature, TaskKind::Fix, TaskKind::Idea] {
            assert!(m.step_kind(1));
            assert_eq!(m.kind, Some(expected));
            assert_eq!(m.focus, ModalFocus::Kind);
        }
        assert!(m.step_kind(-1));
        assert_eq!(m.kind, Some(TaskKind::Fix));

        for (k, expected) in [
            ("right", TaskKind::Idea),
            ("space", TaskKind::Feature),
            ("enter", TaskKind::Fix),
            ("left", TaskKind::Feature),
        ] {
            assert_eq!(key(&mut m, 0, k, None), ModalOutcome::Changed);
            assert_eq!(m.kind, Some(expected));
        }
    }

    #[test]
    fn step_kind_incluye_sin_tipo_solo_en_tareas_que_no_lo_tienen() {
        let mut task = Task::new(TaskId(1), "Vieja".into(), String::new(), 10);
        let mut m = TaskModal::for_edit(&task, WorkspaceId(1), Vec::new(), 0);
        assert!(m.allows_no_kind);
        assert_eq!(m.kind, None);
        for expected in [
            Some(TaskKind::Idea),
            Some(TaskKind::Feature),
            Some(TaskKind::Fix),
            None,
        ] {
            assert!(m.step_kind(1));
            assert_eq!(m.kind, expected);
        }
        assert!(m.step_kind(-1));
        assert_eq!(m.kind, Some(TaskKind::Fix));

        task.kind = Some(TaskKind::Fix);
        let mut m = TaskModal::for_edit(&task, WorkspaceId(1), Vec::new(), 0);
        assert!(!m.allows_no_kind);
        assert!(m.step_kind(1));
        assert_eq!(m.kind, Some(TaskKind::Idea));
    }

    #[test]
    fn editar_conserva_o_cambia_el_tipo() {
        let submitted_kind = |m: &mut TaskModal| match m.try_submit() {
            ModalOutcome::Submit { kind, .. } => kind,
            other => panic!("{other:?}"),
        };
        let mut task = Task::new(TaskId(1), "Vieja".into(), String::new(), 10);
        let mut m = TaskModal::for_edit(&task, WorkspaceId(1), Vec::new(), 0);
        assert_eq!(submitted_kind(&mut m), None);

        task.kind = Some(TaskKind::Feature);
        let mut m = TaskModal::for_edit(&task, WorkspaceId(1), Vec::new(), 0);
        assert_eq!(submitted_kind(&mut m), Some(TaskKind::Feature));
        assert!(m.step_kind(1));
        assert_eq!(submitted_kind(&mut m), Some(TaskKind::Fix));
    }

    #[test]
    fn kind_label_nombra_cada_tipo_y_la_falta_de_tipo() {
        assert_eq!(kind_label(None), "Sin tipo");
        assert_eq!(kind_label(Some(TaskKind::Idea)), "Idea");
        assert_eq!(kind_label(Some(TaskKind::Fix)), "Fix");
    }

    #[test]
    fn created_toast_corta_por_caracteres_y_maneja_utf8() {
        assert_eq!(
            created_toast("alfa", "Arreglar bug"),
            "Tarea creada en alfa: Arreglar bug"
        );

        let sesenta = "a".repeat(60);
        assert_eq!(
            created_toast("alfa", &sesenta),
            format!("Tarea creada en alfa: {sesenta}")
        );

        let sesenta_y_uno = "a".repeat(61);
        assert_eq!(
            created_toast("alfa", &sesenta_y_uno),
            format!("Tarea creada en alfa: {}…", "a".repeat(59))
        );

        let utf8 = "ñ🚀".repeat(35);
        let esperado = format!("{}ñ…", "ñ🚀".repeat(29));
        assert_eq!(esperado.chars().count(), 60);
        assert_eq!(
            created_toast("beta", &utf8),
            format!("Tarea creada en beta: {esperado}")
        );
    }

    #[test]
    fn tarea_de_lo_que_falta_entra_en_los_limites_del_modal() {
        let diagnosis = hw_core::recipe::Diagnosis {
            ecosystems: vec!["Rust".to_string(), "Node".to_string(), "Python".to_string()],
            checks: Vec::new(),
        };
        let task = missing_task(&diagnosis).unwrap();
        assert!(task.title.chars().count() <= MAX_TASK_TITLE_CHARS);
        assert!(task.description.chars().count() <= MAX_DESCRIPTION_CHARS);
        assert_eq!(
            LineEdit::new(&task.title, MAX_TASK_TITLE_CHARS).text(),
            task.title
        );
        assert_eq!(
            TextArea::new(&task.description, MAX_DESCRIPTION_CHARS).text(),
            task.description
        );
    }
}
