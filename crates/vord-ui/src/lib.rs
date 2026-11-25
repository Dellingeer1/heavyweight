//! UI de Vord: ventana nativa (winit/AppKit), layout, input y render.
//!
//! Modelo de energía: `ControlFlow::Wait` siempre que no haya animaciones;
//! solo se dibuja cuando hay daño (salida de un PTY visible, input, resize).

mod keys;
mod links;
mod macos;
mod menu;
mod png;
mod term_view;
mod view;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::test::TermSize;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rustc_hash::FxHashMap;
use vord_core::config::{Config, NewTabCwd, OptionAsAlt};
use vord_core::ipc::{AgentEntry, PaneEntry, Request, Response};
use vord_core::theme::Theme;
use vord_core::{
    AgentState, AgentStatus, Direction, PaneId, Rect, Session, SplitDir, TabId, WorkspaceId, paths,
    persist,
};
use vord_render::{FontConfig, Renderer};
use vord_term::agents::Registry;
use vord_term::palette::Palette;
use vord_term::{PaneHandle, Reactor, ReactorEvent, SpawnOptions};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::macos::{
    EventLoopBuilderExtMacOS, OptionAsAlt as WOptionAsAlt, WindowAttributesExtMacOS, WindowExtMacOS,
};
use winit::window::{CursorIcon, Window, WindowId};

use keys::{Action, AgentKeys, EncodeOpts, Keymap};
use view::{Hit, HitBox};

const SAVE_DEBOUNCE: Duration = Duration::from_secs(2);
const CLOSE_CONFIRM: Duration = Duration::from_secs(3);

#[derive(Debug)]
pub enum UserEvent {
    Reactor,
    Menu(muda::MenuId),
    QuitConfirm(bool),
    /// El usuario cerró el aviso de que el reactor se detuvo.
    FatalAck,
    /// Las pantallas se apagaron (`true`) o se encendieron (`false`).
    ScreensAsleep(bool),
}

pub struct AgentUi {
    pub kind: String,
    pub state: AgentState,
    pub reported: bool,
    pub since: Instant,
    pub unseen: bool,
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
    scroll_acc: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingClose {
    Pane(PaneId),
    Tab(TabId),
    Project(WorkspaceId),
}

pub struct Toast {
    pub msg: String,
    pub until: Instant,
    pub accent: Option<vord_core::theme::Color>,
}

/// Hipervínculo OSC 8 bajo el mouse mientras se mantiene `⌘`.
#[derive(Clone, PartialEq)]
pub struct LinkHover {
    pub pane: PaneId,
    /// Celda (fila y columna en pantalla) donde empezó el hover: ancla del tooltip.
    pub cell: (usize, usize),
    pub uri: String,
}

const MAX_TAB_NAME_CHARS: usize = 120;

#[derive(Debug, Clone)]
pub struct TabEdit {
    pub workspace: usize,
    pub tab_id: TabId,
    pub text: String,
    /// Posición del cursor en bytes (siempre en frontera UTF-8).
    pub cursor: usize,
    /// Tras abrir la edición o Cmd+A, escribir reemplaza todo el texto.
    pub selected_all: bool,
}

impl TabEdit {
    fn new(workspace: usize, tab_id: TabId, initial: String) -> Self {
        let cursor = initial.len();
        Self {
            workspace,
            tab_id,
            text: initial,
            cursor,
            selected_all: true,
        }
    }

    fn insert(&mut self, s: &str) {
        let clean: String = s
            .chars()
            .map(|c| {
                if c == '\n' || c == '\r' || c == '\t' {
                    ' '
                } else {
                    c
                }
            })
            .filter(|c| !c.is_control())
            .collect();
        if clean.is_empty() {
            return;
        }
        if self.selected_all {
            self.text.clear();
            self.cursor = 0;
            self.selected_all = false;
        }
        let avail = MAX_TAB_NAME_CHARS.saturating_sub(self.text.chars().count());
        if avail == 0 {
            return;
        }
        let to_add: String = clean.chars().take(avail).collect();
        self.text.insert_str(self.cursor, &to_add);
        self.cursor += to_add.len();
    }

    fn backspace(&mut self, word: bool, to_start: bool) {
        if self.selected_all {
            self.text.clear();
            self.cursor = 0;
            self.selected_all = false;
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let target = if to_start {
            0
        } else if word {
            let mut i = self.cursor;
            while i > 0 {
                let p = prev_boundary(&self.text, i);
                if self.text[p..i].chars().all(char::is_whitespace) {
                    i = p;
                } else {
                    break;
                }
            }
            while i > 0 {
                let p = prev_boundary(&self.text, i);
                if !self.text[p..i].chars().all(char::is_whitespace) {
                    i = p;
                } else {
                    break;
                }
            }
            i
        } else {
            prev_boundary(&self.text, self.cursor)
        };
        self.text.drain(target..self.cursor);
        self.cursor = target;
    }

    fn delete_forward(&mut self) {
        if self.selected_all {
            self.text.clear();
            self.cursor = 0;
            self.selected_all = false;
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        let next = next_boundary(&self.text, self.cursor);
        self.text.drain(self.cursor..next);
    }

    fn move_left(&mut self, to_start: bool) {
        self.selected_all = false;
        self.cursor = if to_start {
            0
        } else {
            prev_boundary(&self.text, self.cursor)
        };
    }

    fn move_right(&mut self, to_end: bool) {
        self.selected_all = false;
        self.cursor = if to_end {
            self.text.len()
        } else {
            next_boundary(&self.text, self.cursor)
        };
    }
}

fn prev_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    if idx == 0 {
        return 0;
    }
    idx -= 1;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn next_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    if idx >= s.len() {
        return s.len();
    }
    idx += 1;
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

enum Press {
    Divider {
        path: u64,
        depth: u8,
        dir: SplitDir,
        parent: Rect,
    },
    WorkspaceDrag {
        id: WorkspaceId,
        start_y: f32,
        offset_y: f32,
        dragging: bool,
        moved: bool,
    },
    Select {
        pane: PaneId,
        last_scroll: Option<Instant>,
        scroll_acc: f32,
    },
    MouseReport {
        pane: PaneId,
    },
}

pub struct App {
    pub config: Config,
    pub theme: Theme,
    pub palette: Palette,
    keymap: Keymap,
    agent_keys: AgentKeys,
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
    pending_close: Option<(PendingClose, Instant)>,
    event_proxy: EventLoopProxy<UserEvent>,
    confirming_quit: bool,
    save_at: Option<Instant>,
    needs_redraw: bool,
    pub preedit: Option<String>,
    pub tab_edit: Option<TabEdit>,
    last_ime_area: Option<(i32, i32, i32, i32)>,
    pub started: Instant,
    last_tick: Option<Instant>,
    config_mtime: Option<SystemTime>,
    badge: usize,
    font_size_base: f32,
    startup: Instant,
    first_frame_logged: bool,
    pending_actions: Vec<Action>,
    project_refresh_at: Option<Instant>,
    stats: UiStats,
    input_probe: Option<InputProbe>,
}

/// Contadores de render para `vord stats` (sin costo apreciable).
#[derive(Default)]
struct UiStats {
    frames: u64,
    build_us_total: u64,
    build_us_max: u64,
    render_us_total: u64,
    render_us_max: u64,
    instances_last: u64,
    reactor_events: u64,
    menu_events: u64,
    /// Espera máxima de la UI por el lock del `Term` al dibujar un pane.
    lock_wait_us_max: u64,
    /// Últimas muestras de latencia de entrada (µs) y total de muestras.
    input_latency: VecDeque<u32>,
    input_latency_count: u64,
}

/// Cuántas muestras de latencia de entrada se guardan para calcular percentiles.
const INPUT_LATENCY_SAMPLES: usize = 512;
/// Una entrada sin salida visible en este tiempo no se mide (p. ej. una tecla
/// que el programa no muestra).
const INPUT_PROBE_TTL: Duration = Duration::from_secs(1);

/// Medición en curso de la latencia de entrada: desde que se escribe en el pane
/// enfocado (teclado, IME o `vord send`) hasta el primer frame que muestra
/// salida nueva de ese pane.
#[derive(Clone, Copy)]
struct InputProbe {
    pane: PaneId,
    at: Instant,
    output_seen: bool,
}

impl UiStats {
    fn record_input_latency(&mut self, us: u64) {
        if self.input_latency.len() == INPUT_LATENCY_SAMPLES {
            self.input_latency.pop_front();
        }
        self.input_latency.push_back(us.min(u32::MAX as u64) as u32);
        self.input_latency_count += 1;
    }

    /// (p50, p95, máx.) de las muestras guardadas, en µs.
    fn input_latency_summary(&self) -> (u32, u32, u32) {
        let mut v: Vec<u32> = self.input_latency.iter().copied().collect();
        if v.is_empty() {
            return (0, 0, 0);
        }
        v.sort_unstable();
        // Rango más cercano: el menor valor que cubre al menos el p % de las muestras.
        let pct = |p: usize| v[(v.len() * p).div_ceil(100).saturating_sub(1)];
        (pct(50), pct(95), v[v.len() - 1])
    }

    fn reset_maxima(&mut self) {
        self.build_us_max = 0;
        self.render_us_max = 0;
        self.lock_wait_us_max = 0;
        self.input_latency.clear();
    }
}

/// Punto de entrada de la UI.
pub fn run(config: Config, session: Session, open: Option<PathBuf>) -> Result<(), String> {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    builder.with_default_menu(false);
    let event_loop = builder.build().map_err(|e| e.to_string())?;

    let mut theme = Theme::one_dark();
    theme.apply(&config.colors);
    let palette = Palette::from_theme(&theme);

    let waker_proxy = Mutex::new(event_loop.create_proxy());
    let waker = Box::new(move || {
        if let Ok(p) = waker_proxy.lock() {
            let _ = p.send_event(UserEvent::Reactor);
        }
    });
    let reactor = Reactor::start(
        waker,
        Registry::load(&paths::agents_dir()),
        palette.clone(),
        &paths::socket_path(),
    )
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
        match session.workspaces.iter().position(|w| w.root == path) {
            Some(i) => session.active = i,
            None => {
                session.add_workspace(path);
            }
        }
    }
    if session.workspaces.is_empty() {
        let cwd = std::env::current_dir()
            .ok()
            .filter(|p| p != &PathBuf::from("/"))
            .unwrap_or_else(paths::home);
        session.add_workspace(cwd);
    }

    let event_proxy = event_loop.create_proxy();
    let font_size_base = config.font_size;
    let mut app = App {
        theme,
        palette,
        keymap,
        agent_keys,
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
        toast: None,
        pending_close: None,
        event_proxy,
        confirming_quit: false,
        save_at: None,
        needs_redraw: true,
        preedit: None,
        tab_edit: None,
        last_ime_area: None,
        started: Instant::now(),
        last_tick: None,
        config_mtime: mtime(&paths::config_file()),
        badge: 0,
        font_size_base,
        startup: Instant::now(),
        first_frame_logged: false,
        pending_actions: Vec::new(),
        project_refresh_at: None,
        stats: UiStats::default(),
        input_probe: None,
        config,
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

fn mtime(p: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Vord")
            .with_inner_size(LogicalSize::new(1280.0, 820.0))
            .with_min_inner_size(LogicalSize::new(640.0, 400.0))
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true)
            .with_title_hidden(true)
            .with_option_as_alt(option_as_alt(self.config.option_as_alt));
        log::debug!("resumed en {:?}", self.startup.elapsed());
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                log::error!("no se pudo crear la ventana: {e}");
                el.exit();
                return;
            }
        };
        window.set_ime_allowed(true);
        self.scale = window.scale_factor() as f32;
        let size = window.inner_size();
        self.size = (size.width.max(1), size.height.max(1));
        let ns_view = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::AppKit(h)) => h.ns_view,
            _ => {
                log::error!("handle de ventana no soportado");
                el.exit();
                return;
            }
        };
        let fonts = self.font_config();
        log::debug!("ventana creada en {:?}", self.startup.elapsed());
        match unsafe { Renderer::new(ns_view, self.size.0, self.size.1, fonts) } {
            Ok(r) => self.renderer = Some(r),
            Err(e) => {
                log::error!("render: {e}");
                el.exit();
                return;
            }
        }
        log::debug!("renderer listo en {:?}", self.startup.elapsed());
        self.menu = Some(menu::build(&self.keymap));
        let proxy = self.event_proxy.clone();
        macos::observe_screens(move |asleep| {
            let _ = proxy.send_event(UserEvent::ScreensAsleep(asleep));
        });
        self.window = Some(window.clone());
        log::info!("ventana lista en {:?}", self.startup.elapsed());
        window.request_redraw();
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Reactor => {
                self.stats.reactor_events += 1;
                self.drain_reactor();
                if let Some(error) = self.reactor_error.take() {
                    self.reactor_died(el, &error);
                    return;
                }
                for a in std::mem::take(&mut self.pending_actions) {
                    self.action(a, el);
                }
            }
            UserEvent::Menu(id) => {
                self.stats.menu_events += 1;
                if let Some(a) = self.menu.as_ref().and_then(|m| m.actions.get(&id).copied()) {
                    self.action(a, el);
                }
            }
            UserEvent::QuitConfirm(confirmed) => {
                self.confirming_quit = false;
                self.modifiers = ModifiersState::empty();
                if confirmed {
                    self.force_quit(el);
                }
            }
            UserEvent::FatalAck => el.exit(),
            UserEvent::ScreensAsleep(asleep) => {
                log::debug!(
                    "pantallas {}",
                    if asleep { "apagadas" } else { "encendidas" }
                );
                self.screens_asleep = asleep;
                if asleep {
                    self.input_probe = None;
                } else if !self.occluded {
                    self.invalidate_all();
                }
            }
        }
        self.maybe_redraw();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.quit(el),
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::Resized(size) => {
                self.size = (size.width.max(1), size.height.max(1));
                let scale = self.scale;
                if let Some(r) = &mut self.renderer {
                    r.resize(self.size.0, self.size.1, scale);
                }
                self.invalidate_all();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor as f32;
                let size = self
                    .window
                    .as_ref()
                    .map(|w| w.inner_size())
                    .unwrap_or(PhysicalSize::new(1, 1));
                self.size = (size.width.max(1), size.height.max(1));
                let scale = self.scale;
                if let Some(r) = &mut self.renderer {
                    r.resize(self.size.0, self.size.1, scale);
                }
                self.invalidate_all();
            }
            WindowEvent::Focused(f) => {
                self.window_focused = f;
                if f {
                    self.check_config_changed();
                    self.mark_seen_visible();
                } else {
                    // Al irse a otra app con ⌘ apretado puede no llegar el
                    // ModifiersChanged que lo suelta.
                    self.link_hover = None;
                    if self.tab_edit.is_some() {
                        self.commit_tab_edit();
                    }
                    if matches!(self.press, Some(Press::WorkspaceDrag { .. })) {
                        self.press = None;
                        self.needs_redraw = true;
                    }
                }
                self.invalidate_visible();
                self.send_focus_report(f);
            }
            WindowEvent::Occluded(o) => {
                self.occluded = o;
                if o {
                    // Sin frames no hay latencia que medir.
                    self.input_probe = None;
                } else if !self.screens_asleep {
                    self.invalidate_all();
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                self.update_link_hover();
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => self.key(event, el),
            WindowEvent::Ime(ime) => match ime {
                Ime::Preedit(text, _) => {
                    self.preedit = (!text.is_empty()).then_some(text);
                    self.needs_redraw = true;
                }
                Ime::Commit(text) => {
                    self.preedit = None;
                    if let Some(edit) = &mut self.tab_edit {
                        edit.insert(&text);
                    } else if let Some(p) = self.session.focused_pane() {
                        self.scroll_to_bottom(p);
                        self.write_input(p, text.into_bytes());
                    }
                    self.needs_redraw = true;
                }
                _ => {}
            },
            WindowEvent::CursorMoved { position, .. } => self.mouse_moved(position),
            WindowEvent::CursorLeft { .. } => {
                if self.press.is_none() {
                    self.mouse = (-1.0, -1.0);
                }
                if self.hover.take().is_some() {
                    self.needs_redraw = true;
                }
            }
            WindowEvent::MouseInput { state, button, .. } => self.mouse_input(state, button),
            WindowEvent::MouseWheel { delta, .. } => self.wheel(delta),
            WindowEvent::DroppedFile(path) => {
                if let Some(p) = self.session.focused_pane() {
                    let s = shell_quote(&path.display().to_string());
                    self.reactor.write(p, format!("{s} ").into_bytes());
                }
            }
            _ => {}
        }
        self.maybe_redraw();
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        let mut next: Option<Instant> = None;
        let mut at = |t: Instant| next = Some(next.map_or(t, |n: Instant| n.min(t)));

        if self.animating() {
            self.needs_redraw = true;
            at(now + Duration::from_millis(16));
        } else if self.sidebar_anim.is_some() {
            self.sidebar_anim = None;
            self.invalidate_all();
        }
        if let Some(t) = self.project_refresh_at {
            if t <= now {
                self.refresh_projects();
            } else {
                at(t);
            }
        }
        if let Some(t) = self.save_at {
            if t <= now {
                self.save_session();
            } else {
                at(t);
            }
        }
        if let Some(t) = self.tick_select_scroll(now) {
            at(t);
        }
        if let Some(toast) = &self.toast {
            if toast.until <= now {
                self.toast = None;
                self.needs_redraw = true;
            } else {
                at(toast.until);
            }
        }
        if let Some((_, until)) = self.pending_close
            && until <= now
        {
            self.pending_close = None;
        }
        // Spinner y tiempos del panel: solo si hay agentes trabajando y la ventana se ve.
        if !self.hidden() && self.config.animations && !self.session.sidebar_collapsed {
            let any_working = self.panes.values().any(|p| {
                p.agent
                    .as_ref()
                    .is_some_and(|a| a.status() == AgentStatus::Working)
            });
            if any_working {
                let ms = 250 - (now.duration_since(self.started).as_millis() % 250) as u64;
                let tick = now + Duration::from_millis(ms.max(1));
                if self.last_tick.is_none_or(|t| t <= now) {
                    self.needs_redraw = true;
                    self.last_tick = Some(tick);
                }
                at(tick);
            }
        }
        self.maybe_redraw();
        el.set_control_flow(match next {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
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

fn shell_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

impl App {
    fn font_config(&self) -> FontConfig {
        FontConfig {
            family: self.config.font_family.clone(),
            size: self.config.font_size,
            ui_size: self.config.ui_font_size,
            line_height: self.config.line_height,
            scale: self.scale,
        }
    }

    /// La ventana no se ve: está tapada o minimizada, o las pantallas están
    /// apagadas. No se dibuja ni se anima.
    fn hidden(&self) -> bool {
        self.occluded || self.screens_asleep
    }

    fn maybe_redraw(&mut self) {
        if self.needs_redraw
            && !self.hidden()
            && let Some(w) = &self.window
        {
            w.request_redraw();
        }
    }

    fn invalidate_all(&mut self) {
        for p in self.panes.values_mut() {
            p.cache.invalidate();
            p.dirty = true;
        }
        self.needs_redraw = true;
    }

    fn invalidate_visible(&mut self) {
        for (p, _) in self.visible_panes() {
            if let Some(pu) = self.panes.get_mut(&p) {
                pu.dirty = true;
            }
        }
        self.needs_redraw = true;
    }

    fn redraw(&mut self) {
        self.needs_redraw = false;
        if self.hidden() || self.renderer.is_none() {
            return;
        }
        let t0 = Instant::now();
        let generation = self.renderer.as_ref().map(|r| r.text.generation());
        let mut scene = self.build_scene();
        if self.renderer.as_ref().map(|r| r.text.generation()) != generation {
            // Un atlas se vació a mitad del frame: lo armado antes apunta al viejo.
            scene = self.build_scene();
        }
        let t1 = Instant::now();
        let bg = self.theme.window_bg;
        if let Some(r) = &mut self.renderer {
            r.render(&scene, [bg.r, bg.g, bg.b, 1.0]);
        }
        let build_us = t1.duration_since(t0).as_micros() as u64;
        let render_us = t1.elapsed().as_micros() as u64;
        let st = &mut self.stats;
        st.frames += 1;
        st.build_us_total += build_us;
        st.build_us_max = st.build_us_max.max(build_us);
        st.render_us_total += render_us;
        st.render_us_max = st.render_us_max.max(render_us);
        st.instances_last = scene
            .layers
            .iter()
            .map(|l| l.rects.len() + l.glyphs.len() + l.color_glyphs.len())
            .sum::<usize>() as u64;
        if let Some(probe) = self.input_probe
            && probe.output_seen
        {
            self.input_probe = None;
            st.record_input_latency(probe.at.elapsed().as_micros() as u64);
        }
        if !self.first_frame_logged {
            self.first_frame_logged = true;
            log::info!("primer frame en {:?}", self.startup.elapsed());
        }
        self.update_ime_area();
    }

    fn update_ime_area(&mut self) {
        let (Some(p), Some(r)) = (self.session.focused_pane(), &self.renderer) else {
            return;
        };
        let Some((_, island)) = self.visible_panes().into_iter().find(|(id, _)| *id == p) else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        let content = self.content_rect(island);
        let m = r.text.metrics;
        let (col, line) = pu.cache.cursor_cell.unwrap_or_else(|| {
            let cur = pu.handle.term.lock().grid().cursor.point;
            (cur.column.0, cur.line.0.max(0) as usize)
        });
        let x = content.x + col as f32 * m.width;
        let y = content.y + line as f32 * m.height;
        let key = (
            x.round() as i32,
            y.round() as i32,
            m.width.round() as i32,
            m.height.round() as i32,
        );
        if self.last_ime_area == Some(key) {
            return;
        }
        self.last_ime_area = Some(key);
        if let Some(w) = &self.window {
            w.set_ime_cursor_area(
                PhysicalPosition::new(x as f64, y as f64),
                PhysicalSize::new(m.width as f64, m.height as f64),
            );
        }
    }

    fn cell_metrics(&self) -> (f32, f32) {
        self.renderer.as_ref().map_or((8.0, 16.0), |r| {
            (r.text.metrics.width, r.text.metrics.height)
        })
    }

    fn window_size_for(&self, content: Rect) -> WindowSize {
        let (cw, ch) = self.cell_metrics();
        let cols = (((content.w + 0.5) / cw).floor() as u16).max(2);
        let lines = (((content.h + 0.5) / ch).floor() as u16).max(1);
        WindowSize {
            num_lines: lines,
            num_cols: cols,
            cell_width: cw as u16,
            cell_height: ch as u16,
        }
    }

    /// Lanza el proceso del pane si aún no existe (restauración perezosa) y
    /// ajusta su tamaño al rect visible.
    pub fn ensure_spawned(&mut self, pane: PaneId, content: Rect) {
        let size = self.window_size_for(content);
        if let Some(pu) = self.panes.get_mut(&pane) {
            if pu.size.num_cols != size.num_cols
                || pu.size.num_lines != size.num_lines
                || pu.size.cell_width != size.cell_width
                || pu.size.cell_height != size.cell_height
            {
                pu.size = size;
                pu.handle.term.lock().resize(TermSize::new(
                    size.num_cols as usize,
                    size.num_lines as usize,
                ));
                self.reactor.resize(pane, size);
                pu.dirty = true;
            }
            return;
        }
        let cwd = self
            .session
            .pane_meta(pane)
            .map(|m| m.cwd.clone())
            .unwrap_or_else(paths::home);
        self.spawn_pane(pane, cwd, None, size);
    }

    fn spawn_pane(
        &mut self,
        pane: PaneId,
        cwd: PathBuf,
        command: Option<String>,
        size: WindowSize,
    ) {
        let opts = SpawnOptions {
            cwd,
            command,
            shell: Some(self.config.shell.clone()).filter(|s| !s.is_empty()),
            scrollback: self.config.scrollback,
            size,
            socket: paths::socket_path(),
        };
        match self.reactor.spawn(pane, &opts) {
            Ok(handle) => {
                self.panes.insert(
                    pane,
                    PaneUi {
                        handle,
                        title: None,
                        agent: None,
                        size,
                        cache: term_view::PaneCache::default(),
                        dirty: true,
                        scroll_acc: 0.0,
                    },
                );
            }
            Err(e) => {
                log::error!("no se pudo lanzar el shell: {e}");
                self.toast(format!("No se pudo lanzar el shell: {e}"));
            }
        }
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some(Toast {
            msg: msg.into(),
            until: Instant::now() + Duration::from_millis(2500),
            accent: None,
        });
        self.needs_redraw = true;
    }

    fn toast_accent(
        &mut self,
        msg: impl Into<String>,
        accent: vord_core::theme::Color,
        duration: Duration,
    ) {
        self.toast = Some(Toast {
            msg: msg.into(),
            until: Instant::now() + duration,
            accent: Some(accent),
        });
        self.needs_redraw = true;
    }

    fn schedule_save(&mut self) {
        self.save_at = Some(Instant::now() + SAVE_DEBOUNCE);
    }

    fn save_session(&mut self) {
        self.save_at = None;
        // Actualizar cwd reales antes de guardar.
        let cwds: Vec<(PaneId, PathBuf)> = self
            .panes
            .iter()
            .filter_map(|(id, p)| p.handle.cwd().map(|c| (*id, c)))
            .collect();
        for (id, cwd) in cwds {
            if let Some(m) = self.session.pane_meta_mut(id) {
                m.cwd = cwd;
            }
        }
        if let Err(e) = persist::save(&paths::session_file(), &self.session) {
            log::warn!("no se pudo guardar la sesión: {e}");
        }
    }

    /// Devuelve `true` si hay algún agente de IA abierto (en cualquier estado)
    /// o algún proceso ejecutándose en primer plano en algún pane.
    fn has_active_work(&self) -> bool {
        self.panes
            .values()
            .any(|pu| pu.agent.is_some() || pu.handle.has_foreground_process())
    }

    fn quit(&mut self, el: &ActiveEventLoop) {
        if self.confirming_quit {
            return;
        }
        if self.config.confirm_quit
            && self.has_active_work()
            && let Some(w) = &self.window
            && let Ok(RawWindowHandle::AppKit(h)) = w.window_handle().map(|h| h.as_raw())
        {
            w.set_minimized(false);
            self.confirming_quit = true;
            self.modifiers = ModifiersState::empty();
            let proxy = self.event_proxy.clone();
            macos::confirm_quit(h.ns_view, move |confirmed| {
                let _ = proxy.send_event(UserEvent::QuitConfirm(confirmed));
            });
            return;
        }
        self.force_quit(el);
    }

    fn force_quit(&mut self, el: &ActiveEventLoop) {
        self.save_session();
        self.reactor.shutdown();
        macos::set_badge(None);
        el.exit();
    }

    /// Sin reactor no hay terminales ni IPC: se guarda la sesión, se avisa y se
    /// cierra. Al salir el proceso se cierran los PTY y los shells reciben SIGHUP.
    fn reactor_died(&mut self, el: &ActiveEventLoop, error: &str) {
        log::error!("Vord se cierra porque el reactor se detuvo: {error}");
        self.save_session();
        macos::set_badge(None);
        // Evita que ⌘Q abra otro diálogo mientras se muestra el aviso.
        self.confirming_quit = true;
        if let Some(w) = &self.window
            && let Ok(RawWindowHandle::AppKit(h)) = w.window_handle().map(|h| h.as_raw())
        {
            w.set_minimized(false);
            let proxy = self.event_proxy.clone();
            macos::fatal_alert(h.ns_view, move || {
                let _ = proxy.send_event(UserEvent::FatalAck);
            });
            return;
        }
        el.exit();
    }

    // ------------------------------------------------------------ reactor

    /// Escribe entrada del usuario en un pane y empieza a medir la latencia hasta
    /// el primer frame con la respuesta. Mide una entrada a la vez: si ya hay una
    /// pendiente y reciente en el mismo pane, se conserva la más antigua.
    fn write_input(&mut self, p: PaneId, bytes: Vec<u8>) {
        let now = Instant::now();
        let keep = self
            .input_probe
            .is_some_and(|pr| pr.pane == p && now.duration_since(pr.at) < INPUT_PROBE_TTL);
        // Solo el pane enfocado: es visible, así que su salida produce un frame.
        if !keep && self.session.focused_pane() == Some(p) && !self.hidden() {
            self.input_probe = Some(InputProbe {
                pane: p,
                at: now,
                output_seen: false,
            });
        }
        self.reactor.write(p, bytes);
    }

    fn drain_reactor(&mut self) {
        let out = self.reactor.take();
        let visible: Vec<PaneId> = self.visible_panes().into_iter().map(|(p, _)| p).collect();
        if !out.dirty.is_empty() && self.project_refresh_at.is_none() {
            // Tras un `cd` el prompt se redibuja: revisar el cwd un poco después.
            self.project_refresh_at = Some(Instant::now() + Duration::from_millis(400));
        }
        for p in out.dirty {
            if let Some(pu) = self.panes.get_mut(&p) {
                pu.dirty = true;
                if visible.contains(&p) {
                    self.needs_redraw = true;
                }
            }
            if let Some(probe) = &mut self.input_probe
                && probe.pane == p
                && visible.contains(&p)
            {
                probe.output_seen = true;
            }
        }
        for ev in out.events {
            match ev {
                ReactorEvent::Exited { pane, .. } => self.pane_exited(pane),
                ReactorEvent::Title { pane, title } => {
                    let loc = self.session.locate(pane);
                    let before = loc.map(|l| {
                        let ws = &self.session.workspaces[l.workspace];
                        let tab = &ws.tabs[l.tab];
                        (
                            self.tab_label_for(tab, Some(&ws.name)),
                            self.agent_title_for(pane, tab, Some(&ws.name)),
                        )
                    });
                    if let Some(pu) = self.panes.get_mut(&pane) {
                        pu.title = title;
                    }
                    let after = loc.map(|l| {
                        let ws = &self.session.workspaces[l.workspace];
                        let tab = &ws.tabs[l.tab];
                        (
                            self.tab_label_for(tab, Some(&ws.name)),
                            self.agent_title_for(pane, tab, Some(&ws.name)),
                        )
                    });
                    // Solo redibujar si cambió la etiqueta visible (evita redraws por
                    // spinners OSC de agentes en tabs ocultos o sin cambio de texto).
                    if before != after {
                        self.needs_redraw = true;
                    }
                }
                ReactorEvent::Bell { pane } => {
                    if (!visible.contains(&pane) || !self.window_focused)
                        && self.config.notify_bounce
                    {
                        macos::request_attention();
                    }
                }
                ReactorEvent::ClipboardStore { text } => macos::clipboard_set(&text),
                ReactorEvent::Agent { pane, agent } => self.agent_changed(pane, agent, &visible),
                ReactorEvent::Ipc { client, request } => {
                    let resp = self.ipc(request);
                    self.reactor.ipc_reply(client, resp);
                }
                ReactorEvent::Fatal { error } => self.reactor_error = Some(error),
            }
        }
    }

    fn agent_changed(
        &mut self,
        pane: PaneId,
        snap: Option<vord_term::AgentSnapshot>,
        visible: &[PaneId],
    ) {
        let seen = self.window_focused && visible.contains(&pane);
        let notify_sound = self.config.notify_sound;
        let loc = self.session.locate(pane);
        let ws_name = loc.map(|l| self.session.workspaces[l.workspace].name.clone());
        let cwd = self.session.pane_meta(pane).map(|m| m.cwd.clone());
        let Some(pu) = self.panes.get_mut(&pane) else {
            return;
        };
        let mut attention = false;
        match snap {
            None => {
                if let Some(prev) = pu.agent.take()
                    && let Some(t) = pu.title.as_deref()
                    && view::is_agent_like_title(&prev.kind, t, cwd.as_deref(), ws_name.as_deref())
                {
                    pu.title = None;
                }
            }
            Some(s) => {
                let now = Instant::now();
                match &mut pu.agent {
                    Some(a) => {
                        if a.state != s.state {
                            let was_working = a.state == AgentState::Working;
                            a.since = now;
                            if s.state == AgentState::Idle && was_working && !seen {
                                a.unseen = true;
                                attention = true;
                            }
                            if s.state == AgentState::Blocked && !seen {
                                attention = true;
                            }
                            if s.state == AgentState::Working {
                                a.unseen = false;
                            }
                        }
                        a.state = s.state;
                        a.kind = s.kind;
                        a.reported = s.reported;
                    }
                    None => {
                        attention = s.state == AgentState::Blocked && !seen;
                        pu.agent = Some(AgentUi {
                            kind: s.kind,
                            state: s.state,
                            reported: s.reported,
                            since: now,
                            unseen: false,
                        });
                    }
                }
            }
        }
        if attention {
            if notify_sound {
                macos::play_sound("Glass");
            }
            if !self.window_focused && self.config.notify_bounce {
                macos::request_attention();
            }
        }
        self.update_badge();
        self.needs_redraw = true;
    }

    fn update_badge(&mut self) {
        let n = self
            .panes
            .values()
            .filter(|p| {
                p.agent
                    .as_ref()
                    .is_some_and(|a| a.status().needs_attention())
            })
            .count();
        if n != self.badge {
            self.badge = n;
            let label = n.to_string();
            macos::set_badge(if n == 0 { None } else { Some(&label) });
        }
    }

    /// Limpia "listo sin ver" de los panes del tab visible.
    fn mark_seen_visible(&mut self) {
        if !self.window_focused {
            return;
        }
        let vis: Vec<PaneId> = self.visible_panes().into_iter().map(|(p, _)| p).collect();
        let mut changed = false;
        for p in vis {
            if let Some(a) = self.panes.get_mut(&p).and_then(|pu| pu.agent.as_mut())
                && a.unseen
            {
                a.unseen = false;
                changed = true;
            }
        }
        if changed {
            self.update_badge();
            self.needs_redraw = true;
        }
    }

    fn pane_exited(&mut self, pane: PaneId) {
        self.panes.remove(&pane);
        if self.session.remove_pane(pane) {
            self.after_layout_change();
        }
        self.update_badge();
    }

    fn after_layout_change(&mut self) {
        self.prune_tab_edit();
        self.refresh_projects();
        self.mark_seen_visible();
        self.invalidate_all();
        self.schedule_save();
    }

    fn prune_tab_edit(&mut self) {
        let valid = self.tab_edit.as_ref().is_some_and(|e| {
            self.session
                .workspaces
                .get(e.workspace)
                .is_some_and(|w| w.tabs.iter().any(|t| t.id == e.tab_id))
        });
        if !valid {
            self.tab_edit = None;
        }
    }

    fn start_tab_rename(&mut self, ws_idx: usize, tab_idx: usize) {
        if self.tab_edit.is_some() {
            self.commit_tab_edit();
        }
        let Some(ws) = self.session.workspaces.get(ws_idx) else {
            return;
        };
        let Some(tab) = ws.tabs.get(tab_idx) else {
            return;
        };
        let initial = tab
            .name
            .clone()
            .unwrap_or_else(|| self.tab_label_for(tab, Some(&ws.name)));
        let tab_id = tab.id;
        if let Some(ws_mut) = self.session.workspaces.get_mut(ws_idx) {
            ws_mut.active_tab = tab_idx;
        }
        self.tab_edit = Some(TabEdit::new(ws_idx, tab_id, initial));
        self.preedit = None;
        self.needs_redraw = true;
    }

    fn start_tab_rename_active(&mut self) {
        let ws_idx = self.session.active;
        if let Some(ws) = self.session.workspaces.get(ws_idx)
            && ws.active_tab < ws.tabs.len()
        {
            self.start_tab_rename(ws_idx, ws.active_tab);
        }
    }

    fn commit_tab_edit(&mut self) {
        let Some(edit) = self.tab_edit.take() else {
            return;
        };
        self.preedit = None;
        let trimmed = edit.text.trim();
        let next = (!trimmed.is_empty()).then(|| trimmed.to_string());
        if let Some(ws) = self.session.workspaces.get_mut(edit.workspace)
            && let Some(tab) = ws.tabs.iter_mut().find(|t| t.id == edit.tab_id)
            && tab.name != next
        {
            tab.name = next;
            self.schedule_save();
        }
        self.needs_redraw = true;
    }

    fn cancel_tab_edit(&mut self) {
        if self.tab_edit.take().is_some() {
            self.preedit = None;
            self.needs_redraw = true;
        }
    }

    fn ipc(&mut self, req: Request) -> Response {
        match req {
            Request::ListAgents => {
                let agents = self
                    .agent_rows()
                    .into_iter()
                    .map(|r| AgentEntry {
                        pane: r.pane.0,
                        agent: r.name,
                        status: r.status,
                        workspace: r.workspace,
                        tab: r.tab + 1,
                        title: r.title,
                        summary: None,
                    })
                    .collect();
                Response::Agents { agents }
            }
            Request::ListPanes => {
                let mut panes = Vec::new();
                let focused = self.session.focused_pane();
                let visible = self.visible_panes();
                for w in &self.session.workspaces {
                    for (ti, t) in w.tabs.iter().enumerate() {
                        let tab_label = Some(self.tab_label_for(t, Some(&w.name)));
                        for p in t.tree.leaves() {
                            let pu = self.panes.get(&p);
                            panes.push(PaneEntry {
                                pane: p.0,
                                workspace: w.name.clone(),
                                tab: ti + 1,
                                cwd: pu
                                    .and_then(|pu| pu.handle.cwd())
                                    .or_else(|| t.panes.get(&p).map(|m| m.cwd.clone()))
                                    .map(|c| c.display().to_string())
                                    .unwrap_or_default(),
                                title: pu.and_then(|pu| pu.title.clone()).unwrap_or_default(),
                                tab_label: tab_label.clone(),
                                agent: pu.and_then(|pu| pu.agent.as_ref().map(|a| a.kind.clone())),
                                focused: focused == Some(p),
                                visible: visible.iter().any(|(v, _)| *v == p),
                                spawned: pu.is_some(),
                                content: visible.iter().find(|(v, _)| *v == p).map(|(_, r)| {
                                    let c = self.content_rect(*r);
                                    let s = self.scale;
                                    [c.x / s, c.y / s, c.w / s, c.h / s]
                                }),
                            });
                        }
                    }
                }
                Response::Panes { panes }
            }
            Request::SendText { pane, text } => {
                if self.panes.contains_key(&PaneId(pane)) {
                    self.write_input(PaneId(pane), text.into_bytes());
                    Response::ok()
                } else {
                    Response::error("pane inexistente o sin iniciar")
                }
            }
            Request::NewTab { cwd, command } => {
                let cwd = cwd.map(PathBuf::from).unwrap_or_else(|| self.new_cwd());
                let Some(pane) = self.session.add_tab(cwd.clone()) else {
                    return Response::error("sin proyecto");
                };
                let size = self.window_size_for(self.content_rect(self.main_rect()));
                self.spawn_pane(pane, cwd, command, size);
                self.after_layout_change();
                Response::Pane {
                    ok: true,
                    pane: pane.0,
                }
            }
            Request::Focus { pane } => {
                if self.session.focus_pane(PaneId(pane)) {
                    self.after_layout_change();
                    Response::ok()
                } else {
                    Response::error("pane inexistente")
                }
            }
            Request::RenameTab { pane, name } => {
                let target = match pane {
                    Some(id) => self
                        .session
                        .locate(PaneId(id))
                        .map(|l| (l.workspace, l.tab)),
                    None => self
                        .session
                        .active_workspace()
                        .map(|w| (self.session.active, w.active_tab)),
                };
                let Some((ws_idx, tab_idx)) = target else {
                    return Response::error("tab inexistente");
                };
                let next = name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.chars().take(MAX_TAB_NAME_CHARS).collect::<String>());
                if let Some(tab) = self
                    .session
                    .workspaces
                    .get_mut(ws_idx)
                    .and_then(|w| w.tabs.get_mut(tab_idx))
                {
                    tab.name = next;
                    self.schedule_save();
                    self.needs_redraw = true;
                    Response::ok()
                } else {
                    Response::error("tab inexistente")
                }
            }
            Request::Raise => {
                if let Some(w) = &self.window {
                    w.set_minimized(false);
                    w.focus_window();
                }
                Response::ok()
            }
            Request::Stats { reset } => {
                use serde_json::json;
                let mut m = serde_json::Map::new();
                let st = &self.stats;
                m.insert("term_lock_wait_us_max".into(), json!(st.lock_wait_us_max));
                let (p50, p95, max) = st.input_latency_summary();
                m.insert(
                    "input_latency_samples".into(),
                    json!(st.input_latency_count),
                );
                m.insert("input_latency_window".into(), json!(st.input_latency.len()));
                m.insert("input_latency_us_p50".into(), json!(p50));
                m.insert("input_latency_us_p95".into(), json!(p95));
                m.insert("input_latency_us_max".into(), json!(max));
                m.insert(
                    "uptime_ms".into(),
                    json!(self.startup.elapsed().as_millis() as u64),
                );
                m.insert("frames".into(), json!(st.frames));
                m.insert("build_us_total".into(), json!(st.build_us_total));
                m.insert("build_us_max".into(), json!(st.build_us_max));
                m.insert("render_us_total".into(), json!(st.render_us_total));
                m.insert("render_us_max".into(), json!(st.render_us_max));
                m.insert("instances_last_frame".into(), json!(st.instances_last));
                m.insert("ui_reactor_events".into(), json!(st.reactor_events));
                m.insert("ui_menu_events".into(), json!(st.menu_events));
                m.insert("occluded".into(), json!(self.occluded));
                m.insert("screens_asleep".into(), json!(self.screens_asleep));
                m.insert("window_focused".into(), json!(self.window_focused));
                for (k, v) in self.reactor.stats() {
                    m.insert(k.into(), json!(v));
                }
                if let Some(r) = &self.renderer {
                    let (aw, ah, ch, glyphs, fonts) = r.text.atlas_stats();
                    m.insert("atlas_mono_w".into(), json!(aw));
                    m.insert("atlas_mono_h".into(), json!(ah));
                    m.insert("atlas_color_h".into(), json!(ch));
                    m.insert("glyphs_cached".into(), json!(glyphs));
                    m.insert("fonts_loaded".into(), json!(fonts));
                    m.insert("atlas_resets".into(), json!(r.text.atlas_resets()));
                    let mt = r.text.metrics;
                    m.insert("cell_w".into(), json!(mt.width));
                    m.insert("cell_h".into(), json!(mt.height));
                }
                let (mut lines, mut cells) = (0u64, 0u64);
                for pu in self.panes.values() {
                    let term = pu.handle.term.lock();
                    let g = term.grid();
                    lines += g.total_lines() as u64;
                    cells += (g.total_lines() * g.columns()) as u64;
                }
                m.insert("panes_model".into(), json!(self.session.all_panes().len()));
                m.insert("panes_spawned".into(), json!(self.panes.len()));
                m.insert("workspaces".into(), json!(self.session.workspaces.len()));
                m.insert("grid_lines_total".into(), json!(lines));
                m.insert("grid_cells_total".into(), json!(cells));
                m.insert(
                    "agents".into(),
                    json!(self.panes.values().filter(|p| p.agent.is_some()).count()),
                );
                if reset {
                    self.stats.reset_maxima();
                    self.reactor.reset_maxima();
                }
                Response::Stats { ok: true, stats: m }
            }
            Request::Snapshot { path } => {
                let scene = self.build_scene();
                let bg = self.theme.window_bg;
                let Some(r) = &mut self.renderer else {
                    return Response::error("sin renderer");
                };
                match r.snapshot(&scene, [bg.r, bg.g, bg.b, 1.0]) {
                    Some((w, h, px)) => match std::fs::write(&path, png::encode(w, h, &px)) {
                        Ok(()) => Response::ok(),
                        Err(e) => Response::error(e.to_string()),
                    },
                    None => Response::error("snapshot falló"),
                }
            }
            Request::Key { keys } => {
                // Simula atajos de la app (para tests y automatización).
                for k in keys.split_whitespace() {
                    if let Some(c) = keys::Chord::parse(k)
                        && let Some(a) = self.keymap.lookup(c.mods, &c.key)
                    {
                        self.pending_actions.push(a);
                    }
                }
                Response::ok()
            }
            Request::Mouse { x, y, cmd_held } => {
                self.mouse = (x * self.scale, y * self.scale);
                self.link_hover_with(cmd_held);
                self.needs_redraw = true;
                Response::ok()
            }
            _ => Response::error("no soportado"),
        }
    }

    // ------------------------------------------------------------ acciones

    fn new_cwd(&self) -> PathBuf {
        let root = self
            .session
            .active_workspace()
            .map(|w| w.root.clone())
            .unwrap_or_else(paths::home);
        match self.config.new_tab_cwd {
            NewTabCwd::Project => root,
            NewTabCwd::Pane => {
                let focused = self.session.focused_pane();
                focused
                    .and_then(|p| self.panes.get(&p))
                    .and_then(|p| p.handle.cwd())
                    .or_else(|| {
                        focused
                            .and_then(|p| self.session.pane_meta(p))
                            .map(|m| m.cwd.clone())
                    })
                    .unwrap_or(root)
            }
        }
    }

    fn toggle_sidebar(&mut self) {
        if matches!(self.press, Some(Press::WorkspaceDrag { .. })) {
            self.press = None;
        }
        self.sidebar_anim = Some((self.sidebar_pt(), Instant::now()));
        self.session.sidebar_collapsed = !self.session.sidebar_collapsed;
        self.after_layout_change();
    }

    fn new_tab(&mut self) {
        let cwd = self.new_cwd();
        self.session.add_tab(cwd);
        self.after_layout_change();
    }

    /// Nuevo espacio de trabajo, sin diálogos: arranca en la carpeta del pane
    /// actual y su proyecto se deduce (y se actualiza) según su cwd.
    fn new_project(&mut self) {
        let cwd = self.new_cwd();
        self.session.add_workspace(cwd);
        self.after_layout_change();
    }

    /// Recalcula raíz y nombre de cada proyecto según el cwd de su pane enfocado.
    fn refresh_projects(&mut self) {
        self.project_refresh_at = None;
        let mut changed = false;
        for w in &mut self.session.workspaces {
            let Some(tab) = w.tabs.get(w.active_tab) else {
                continue;
            };
            let Some(cwd) = self.panes.get(&tab.focused).and_then(|pu| pu.handle.cwd()) else {
                continue;
            };
            let root = vord_core::project_root(&cwd);
            if root != w.root {
                w.name = vord_core::project_name(&root);
                w.root = root;
                changed = true;
            }
        }
        if changed {
            self.schedule_save();
            self.needs_redraw = true;
        }
    }

    fn action(&mut self, a: Action, el: &ActiveEventLoop) {
        if !matches!(a, Action::RenameTab) && self.tab_edit.is_some() {
            self.commit_tab_edit();
        }
        if !matches!(a, Action::Close | Action::CloseProject) {
            self.pending_close = None;
        }
        match a {
            Action::NewTab => self.new_tab(),
            Action::RenameTab => self.start_tab_rename_active(),
            Action::SplitRight | Action::SplitDown => {
                let dir = if a == Action::SplitRight {
                    SplitDir::Horizontal
                } else {
                    SplitDir::Vertical
                };
                let cwd = self.new_cwd();
                if self.session.split_focused(dir, cwd).is_some() {
                    self.after_layout_change();
                }
            }
            Action::Close => {
                if let Some(p) = self.session.focused_pane() {
                    self.close_pane(p);
                }
            }
            Action::CloseProject => {
                if let Some(ws) = self.session.active_workspace() {
                    let ws_id = ws.id;
                    let panes: Vec<PaneId> = ws.tabs.iter().flat_map(|t| t.tree.leaves()).collect();
                    self.close_panes(PendingClose::Project(ws_id), &panes, "⌘⇧W otra vez");
                }
            }
            Action::FocusLeft | Action::FocusRight | Action::FocusUp | Action::FocusDown => {
                let d = match a {
                    Action::FocusLeft => Direction::Left,
                    Action::FocusRight => Direction::Right,
                    Action::FocusUp => Direction::Up,
                    _ => Direction::Down,
                };
                let area = self.main_rect();
                if let Some(tab) = self.session.active_tab_mut()
                    && let Some(n) = tab.tree.neighbor(tab.focused, d, area)
                {
                    tab.focused = n;
                    tab.zoomed = false;
                    self.after_layout_change();
                }
            }
            Action::Tab(n) => {
                if let Some(ws) = self.session.active_workspace_mut() {
                    let i = if n == 9 {
                        ws.tabs.len().saturating_sub(1)
                    } else {
                        n as usize - 1
                    };
                    if i < ws.tabs.len() {
                        ws.active_tab = i;
                        self.after_layout_change();
                    }
                }
            }
            Action::PrevTab | Action::NextTab => {
                self.session
                    .cycle_tab(if a == Action::NextTab { 1 } else { -1 });
                self.after_layout_change();
            }
            Action::Project(n) => {
                let i = n as usize - 1;
                if i < self.session.workspaces.len() {
                    self.session.active = i;
                    self.after_layout_change();
                }
            }
            Action::PrevProject | Action::NextProject => {
                self.session
                    .cycle_workspace(if a == Action::NextProject { 1 } else { -1 });
                self.after_layout_change();
            }
            Action::ToggleSidebar => self.toggle_sidebar(),
            Action::NextAttention => self.next_attention(),
            Action::NewProject => self.new_project(),
            Action::Zoom => {
                if let Some(tab) = self.session.active_tab_mut()
                    && tab.tree.leaves().len() > 1
                {
                    tab.zoomed = !tab.zoomed;
                    self.after_layout_change();
                }
            }
            Action::Clear => {
                if let Some(p) = self.session.focused_pane()
                    && let Some(pu) = self.panes.get_mut(&p)
                {
                    pu.handle.term.lock().grid_mut().clear_history();
                    pu.dirty = true;
                    self.reactor.write(p, b"\x0c".to_vec());
                    self.needs_redraw = true;
                }
            }
            Action::Copy => self.copy(),
            Action::Paste => self.paste(),
            Action::SelectAll => {
                if let Some(p) = self.session.focused_pane()
                    && let Some(pu) = self.panes.get_mut(&p)
                {
                    let mut term = pu.handle.term.lock();
                    let top = term.grid().topmost_line();
                    let bottom = term.grid().bottommost_line();
                    let last = term.grid().last_column();
                    let mut sel = Selection::new(
                        SelectionType::Simple,
                        Point::new(top, Column(0)),
                        Side::Left,
                    );
                    sel.update(Point::new(bottom, last), Side::Right);
                    term.selection = Some(sel);
                    drop(term);
                    pu.dirty = true;
                    self.needs_redraw = true;
                }
            }
            Action::FontBigger | Action::FontSmaller | Action::FontReset => {
                self.config.font_size = match a {
                    Action::FontBigger => (self.config.font_size + 1.0).min(72.0),
                    Action::FontSmaller => (self.config.font_size - 1.0).max(6.0),
                    _ => self.font_size_base,
                };
                let fc = self.font_config();
                if let Some(r) = &mut self.renderer {
                    r.text.set_config(fc);
                }
                self.invalidate_all();
            }
            Action::OpenConfig => {
                let path = paths::config_file();
                if !path.exists() {
                    let _ = std::fs::create_dir_all(paths::config_dir());
                    let _ = std::fs::write(&path, Config::TEMPLATE);
                }
                macos::open_path(&path);
            }
            Action::ReloadConfig => self.reload_config(),
            Action::ScrollPageUp
            | Action::ScrollPageDown
            | Action::ScrollTop
            | Action::ScrollBottom => {
                if let Some(p) = self.session.focused_pane()
                    && let Some(pu) = self.panes.get_mut(&p)
                {
                    let s = match a {
                        Action::ScrollPageUp => Scroll::PageUp,
                        Action::ScrollPageDown => Scroll::PageDown,
                        Action::ScrollTop => Scroll::Top,
                        _ => Scroll::Bottom,
                    };
                    pu.handle.term.lock().scroll_display(s);
                    pu.dirty = true;
                    self.needs_redraw = true;
                }
            }
            Action::Quit => self.quit(el),
        }
    }

    fn kill_pane(&mut self, p: PaneId) {
        self.reactor.kill(p);
        self.panes.remove(&p);
        self.session.remove_pane(p);
    }

    fn close_pane(&mut self, p: PaneId) {
        self.close_panes(PendingClose::Pane(p), &[p], "⌘W otra vez");
    }

    fn close_panes(&mut self, target: PendingClose, panes: &[PaneId], repeat_hint: &str) {
        let working = panes
            .iter()
            .filter(|p| {
                self.panes
                    .get(p)
                    .and_then(|pu| pu.agent.as_ref())
                    .is_some_and(|a| a.state == AgentState::Working)
            })
            .count();
        if working > 0 && self.config.confirm_close_working {
            let confirmed = self
                .pending_close
                .is_some_and(|(t, until)| t == target && until > Instant::now());
            if !confirmed {
                self.pending_close = Some((target, Instant::now() + CLOSE_CONFIRM));
                let msg = if working == 1 {
                    format!("Hay un agente trabajando — {repeat_hint} para cerrar")
                } else {
                    format!("Hay {working} agentes trabajando — {repeat_hint} para cerrar")
                };
                self.toast(msg);
                return;
            }
        }
        self.pending_close = None;
        for &p in panes {
            self.kill_pane(p);
        }
        self.after_layout_change();
        self.update_badge();
    }

    fn next_attention(&mut self) {
        // Orden: blocked primero, luego "listo sin ver", recorriendo desde el pane actual.
        let order: Vec<PaneId> = self.session.all_panes();
        let cur = self.session.focused_pane();
        let start = cur
            .and_then(|c| order.iter().position(|p| *p == c))
            .map_or(0, |i| i + 1);
        let n = order.len();
        for want in [AgentStatus::Blocked, AgentStatus::DoneUnseen] {
            for k in 0..n {
                let p = order[(start + k) % n];
                if self
                    .panes
                    .get(&p)
                    .and_then(|pu| pu.agent.as_ref())
                    .is_some_and(|a| a.status() == want)
                {
                    self.session.focus_pane(p);
                    self.after_layout_change();
                    return;
                }
            }
        }
        self.toast("Ningún agente necesita atención");
    }

    fn copy(&mut self) {
        if let Some(p) = self.session.focused_pane() {
            self.copy_pane(p, true);
        }
    }

    fn copy_pane(&mut self, pane: PaneId, notify: bool) {
        let text = self
            .panes
            .get(&pane)
            .and_then(|pu| pu.handle.term.lock().selection_to_string());
        if let Some(text) = text
            && !text.is_empty()
        {
            macos::clipboard_set(&text);
            if notify {
                let done = self.theme.done;
                self.toast_accent("Copiado al portapapeles", done, Duration::from_millis(1600));
            }
        }
    }

    fn paste(&mut self) {
        let Some(text) = macos::clipboard_get() else {
            return;
        };
        let Some(p) = self.session.focused_pane() else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        let mode = *pu.handle.term.lock().mode();
        let bytes = if mode.contains(TermMode::BRACKETED_PASTE) {
            let clean = text.replace('\x1b', "");
            format!("\x1b[200~{clean}\x1b[201~").into_bytes()
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
        };
        self.scroll_to_bottom(p);
        self.reactor.write(p, bytes);
    }

    fn scroll_to_bottom(&mut self, p: PaneId) {
        if let Some(pu) = self.panes.get_mut(&p) {
            let mut term = pu.handle.term.lock();
            if term.grid().display_offset() != 0 {
                term.scroll_display(Scroll::Bottom);
                drop(term);
                pu.dirty = true;
                self.needs_redraw = true;
            }
        }
    }

    fn check_config_changed(&mut self) {
        let m = mtime(&paths::config_file());
        if m != self.config_mtime {
            self.reload_config();
        }
    }

    fn reload_config(&mut self) {
        self.config_mtime = mtime(&paths::config_file());
        let cfg = match Config::load(&paths::config_file()) {
            Ok(c) => c,
            Err(e) => {
                self.toast(format!("Config inválida: {e}"));
                return;
            }
        };
        let fonts_changed = cfg.font_family != self.config.font_family
            || cfg.font_size != self.font_size_base
            || cfg.ui_font_size != self.config.ui_font_size
            || cfg.line_height != self.config.line_height;
        let mut theme = Theme::one_dark();
        theme.apply(&cfg.colors);
        self.palette = Palette::from_theme(&theme);
        self.reactor.set_palette(self.palette.clone());
        self.theme = theme;
        self.keymap = Keymap::new(&cfg.keys);
        self.agent_keys = AgentKeys::new(&cfg.agent_keys);
        self.menu = Some(menu::build(&self.keymap));
        if let Some(w) = &self.window {
            w.set_option_as_alt(option_as_alt(cfg.option_as_alt));
        }
        self.font_size_base = cfg.font_size;
        self.config = cfg;
        if fonts_changed {
            let fc = self.font_config();
            if let Some(r) = &mut self.renderer {
                r.text.set_config(fc);
            }
        }
        self.invalidate_all();
        self.toast("Configuración recargada");
    }

    // ------------------------------------------------------------ teclado

    fn key(&mut self, event: KeyEvent, el: &ActiveEventLoop) {
        if self.tab_edit.is_some() {
            self.edit_tab_key(event, el);
            return;
        }
        if event.state == ElementState::Pressed {
            let mods = keys::mods_bits(self.modifiers);
            if let Some(k) = keys::chord_key(&event)
                && let Some(a) = self.keymap.lookup(mods, &k)
            {
                self.action(a, el);
                return;
            }
            // Atajos traducidos según el agente del pane enfocado (p. ej. Ctrl+M en Claude).
            if let Some(k) = keys::chord_key(&event)
                && let Some(p) = self.session.focused_pane()
                && let Some(pu) = self.panes.get(&p)
                && let Some(agent) = pu.agent.as_ref().map(|a| a.kind.clone())
                && let Some(target) = self.agent_keys.lookup(&agent, mods, &k).cloned()
            {
                let mode = *pu.handle.term.lock().mode();
                if let Some(bytes) = keys::encode_chord(&target, mode) {
                    self.scroll_to_bottom(p);
                    self.write_input(p, bytes);
                }
                return;
            }
        }
        if self.preedit.is_some() {
            return;
        }
        let Some(p) = self.session.focused_pane() else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        let mode = *pu.handle.term.lock().mode();
        // Cmd+tecla sin atajo de Vord: solo llega a la terminal si el programa
        // activó el protocolo kitty (que puede reportar Super); si no, se descarta.
        if self.modifiers.super_key() && !mode.intersects(TermMode::KITTY_KEYBOARD_PROTOCOL) {
            return;
        }
        let opts = EncodeOpts {
            // winit ya decide qué Option es Alt (izquierda/derecha); si la tecla
            // llegó con Alt y la config lo permite, se trata como Meta.
            option_as_alt: self.config.option_as_alt != OptionAsAlt::None,
        };
        if let Some(bytes) = keys::encode(&event, self.modifiers, mode, opts) {
            if event.state == ElementState::Pressed {
                self.scroll_to_bottom(p);
                if let Some(pu) = self.panes.get_mut(&p) {
                    let mut t = pu.handle.term.lock();
                    if t.selection.is_some() {
                        t.selection = None;
                        drop(t);
                        pu.dirty = true;
                        self.needs_redraw = true;
                    }
                }
            }
            self.write_input(p, bytes);
        }
    }

    fn edit_tab_key(&mut self, event: KeyEvent, el: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        let mods = self.modifiers;
        if mods.super_key()
            && !mods.control_key()
            && !mods.alt_key()
            && let Some(k) = keys::chord_key(&event)
        {
            match k.as_str() {
                "q" => {
                    self.commit_tab_edit();
                    self.quit(el);
                    return;
                }
                "a" => {
                    if let Some(edit) = &mut self.tab_edit {
                        edit.selected_all = true;
                        edit.cursor = edit.text.len();
                        self.needs_redraw = true;
                    }
                    return;
                }
                "c" => {
                    if let Some(edit) = &self.tab_edit {
                        macos::clipboard_set(&edit.text);
                    }
                    return;
                }
                "x" => {
                    if let Some(edit) = &mut self.tab_edit {
                        macos::clipboard_set(&edit.text);
                        edit.text.clear();
                        edit.cursor = 0;
                        edit.selected_all = false;
                        self.needs_redraw = true;
                    }
                    return;
                }
                "v" => {
                    if let Some(clip) = macos::clipboard_get()
                        && let Some(edit) = &mut self.tab_edit
                    {
                        edit.insert(&clip);
                        self.needs_redraw = true;
                    }
                    return;
                }
                _ => {}
            }
        }
        if self.preedit.is_some() {
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => self.commit_tab_edit(),
            Key::Named(NamedKey::Escape) => self.cancel_tab_edit(),
            Key::Named(NamedKey::Backspace) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.backspace(mods.alt_key(), mods.super_key());
                    self.needs_redraw = true;
                }
            }
            Key::Named(NamedKey::Delete) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.delete_forward();
                    self.needs_redraw = true;
                }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.move_left(mods.super_key());
                    self.needs_redraw = true;
                }
            }
            Key::Named(NamedKey::ArrowRight) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.move_right(mods.super_key());
                    self.needs_redraw = true;
                }
            }
            Key::Named(NamedKey::Home) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.move_left(true);
                    self.needs_redraw = true;
                }
            }
            Key::Named(NamedKey::End) => {
                if let Some(edit) = &mut self.tab_edit {
                    edit.move_right(true);
                    self.needs_redraw = true;
                }
            }
            _ => {
                if !mods.super_key()
                    && !mods.control_key()
                    && let Some(text) = &event.text
                    && let Some(edit) = &mut self.tab_edit
                {
                    edit.insert(text);
                    self.needs_redraw = true;
                }
            }
        }
    }

    fn send_focus_report(&mut self, focused: bool) {
        let Some(p) = self.session.focused_pane() else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        if pu
            .handle
            .term
            .lock()
            .mode()
            .contains(TermMode::FOCUS_IN_OUT)
        {
            self.reactor.write(
                p,
                if focused {
                    b"\x1b[I".to_vec()
                } else {
                    b"\x1b[O".to_vec()
                },
            );
        }
    }

    // ------------------------------------------------------------ mouse

    pub(crate) fn is_pressing(&self) -> bool {
        self.press.is_some()
    }

    pub(crate) fn workspace_drag(&self) -> Option<(WorkspaceId, f32)> {
        match self.press {
            Some(Press::WorkspaceDrag {
                id,
                offset_y,
                dragging: true,
                ..
            }) => Some((id, offset_y)),
            _ => None,
        }
    }

    fn hit_rect_for(&self, target: &Hit) -> Option<Rect> {
        self.hits
            .iter()
            .rev()
            .find(|h| &h.hit == target)
            .map(|h| h.rect)
    }

    fn update_cursor(&self, hit: Option<&Hit>) {
        if let Some(w) = &self.window {
            w.set_cursor(match hit {
                Some(Hit::Pane(_)) => CursorIcon::Text,
                Some(Hit::Divider {
                    dir: SplitDir::Horizontal,
                    ..
                }) => CursorIcon::ColResize,
                Some(Hit::Divider {
                    dir: SplitDir::Vertical,
                    ..
                }) => CursorIcon::RowResize,
                Some(h) if h.is_button() => CursorIcon::Pointer,
                _ => CursorIcon::Default,
            });
        }
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits
            .iter()
            .filter(|h| h.rect.contains(x, y))
            .map(|h| h.hit.clone())
            .max_by_key(|h| match h {
                Hit::Titlebar => 0,
                Hit::Pane(_) => 1,
                Hit::Divider { .. } => 2,
                Hit::Tab(_) => 3,
                _ => 4,
            })
    }

    fn mouse_moved(&mut self, pos: PhysicalPosition<f64>) {
        self.mouse = (pos.x as f32, pos.y as f32);
        match &mut self.press {
            Some(Press::Divider {
                path,
                depth,
                dir,
                parent,
            }) => {
                let ratio = match dir {
                    SplitDir::Horizontal => (self.mouse.0 - parent.x) / parent.w,
                    SplitDir::Vertical => (self.mouse.1 - parent.y) / parent.h,
                };
                let (path, depth) = (*path, *depth);
                if let Some(tab) = self.session.active_tab_mut() {
                    tab.tree.set_ratio(path, depth, ratio);
                }
                self.invalidate_all();
                self.schedule_save();
                return;
            }
            Some(Press::WorkspaceDrag {
                id,
                start_y,
                offset_y,
                dragging,
                ..
            }) => {
                if !*dragging {
                    if (self.mouse.1 - *start_y).abs() < 4.0 * self.scale {
                        return;
                    }
                    *dragging = true;
                }
                let (id, offset_y) = (*id, *offset_y);
                let Some(cur_idx) = self.session.workspaces.iter().position(|w| w.id == id) else {
                    self.press = None;
                    self.needs_redraw = true;
                    return;
                };
                let has_agents = self.panes.values().any(|p| p.agent.is_some());
                let layout = self.projects_layout(has_agents);
                if let Some(target) = view::workspace_drag_target(self.mouse.1, offset_y, layout)
                    && target != cur_idx
                    && self.session.move_workspace(cur_idx, target)
                {
                    if let Some(Press::WorkspaceDrag { moved, .. }) = &mut self.press {
                        *moved = true;
                    }
                    self.schedule_save();
                }
                if let Some(w) = &self.window {
                    w.set_cursor(CursorIcon::Grabbing);
                }
                self.needs_redraw = true;
                return;
            }
            Some(Press::Select { pane, .. }) => {
                let pane = *pane;
                if let Some((pt, side)) = self.selection_point_at(pane, self.mouse.0, self.mouse.1)
                    && let Some(pu) = self.panes.get_mut(&pane)
                {
                    let mut term = pu.handle.term.lock();
                    if let Some(sel) = term.selection.as_mut() {
                        sel.update(pt, side);
                    }
                    drop(term);
                    pu.dirty = true;
                    self.needs_redraw = true;
                }
                return;
            }
            Some(Press::MouseReport { pane }) => {
                let pane = *pane;
                self.report_motion(pane);
                return;
            }
            None => {}
        }
        let hit = self.hit_at(self.mouse.0, self.mouse.1);
        self.update_cursor(hit.as_ref());
        let hover_button = hit.filter(|h| h.is_button());
        if hover_button != self.hover {
            self.hover = hover_button;
            self.needs_redraw = true;
        }
        self.update_link_hover();
    }

    fn pane_content(&self, pane: PaneId) -> Option<Rect> {
        self.visible_panes()
            .into_iter()
            .find(|(p, _)| *p == pane)
            .map(|(_, r)| self.content_rect(r))
    }

    fn cell_at(&self, pane: PaneId, x: f32, y: f32) -> Option<(Point, Side)> {
        let content = self.pane_content(pane)?;
        let (cw, ch) = self.cell_metrics();
        let pu = self.panes.get(&pane)?;
        let term = pu.handle.term.lock();
        let cols = term.columns();
        let lines = term.screen_lines();
        let (col, side) = if x < content.x {
            (0, Side::Left)
        } else if x >= content.right() {
            (cols - 1, Side::Right)
        } else {
            let fx = (x - content.x) / cw;
            let col = (fx.floor() as usize).min(cols - 1);
            let side = if fx.fract() < 0.5 {
                Side::Left
            } else {
                Side::Right
            };
            (col, side)
        };
        let row = (((y - content.y) / ch).floor().max(0.0) as usize).min(lines - 1);
        let line = Line(row as i32 - term.grid().display_offset() as i32);
        Some((Point::new(line, Column(col)), side))
    }

    /// Punto de selección durante arrastre: al salir por arriba o abajo del pane
    /// extiende la selección hasta el inicio o final de la línea límite.
    fn selection_point_at(&self, pane: PaneId, x: f32, y: f32) -> Option<(Point, Side)> {
        let content = self.pane_content(pane)?;
        if y < content.y {
            let pu = self.panes.get(&pane)?;
            let term = pu.handle.term.lock();
            let line = Line(-(term.grid().display_offset() as i32));
            return Some((Point::new(line, Column(0)), Side::Left));
        }
        if y >= content.bottom() {
            let pu = self.panes.get(&pane)?;
            let term = pu.handle.term.lock();
            let line = Line(term.screen_lines() as i32 - 1 - term.grid().display_offset() as i32);
            let col = Column(term.columns().saturating_sub(1));
            return Some((Point::new(line, col), Side::Right));
        }
        self.cell_at(pane, x, y)
    }

    /// Auto-scroll al arrastrar una selección fuera del borde superior o inferior del pane.
    fn tick_select_scroll(&mut self, now: Instant) -> Option<Instant> {
        let Some(Press::Select { pane, .. }) = self.press else {
            return None;
        };
        let content = self.pane_content(pane)?;
        let my = self.mouse.1;
        let (above, overflow_px) = if my < content.y {
            (true, content.y - my)
        } else if my >= content.bottom() {
            (false, my - content.bottom())
        } else {
            if let Some(Press::Select {
                last_scroll,
                scroll_acc,
                ..
            }) = &mut self.press
            {
                *last_scroll = None;
                *scroll_acc = 0.0;
            }
            return None;
        };

        let can_scroll = {
            let pu = self.panes.get(&pane)?;
            let term = pu.handle.term.lock();
            let offset = term.grid().display_offset();
            if above {
                offset < term.grid().history_size()
            } else {
                offset > 0
            }
        };
        if !can_scroll {
            if let Some(Press::Select {
                last_scroll,
                scroll_acc,
                ..
            }) = &mut self.press
            {
                *last_scroll = None;
                *scroll_acc = 0.0;
            }
            return None;
        }

        let speed = select_scroll_speed(overflow_px / self.scale);
        let (steps, acc) = {
            let Some(Press::Select {
                last_scroll,
                scroll_acc,
                ..
            }) = &mut self.press
            else {
                return None;
            };
            match *last_scroll {
                None => {
                    *last_scroll = Some(now);
                    *scroll_acc = 0.0;
                    (1i32, 0.0)
                }
                Some(prev) => {
                    let dt = now.duration_since(prev).as_secs_f32().min(0.1);
                    *last_scroll = Some(now);
                    *scroll_acc += speed * dt;
                    let s = scroll_acc.trunc() as i32;
                    *scroll_acc -= s as f32;
                    (s, *scroll_acc)
                }
            }
        };

        let mut still_can_scroll = true;
        if steps > 0
            && let Some(pu) = self.panes.get_mut(&pane)
        {
            let delta = if above { steps } else { -steps };
            let mut term = pu.handle.term.lock();
            let before = term.grid().display_offset();
            term.scroll_display(Scroll::Delta(delta));
            let after = term.grid().display_offset();
            still_can_scroll = if above {
                after < term.grid().history_size()
            } else {
                after > 0
            };
            if after != before {
                let (pt, side) = if above {
                    (Point::new(Line(-(after as i32)), Column(0)), Side::Left)
                } else {
                    (
                        Point::new(
                            Line(term.screen_lines() as i32 - 1 - after as i32),
                            Column(term.columns().saturating_sub(1)),
                        ),
                        Side::Right,
                    )
                };
                if let Some(sel) = term.selection.as_mut() {
                    sel.update(pt, side);
                }
                drop(term);
                pu.dirty = true;
                self.needs_redraw = true;
            }
        }

        if !still_can_scroll {
            return None;
        }
        let wait_ms = (((1.0 - acc).max(0.0) / speed) * 1000.0)
            .ceil()
            .clamp(16.0, 120.0) as u64;
        Some(now + Duration::from_millis(wait_ms))
    }

    fn mouse_mode(&self, pane: PaneId) -> bool {
        !self.modifiers.shift_key()
            && self.panes.get(&pane).is_some_and(|pu| {
                pu.handle
                    .term
                    .lock()
                    .mode()
                    .intersects(TermMode::MOUSE_MODE)
            })
    }

    fn sgr_mouse(&mut self, pane: PaneId, button: u8, press: bool) {
        let Some(content) = self.pane_content(pane) else {
            return;
        };
        let (cw, ch) = self.cell_metrics();
        let col = ((self.mouse.0 - content.x) / cw).floor().max(0.0) as u32 + 1;
        let row = ((self.mouse.1 - content.y) / ch).floor().max(0.0) as u32 + 1;
        let Some(pu) = self.panes.get(&pane) else {
            return;
        };
        let mode = *pu.handle.term.lock().mode();
        let mut b = button as u32;
        if self.modifiers.shift_key() {
            b += 4;
        }
        if self.modifiers.alt_key() {
            b += 8;
        }
        if self.modifiers.control_key() {
            b += 16;
        }
        let seq = if mode.contains(TermMode::SGR_MOUSE) {
            format!("\x1b[<{b};{col};{row}{}", if press { 'M' } else { 'm' })
        } else {
            let bb = if press { b } else { 3 };
            if col > 223 || row > 223 {
                return;
            }
            let mut s = String::from("\x1b[M");
            s.push(char::from((32 + bb) as u8));
            s.push(char::from((32 + col) as u8));
            s.push(char::from((32 + row) as u8));
            s
        };
        self.reactor.write(pane, seq.into_bytes());
    }

    fn report_motion(&mut self, pane: PaneId) {
        let drag = self.panes.get(&pane).is_some_and(|pu| {
            pu.handle
                .term
                .lock()
                .mode()
                .intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
        });
        if drag {
            self.sgr_mouse(pane, 32, true);
        }
    }

    fn mouse_input(&mut self, state: ElementState, button: MouseButton) {
        let (x, y) = self.mouse;
        if state == ElementState::Released {
            match self.press.take() {
                Some(Press::MouseReport { pane }) => {
                    self.sgr_mouse(pane, 0, false);
                }
                Some(Press::Select { pane, .. }) if button == MouseButton::Left => {
                    if self.config.copy_on_select {
                        self.copy_pane(pane, true);
                    }
                }
                Some(other @ Press::Select { .. }) => {
                    self.press = Some(other);
                }
                Some(Press::WorkspaceDrag {
                    dragging, moved, ..
                }) if button == MouseButton::Left => {
                    if moved {
                        self.schedule_save();
                    }
                    if dragging {
                        let hit = self.hit_at(x, y);
                        self.update_cursor(hit.as_ref());
                        self.hover = hit.filter(|h| h.is_button());
                        self.needs_redraw = true;
                    }
                }
                Some(other @ Press::WorkspaceDrag { .. }) => {
                    self.press = Some(other);
                }
                Some(Press::Divider { .. }) => {
                    let hit = self.hit_at(x, y);
                    self.update_cursor(hit.as_ref());
                }
                _ => {}
            }
            return;
        }
        if button != MouseButton::Left {
            if (button == MouseButton::Middle || button == MouseButton::Right)
                && let Some(Hit::Pane(p)) = self.hit_at(x, y)
                && self.mouse_mode(p)
            {
                self.sgr_mouse(p, if button == MouseButton::Middle { 1 } else { 2 }, true);
                self.press = Some(Press::MouseReport { pane: p });
            }
            return;
        }
        let now = Instant::now();
        let clicks = match self.last_click {
            Some((t, (lx, ly), n))
                if now.duration_since(t) < Duration::from_millis(400)
                    && (lx - x).abs() < 6.0
                    && (ly - y).abs() < 6.0 =>
            {
                (n % 3) + 1
            }
            _ => 1,
        };
        self.last_click = Some((now, (x, y), clicks));

        let hit = self.hit_at(x, y);
        if let Some(edit) = &self.tab_edit {
            let clicking_editing_tab = matches!(hit, Some(Hit::Tab(i)) if {
                self.session
                    .workspaces
                    .get(self.session.active)
                    .and_then(|w| w.tabs.get(i))
                    .is_some_and(|t| self.session.active == edit.workspace && t.id == edit.tab_id)
            });
            if clicking_editing_tab {
                if let Some(edit) = &mut self.tab_edit {
                    edit.selected_all = false;
                    self.needs_redraw = true;
                }
                return;
            }
            self.commit_tab_edit();
        }
        if !matches!(hit, Some(Hit::CloseTab(_))) {
            self.pending_close = None;
        }
        match hit {
            Some(Hit::Titlebar) => {
                if clicks == 2 {
                    if let Some(w) = &self.window {
                        w.set_maximized(!w.is_maximized());
                    }
                } else if let Some(w) = &self.window {
                    let _ = w.drag_window();
                }
            }
            Some(Hit::ToggleSidebar) => self.toggle_sidebar(),
            Some(Hit::NewProject) => self.new_project(),
            Some(Hit::NewTab) => self.new_tab(),
            Some(Hit::Workspace(i)) => {
                if let Some(ws) = self.session.workspaces.get(i) {
                    let id = ws.id;
                    let rect = self.hit_rect_for(&Hit::Workspace(i));
                    if self.session.active != i {
                        self.session.active = i;
                        self.after_layout_change();
                    }
                    if self.session.workspaces.len() > 1
                        && let Some(r) = rect
                    {
                        self.press = Some(Press::WorkspaceDrag {
                            id,
                            start_y: y,
                            offset_y: y - r.y,
                            dragging: false,
                            moved: false,
                        });
                    }
                }
            }
            Some(Hit::Agent(p)) => {
                if self.session.focus_pane(p) {
                    self.after_layout_change();
                }
            }
            Some(Hit::Tab(i)) => {
                if clicks == 2 {
                    self.start_tab_rename(self.session.active, i);
                } else if let Some(ws) = self.session.active_workspace_mut()
                    && i < ws.tabs.len()
                {
                    ws.active_tab = i;
                    self.after_layout_change();
                }
            }
            Some(Hit::CloseTab(i)) => {
                if let Some(ws) = self.session.active_workspace()
                    && let Some(tab) = ws.tabs.get(i)
                {
                    let tab_id = tab.id;
                    let panes = tab.tree.leaves();
                    self.close_panes(PendingClose::Tab(tab_id), &panes, "clic otra vez");
                }
            }
            Some(Hit::Divider {
                path,
                depth,
                dir,
                parent,
            }) => {
                self.press = Some(Press::Divider {
                    path,
                    depth,
                    dir,
                    parent,
                });
            }
            Some(Hit::Pane(p)) => {
                if self.session.focused_pane() != Some(p) {
                    self.session.focus_pane(p);
                    self.after_layout_change();
                }
                if self.mouse_mode(p) {
                    self.sgr_mouse(p, 0, true);
                    self.press = Some(Press::MouseReport { pane: p });
                    return;
                }
                if self.modifiers.super_key() {
                    self.open_link_at(p);
                    return;
                }
                if let Some((pt, side)) = self.cell_at(p, x, y)
                    && let Some(pu) = self.panes.get_mut(&p)
                {
                    let ty = match clicks {
                        2 => SelectionType::Semantic,
                        3 => SelectionType::Lines,
                        _ => SelectionType::Simple,
                    };
                    let mut term = pu.handle.term.lock();
                    if self.modifiers.shift_key()
                        && let Some(sel) = term.selection.as_mut()
                    {
                        sel.update(pt, side);
                    } else {
                        term.selection = Some(Selection::new(ty, pt, side));
                    }
                    drop(term);
                    pu.dirty = true;
                    self.needs_redraw = true;
                    self.press = Some(Press::Select {
                        pane: p,
                        last_scroll: None,
                        scroll_acc: 0.0,
                    });
                }
            }
            None => {}
        }
    }

    /// Cmd+click: abre la URL bajo el cursor. Un hipervínculo OSC 8 solo se abre
    /// si su destino es web o correo (ver `links::openable`).
    fn open_link_at(&mut self, p: PaneId) {
        let Some((pt, _)) = self.cell_at(p, self.mouse.0, self.mouse.1) else {
            return;
        };
        let Some(pu) = self.panes.get(&p) else { return };
        let term = pu.handle.term.lock();
        if let Some(link) = term.grid()[pt].hyperlink() {
            drop(term);
            let uri = link.uri();
            if links::openable(uri) {
                macos::open_url(uri);
            } else {
                let scheme = links::scheme(uri).unwrap_or_else(|| "sin esquema".into());
                log::warn!("hipervínculo OSC 8 no abierto: esquema {scheme}");
                self.toast(format!("No se abren enlaces {scheme}: solo web y correo"));
            }
            return;
        }
        let row = &term.grid()[pt.line];
        let cols = term.columns();
        let line: String = (0..cols).map(|c| row[Column(c)].c).collect();
        drop(term);
        if let Some(url) = links::url_at(&line, pt.column.0) {
            macos::open_url(url);
        }
    }

    /// Con `⌘` sobre un hipervínculo OSC 8, guarda su destino para mostrarlo en
    /// un tooltip. Sin `⌘` no toca el `Term`, así que mover el mouse sigue sin costo.
    fn update_link_hover(&mut self) {
        self.link_hover_with(self.modifiers.super_key());
    }

    fn link_hover_with(&mut self, cmd: bool) {
        let next = if cmd && !self.is_pressing() {
            match self.hit_at(self.mouse.0, self.mouse.1) {
                Some(Hit::Pane(p)) => self.osc8_link_at(p),
                _ => None,
            }
        } else {
            None
        };
        let same = match (&self.link_hover, &next) {
            (Some(a), Some(b)) => a.pane == b.pane && a.uri == b.uri,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.link_hover = next;
            self.needs_redraw = true;
        }
    }

    fn osc8_link_at(&self, p: PaneId) -> Option<LinkHover> {
        let (pt, _) = self.cell_at(p, self.mouse.0, self.mouse.1)?;
        let term = self.panes.get(&p)?.handle.term.lock();
        let link = term.grid()[pt].hyperlink()?;
        let row = (pt.line.0 + term.grid().display_offset() as i32).max(0) as usize;
        Some(LinkHover {
            pane: p,
            cell: (row, pt.column.0),
            uri: link.uri().to_owned(),
        })
    }

    fn wheel(&mut self, delta: MouseScrollDelta) {
        let Some(Hit::Pane(p)) = self.hit_at(self.mouse.0, self.mouse.1) else {
            return;
        };
        let (_, ch) = self.cell_metrics();
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => y * 3.0,
            MouseScrollDelta::PixelDelta(pos) => pos.y as f32 / ch,
        };
        let shift = self.modifiers.shift_key();
        let Some(pu) = self.panes.get_mut(&p) else {
            return;
        };
        pu.scroll_acc += lines;
        let whole = pu.scroll_acc.trunc() as i32;
        if whole == 0 {
            return;
        }
        pu.scroll_acc -= whole as f32;
        let mode = *pu.handle.term.lock().mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !shift {
            let button = if whole > 0 { 64 } else { 65 };
            for _ in 0..whole.unsigned_abs().min(10) {
                self.sgr_mouse(p, button, true);
            }
        } else if mode.contains(TermMode::ALT_SCREEN)
            && mode.contains(TermMode::ALTERNATE_SCROLL)
            && !shift
        {
            let seq: &[u8] = match (whole > 0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            let bytes: Vec<u8> = seq.repeat(whole.unsigned_abs().min(20) as usize);
            self.reactor.write(p, bytes);
        } else {
            pu.handle.term.lock().scroll_display(Scroll::Delta(whole));
            pu.dirty = true;
            self.needs_redraw = true;
        }
    }
}

/// Velocidad de auto-scroll (líneas/segundo) según la distancia en puntos fuera del borde.
fn select_scroll_speed(overflow_pt: f32) -> f32 {
    let d = overflow_pt.max(0.0);
    (8.0 + d * 0.45 + (d / 20.0).powi(2) * 4.0).min(240.0)
}

#[cfg(test)]
mod tests {
    use vord_core::TabId;

    use super::{INPUT_LATENCY_SAMPLES, TabEdit, UiStats, select_scroll_speed};

    #[test]
    fn input_latency_percentiles_window_and_reset() {
        let mut st = UiStats::default();
        assert_eq!(st.input_latency_summary(), (0, 0, 0));
        for us in 1..=100 {
            st.record_input_latency(us);
        }
        assert_eq!(st.input_latency_summary(), (50, 95, 100));
        // La ventana se limita a las últimas muestras; el total sigue contando.
        for _ in 0..INPUT_LATENCY_SAMPLES {
            st.record_input_latency(7);
        }
        assert_eq!(st.input_latency.len(), INPUT_LATENCY_SAMPLES);
        assert_eq!(st.input_latency_summary(), (7, 7, 7));
        assert_eq!(st.input_latency_count, 100 + INPUT_LATENCY_SAMPLES as u64);
        st.build_us_max = 9;
        st.lock_wait_us_max = 3;
        st.reset_maxima();
        assert_eq!(st.input_latency_summary(), (0, 0, 0));
        assert_eq!((st.build_us_max, st.lock_wait_us_max), (0, 0));
        assert_eq!(st.input_latency_count, 100 + INPUT_LATENCY_SAMPLES as u64);
    }

    #[test]
    fn select_scroll_accelerates_and_caps() {
        let near = select_scroll_speed(2.0);
        let mid = select_scroll_speed(40.0);
        let far = select_scroll_speed(300.0);
        assert!(near >= 8.0 && near < mid);
        assert!(mid < far);
        assert_eq!(far, 240.0);
    }

    #[test]
    fn tab_edit_utf8_and_selection() {
        let mut e = TabEdit::new(0, TabId(1), "Claude".into());
        assert!(e.selected_all);
        // Escribir con todo seleccionado reemplaza el contenido.
        e.insert("Diseño UI");
        assert_eq!(e.text, "Diseño UI");
        assert!(!e.selected_all);
        // Mover izquierda por caracteres multibyte ("ñ").
        e.move_left(false);
        e.move_left(false);
        e.move_left(false);
        e.backspace(false, false); // borra 'o'
        e.insert("ó");
        assert_eq!(e.text, "Diseñó UI");
        // Option+Backspace borra palabra.
        e.move_right(true);
        e.backspace(true, false);
        assert_eq!(e.text, "Diseñó ");
        // Saltos de línea pegados se aplanan a espacio.
        e.insert("v2\nfinal");
        assert_eq!(e.text, "Diseñó v2 final");
    }
}
