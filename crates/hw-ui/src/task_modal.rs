use std::cell::RefCell;
use std::time::{SystemTime, UNIX_EPOCH};

use hw_core::config::Config;
use hw_core::{DEFAULT_PROFILE, LaunchSpecs, Session, TaskId, WorkspaceId};
use hw_render::FontStyle;
use winit::event_loop::ActiveEventLoop;

use crate::keys::{Action, MOD_ALT, MOD_CMD, MOD_CTRL, MOD_SHIFT};
use crate::line_edit::{EditKey, EditOutcome, LineEdit};
use crate::task_launch::resolve_profile;
use crate::text_area::{AreaKey, AreaOutcome, TextArea};
use crate::{App, macos};

pub(crate) const MAX_TASK_TITLE_CHARS: usize = 200;
pub(crate) const MAX_TASK_DESCRIPTION_CHARS: usize = 4000;
pub(crate) const DEFAULT_DESCRIPTION_WIDTH: f32 = 440.0;
pub(crate) const EMPTY_TITLE_TOAST: &str = "La tarea necesita un título";

pub(crate) const TASK_MODAL_KEYS: &[(&str, &str)] = &[
    ("Tab  ⇧Tab", "Cambiar de campo"),
    ("↩", "Crear la tarea desde el título o la descripción"),
    ("⇧↩", "Salto de línea en la descripción"),
    ("⌘↩", "Crear la tarea desde cualquier campo"),
    ("↩  Espacio", "Alternar el interruptor con foco"),
    ("←  →", "Cambiar el perfil con foco"),
    (
        "↩  Espacio",
        "Activar Crear o Cancelar (con foco en el botón)",
    ),
    ("Esc", "Cancelar"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileOption {
    pub name: String,
    pub label: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalFocus {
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
            Self::Title => Self::Description,
            Self::Description => Self::Worktree,
            Self::Worktree => Self::Profile,
            Self::Profile => Self::Launch,
            Self::Launch => Self::Create,
            Self::Create => Self::Cancel,
            Self::Cancel => Self::Title,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Title => Self::Cancel,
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
    },
    EmptyTitle,
    Cancel,
    Cut(String),
}

#[derive(Debug, Clone)]
pub struct TaskModal {
    pub workspace: Option<WorkspaceId>,
    pub title: LineEdit,
    pub description: TextArea,
    pub use_worktree: bool,
    pub launch_now: bool,
    pub profiles: Vec<ProfileOption>,
    pub profile: usize,
    pub role_profile: usize,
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
            title: LineEdit::new("", MAX_TASK_TITLE_CHARS),
            description: TextArea::new("", MAX_TASK_DESCRIPTION_CHARS),
            use_worktree: true,
            launch_now: false,
            profiles: Vec::new(),
            profile: 0,
            role_profile: 0,
            focus: ModalFocus::Title,
            description_width: DEFAULT_DESCRIPTION_WIDTH,
            description_scroll: 0,
        }
    }

    pub fn focus_accepts_text(&self) -> bool {
        matches!(self.focus, ModalFocus::Title | ModalFocus::Description)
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
        if next == ModalFocus::Profile && !self.shows_profile() {
            next = if back { next.prev() } else { next.next() };
        }
        self.focus = next;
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
            ModalFocus::Worktree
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
            ModalFocus::Worktree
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
            ModalFocus::Worktree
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
        let profile = if self.profile == self.role_profile {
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

impl App {
    pub(crate) fn open_task_modal(&mut self) {
        let Some(workspace) =
            target_workspace_for_new_task(&self.session, self.selected_visible_task())
        else {
            return;
        };
        self.task_list.cancel_delete();
        self.press = None;
        self.link_hover = None;
        self.preedit = None;
        self.nav = None;
        self.shortcuts = None;
        let (profiles, role_profile) = profile_options(&self.config, &self.launch_specs);
        self.task_modal = Some(TaskModal {
            workspace: Some(workspace),
            use_worktree: self.config.tasks.worktree,
            profiles,
            profile: role_profile,
            role_profile,
            ..TaskModal::new()
        });
        self.needs_redraw = true;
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
            } => {
                self.preedit = None;
                let workspace = self.task_modal.take().and_then(|m| m.workspace);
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
                    }
                    self.task_list.set_show_finished(false);
                    self.task_list.select(Some(id));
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
            ModalFocus::Title,
        ];
        for expected in forward {
            assert_eq!(key(&mut m, 0, "tab", None), ModalOutcome::Moved);
            assert_eq!(m.focus, expected);
        }

        let backward = [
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
        assert!(m.insert(&"b".repeat(MAX_TASK_DESCRIPTION_CHARS + 50)));
        assert_eq!(
            m.description.text().chars().count(),
            MAX_TASK_DESCRIPTION_CHARS
        );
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
                ModalFocus::Title,
            ];
            for expected in forward {
                assert_eq!(key(&mut m, 0, "tab", None), ModalOutcome::Moved);
                assert_eq!(m.focus, expected);
            }

            let backward = [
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
            ModalFocus::Title,
        ];
        for expected in forward {
            assert_eq!(key(&mut m, 0, "tab", None), ModalOutcome::Moved);
            assert_eq!(m.focus, expected);
        }

        let backward = [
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
}
