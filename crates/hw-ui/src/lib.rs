//! UI de Heavyweight: ventana nativa (winit/AppKit), layout, input y render.
//!
//! Modelo de energía: `ControlFlow::Wait` siempre que no haya animaciones;
//! solo se dibuja cuando hay daño (salida de un PTY visible, input, resize).

mod actions;
mod app;
mod ci;
mod ci_view;
mod close_guard;
mod conversations;
mod editor;
mod files;
mod find;
mod find_bar;
#[allow(dead_code)]
mod git_states;
mod ipc;
mod keyboard;
mod keys;
mod line_diff;
mod line_edit;
mod links;
mod macos;
mod menu;
mod mouse;
mod nav;
mod note_editor;
mod note_send;
mod palette;
mod panes;
mod picker;
mod places;
mod png;
mod pr_merge;
mod pr_status;
mod projects;
mod refine;
mod review;
mod review_rows;
mod reviewer;
mod reviewer_view;
mod search;
mod session_io;
mod settings;
mod shortcuts;
mod stats;
mod tab_edit;
mod task_close;
mod task_ipc;
mod task_launch;
mod task_list;
mod task_modal;
mod term_view;
#[allow(dead_code)]
mod text_area;
mod tree;
mod update;
mod verify;
mod verify_gate;
mod verify_view;
mod view;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

use alacritty_terminal::event::WindowSize;
use hw_core::config::{Config, OptionAsAlt};
use hw_core::theme::Theme;
use hw_core::{AgentState, AgentStatus, LaunchSpecs, PaneId, ReviewTarget, Session, TaskId, paths};
use hw_render::Renderer;
use hw_term::agents::Registry;
use hw_term::palette::Palette;
use hw_term::{PaneHandle, Reactor};
use rustc_hash::FxHashMap;
use winit::event_loop::{EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::platform::macos::{EventLoopBuilderExtMacOS, OptionAsAlt as WOptionAsAlt};
use winit::window::Window;

pub use crate::find::REGEX_TOO_COMPLEX;

use crate::close_guard::CloseGuard;
use crate::editor::EditorOps;
use crate::files::RecentFiles;
use crate::find_bar::{FindBar, FindMemory};
use crate::git_states::GitStates;
use crate::keyboard::PendingInput;
use crate::keys::{AgentKeys, Keymap};
use crate::mouse::{LinkHover, Press};
use crate::nav::NavMode;
use crate::note_editor::NoteEditor;
use crate::picker::Picker;
use crate::places::Places;
use crate::pr_merge::MergeOps;
use crate::pr_status::PrStates;
use crate::projects::{Projects, startup_notice};
use crate::review::{ReviewState, SeenFiles};
use crate::reviewer::ReviewerOps;
use crate::search::{SearchMemory, SearchScreen};
use crate::session_io::mtime;
use crate::settings::{Section, SettingsModal};
use crate::shortcuts::ShortcutsPanel;
use crate::stats::{InputProbe, UiStats};
use crate::tab_edit::TabEdit;
use crate::task_close::{CloseOps, PrOps};
use crate::task_ipc::TaskWaiter;
use crate::task_launch::Launches;
use crate::task_list::TaskListState;
use crate::task_modal::TaskModal;
use crate::tree::{TreeMemory, TreeScreen};
use crate::verify::VerifyOps;
use crate::verify_gate::Gate;
use crate::view::{Hit, HitBox};

#[derive(Debug)]
pub enum UserEvent {
    Reactor,
    Menu(muda::MenuId),
    QuitConfirm(bool),
    UpdateInstallConfirm(macos::UpdateDialogChoice),
    /// El usuario cerró el aviso de que el reactor se detuvo.
    FatalAck,
    /// Las pantallas se apagaron (`true`) o se encendieron (`false`).
    ScreensAsleep(bool),
    /// Carpetas recibidas del servicio de Finder "Abrir en Heavyweight".
    OpenFolders(Vec<PathBuf>),
}

pub struct AgentUi {
    pub kind: String,
    pub state: AgentState,
    pub reported: bool,
    pub since: Instant,
    pub unseen: bool,
    pub worked: bool,
    pub subagents: HashSet<String>,
}

impl AgentUi {
    pub fn status(&self) -> AgentStatus {
        if self.unseen {
            return AgentStatus::DoneUnseen;
        }
        match self.state {
            AgentState::Working => AgentStatus::Working,
            AgentState::Blocked => AgentStatus::Blocked,
            AgentState::Idle => AgentStatus::Idle,
        }
    }
}

pub struct PaneUi {
    pub handle: PaneHandle,
    pub title: Option<String>,
    pub agent: Option<AgentUi>,
    pub size: WindowSize,
    pub cache: term_view::PaneCache,
    pub dirty: bool,
    pub draft: bool,
    scroll_acc: f32,
    /// Límite de la historia con que se lanzó (`config.scrollback` de ese
    /// momento), para `find::content_shift`.
    pub scrollback: usize,
}

pub struct Toast {
    pub msg: String,
    pub until: Instant,
    pub accent: Option<hw_core::theme::Color>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateStatus {
    pub state: String,
    pub current: String,
    pub latest: Option<String>,
    pub notes_url: Option<String>,
    pub message: Option<String>,
}

pub struct App {
    pub config: Config,
    pub theme: Theme,
    pub palette: Palette,
    keymap: Keymap,
    agent_keys: AgentKeys,
    launch_specs: LaunchSpecs,
    pub session: Session,
    pub panes: FxHashMap<PaneId, PaneUi>,
    reactor: Reactor,
    window: Option<Arc<Window>>,
    pub renderer: Option<Renderer>,
    menu: Option<menu::AppMenu>,
    pub scale: f32,
    pub size: (u32, u32),
    modifiers: ModifiersState,
    pub mouse: (f32, f32),
    pub hits: Vec<HitBox>,
    hover: Option<Hit>,
    press: Option<Press>,
    last_click: Option<(Instant, (f32, f32), u8)>,
    pub sidebar_anim: Option<(f32, Instant)>,
    pub window_focused: bool,
    occluded: bool,
    /// Pantallas apagadas: AppKit no marca la ventana como oculta, pero no se ve.
    screens_asleep: bool,
    /// Error con el que se detuvo el reactor; la app se cierra al verlo.
    reactor_error: Option<String>,
    /// Hipervínculo OSC 8 bajo el mouse con `⌘`, para mostrar su destino.
    pub link_hover: Option<LinkHover>,
    pub toast: Option<Toast>,
    close_guard: CloseGuard,
    event_proxy: EventLoopProxy<UserEvent>,
    confirming_quit: bool,
    confirming_update: bool,
    pending_restart_app: Option<PathBuf>,
    save_at: Option<Instant>,
    needs_redraw: bool,
    pub preedit: Option<String>,
    pub tab_edit: Option<TabEdit>,
    /// Barra de búsqueda (⌘F) abierta, ligada a un pane.
    pub find: Option<FindBar>,
    /// Consulta y modo regex de la última barra, para reabrirla igual.
    find_memory: FindMemory,
    /// Modal de configuración (⌘,) abierto.
    pub(crate) settings: Option<SettingsModal>,
    pub(crate) settings_section: Section,
    pub(crate) task_modal: Option<TaskModal>,
    pub(crate) note_editor: Option<NoteEditor>,
    pub(crate) picker: Option<Picker>,
    pub(crate) recent_files: RecentFiles,
    pub(crate) nav: Option<NavMode>,
    pub(crate) shortcuts: Option<ShortcutsPanel>,
    pub(crate) task_list: TaskListState,
    pub(crate) places: Places,
    pub(crate) next_cmd_id: u64,
    pub(crate) launches: Launches,
    pub(crate) pr_ops: PrOps,
    pub(crate) pr_states: PrStates,
    pub(crate) git_states: GitStates,
    pub(crate) editor: EditorOps,
    pub(crate) ci: ci::CiOps,
    pub(crate) projects: Projects,
    pub(crate) merge_ops: MergeOps,
    pub(crate) close_ops: CloseOps,
    pub(crate) verify: VerifyOps,
    pub(crate) verify_gate: Gate,
    pub(crate) reviewer: ReviewerOps,
    pub(crate) task_waiters: Vec<TaskWaiter>,
    pub(crate) review: Option<ReviewState>,
    pub(crate) review_seen: HashMap<ReviewTarget, SeenFiles>,
    pub(crate) files_tree: Option<TreeScreen>,
    pub(crate) tree_memory: HashMap<ReviewTarget, TreeMemory>,
    pub(crate) search: Option<SearchScreen>,
    pub(crate) search_memory: SearchMemory,
    pub(crate) notes_queue: Vec<TaskId>,
    pub(crate) notes_confirm: Option<(TaskId, PaneId)>,
    pub(crate) notes_unconfirmed: Vec<(TaskId, PaneId, Vec<u64>)>,
    last_ime_area: Option<(i32, i32, i32, i32)>,
    pub started: Instant,
    last_tick: Option<Instant>,
    config_mtime: Option<SystemTime>,
    badge: usize,
    font_size_base: f32,
    startup: Instant,
    first_frame_logged: bool,
    /// Entrada simulada por el IPC, en orden (ver `keyboard::PendingInput`).
    pending_input: Vec<PendingInput>,
    /// Carpetas recibidas antes de que exista la ventana (arranque en frío).
    pending_open: Vec<PathBuf>,
    project_refresh_at: Option<Instant>,
    stats: UiStats,
    input_probe: Option<InputProbe>,
    pub update_status: Option<UpdateStatus>,
    update_install_prev: Option<UpdateStatus>,
    update_check: Option<update::UpdateCheck>,
    last_auto_update_attempt: Option<std::time::SystemTime>,
    notified_update_version: Option<String>,
}

/// Punto de entrada de la UI.
/// `notice`, si viene, se muestra como toast al abrir la ventana (p. ej. el
/// aviso de la migración desde Vord).
pub fn run(
    config: Config,
    session: Session,
    open: Option<PathBuf>,
    notice: Option<String>,
) -> Result<(), String> {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_default_menu(false);
    let event_loop = builder.build().map_err(|e| e.to_string())?;
    let _services = macos::register_services_provider(event_loop.create_proxy());

    let mut theme = Theme::one_dark();
    theme.apply(&config.colors);
    let palette = Palette::from_theme(&theme);

    let waker_proxy = Mutex::new(event_loop.create_proxy());
    let waker = Box::new(move || {
        if let Ok(p) = waker_proxy.lock() {
            let _ = p.send_event(UserEvent::Reactor);
        }
    });
    let registry = Registry::load(&paths::agents_dir());
    let launch_specs = registry.launch_specs();
    let reactor = Reactor::start(waker, registry, palette.clone(), &paths::socket_path())
        .map_err(|e| format!("no se pudo iniciar el reactor: {e}"))?;

    let menu_proxy = Mutex::new(event_loop.create_proxy());
    muda::MenuEvent::set_event_handler(Some(move |e: muda::MenuEvent| {
        if let Ok(p) = menu_proxy.lock() {
            let _ = p.send_event(UserEvent::Menu(e.id));
        }
    }));

    let keymap = Keymap::new(&config.keys);
    let agent_keys = AgentKeys::new(&config.agent_keys);
    let mut session = session;
    if let Some(path) = open {
        session.open_folder(path);
    }
    ensure_startup_pane(&mut session);
    if !config.resume_agents {
        session.clear_resume();
    }
    let mut settled_reviews = false;
    let now = task_modal::unix_now();
    for ws in &mut session.workspaces {
        for task in &mut ws.tasks {
            settled_reviews |= task.settle_interrupted_review(now);
        }
    }

    let event_proxy = event_loop.create_proxy();
    let font_size_base = config.font_size;
    let initial_ws = session.active_workspace().map(|w| w.id);
    let projects = Projects::load(paths::projects_file(), paths::recipes_dir());
    if let Some(aviso) = projects.error_notice() {
        log::warn!("{aviso}");
    }
    let notice = startup_notice(notice, &projects);
    let mut app = App {
        theme,
        palette,
        keymap,
        agent_keys,
        launch_specs,
        session,
        panes: FxHashMap::default(),
        reactor,
        window: None,
        renderer: None,
        menu: None,
        scale: 2.0,
        size: (1, 1),
        modifiers: ModifiersState::empty(),
        mouse: (-1.0, -1.0),
        hits: Vec::new(),
        hover: None,
        press: None,
        last_click: None,
        sidebar_anim: None,
        window_focused: true,
        occluded: false,
        screens_asleep: false,
        reactor_error: None,
        link_hover: None,
        toast: notice.map(|msg| Toast {
            msg,
            until: Instant::now() + std::time::Duration::from_secs(8),
            accent: None,
        }),
        close_guard: CloseGuard::default(),
        event_proxy,
        confirming_quit: false,
        confirming_update: false,
        pending_restart_app: None,
        save_at: None,
        needs_redraw: true,
        preedit: None,
        tab_edit: None,
        find: None,
        find_memory: FindMemory::default(),
        settings: None,
        settings_section: Section::default(),
        task_modal: None,
        note_editor: None,
        picker: None,
        recent_files: RecentFiles::default(),
        nav: None,
        shortcuts: None,
        task_list: TaskListState::new(initial_ws),
        places: Places::default(),
        next_cmd_id: 0,
        launches: Launches::default(),
        pr_ops: PrOps::default(),
        pr_states: PrStates::default(),
        git_states: GitStates::default(),
        editor: EditorOps::default(),
        ci: ci::CiOps::default(),
        projects,
        merge_ops: MergeOps::default(),
        close_ops: CloseOps::default(),
        verify: VerifyOps::default(),
        verify_gate: Gate::default(),
        reviewer: ReviewerOps::default(),
        task_waiters: Vec::new(),
        review: None,
        review_seen: HashMap::new(),
        files_tree: None,
        tree_memory: HashMap::new(),
        search: None,
        search_memory: SearchMemory::default(),
        notes_queue: Vec::new(),
        notes_confirm: None,
        notes_unconfirmed: Vec::new(),
        last_ime_area: None,
        started: Instant::now(),
        last_tick: None,
        config_mtime: mtime(&paths::config_file()),
        badge: 0,
        font_size_base,
        startup: Instant::now(),
        first_frame_logged: false,
        pending_input: Vec::new(),
        pending_open: Vec::new(),
        project_refresh_at: None,
        stats: UiStats::default(),
        input_probe: None,
        update_status: None,
        update_install_prev: None,
        update_check: None,
        last_auto_update_attempt: None,
        notified_update_version: None,
        config,
    };
    if settled_reviews {
        app.schedule_save();
    }
    if settled_reviews || !app.config.roles.reviewer.trim().is_empty() {
        app.sweep_review_copies();
    }
    app.resume_ci();
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

fn ensure_startup_pane(session: &mut Session) {
    if !session.all_panes().is_empty() {
        return;
    }
    if let Some(root) = session.active_workspace().map(|w| w.root.clone()) {
        session.add_tab(root);
    } else {
        let cwd = std::env::current_dir()
            .ok()
            .filter(|p| p != &PathBuf::from("/"))
            .unwrap_or_else(paths::home);
        session.add_workspace(cwd);
    }
}

fn option_as_alt(o: OptionAsAlt) -> WOptionAsAlt {
    match o {
        OptionAsAlt::None => WOptionAsAlt::None,
        OptionAsAlt::Left => WOptionAsAlt::OnlyLeft,
        OptionAsAlt::Right => WOptionAsAlt::OnlyRight,
        OptionAsAlt::Both => WOptionAsAlt::Both,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_opens_tab_in_active_empty_workspace() {
        let mut s = Session::new();
        let p1 = s.add_workspace("/tmp/uno".into());
        let p2 = s.add_workspace("/tmp/dos".into());
        assert!(s.remove_pane(p1));
        assert!(s.remove_pane(p2));
        s.active = 1;

        ensure_startup_pane(&mut s);

        assert_eq!(s.workspaces.len(), 2);
        assert_eq!(s.active, 1);
        assert!(s.workspaces[0].tabs.is_empty());
        assert_eq!(s.workspaces[1].tabs.len(), 1);
        let pane = s.focused_pane().unwrap();
        assert_eq!(s.pane_meta(pane).unwrap().cwd, PathBuf::from("/tmp/dos"));
    }

    #[test]
    fn startup_keeps_session_when_any_pane_exists() {
        let mut s = Session::new();
        let _p1 = s.add_workspace("/tmp/uno".into());
        let p2 = s.add_workspace("/tmp/dos".into());
        assert!(s.remove_pane(p2));
        s.active = 1;

        ensure_startup_pane(&mut s);

        assert_eq!(s.workspaces[0].tabs.len(), 1);
        assert!(s.workspaces[1].tabs.is_empty());
        assert_eq!(s.active, 1);
    }

    #[test]
    fn startup_creates_workspace_when_session_is_empty() {
        let mut s = Session::new();
        ensure_startup_pane(&mut s);
        assert_eq!(s.workspaces.len(), 1);
        assert_eq!(s.workspaces[0].tabs.len(), 1);
    }
}
