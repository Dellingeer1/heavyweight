//! Construcción de la escena: barra de título con tabs, panel lateral
//! (expandido o rail de iconos), panes como "islas" y overlays.

use std::time::Instant;

use hw_core::agent::display_name;
use hw_core::theme::Color;
use hw_core::{AgentStatus, MainScreen, PaneId, Rect, SplitDir, TaskId, WorkspaceView};
use hw_render::{FontStyle, Layer, Rgba, Scene};

use crate::App;
use crate::keys::Action;
use crate::settings::Section;
use crate::task_modal::ModalFocus;
use crate::term_view::{self, Ctx};

mod field;
mod find_bar;
mod nav;
mod note_editor;
mod overlays;
mod picker;
mod project_git;
mod review;
mod search;
mod settings;
mod shortcuts;
mod sidebar;
mod tabs;
mod task_list;
mod task_modal;
mod titles;
mod tree;

pub(crate) use task_list::task_row_pitch;
use titles::agent_chat_title;
pub use titles::is_agent_like_title;

pub const TITLE_H: f32 = 38.0;
pub const GAP: f32 = 6.0;
pub const RADIUS: f32 = 10.0;
pub const RAIL_W: f32 = 52.0;
pub const PAD_X: f32 = 10.0;
pub const PAD_Y: f32 = 6.0;
const TRAFFIC_W: f32 = 78.0;
pub(super) const SIDEBAR_ITEM_H: f32 = 30.0;
const SIDEBAR_PROJECT_H: f32 = 44.0;
pub(super) const DASHBOARD_GAP: f32 = 14.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    ToggleSidebar,
    NewProject,
    Dashboard,
    DashboardProject(usize),
    Workspace(usize),
    ProjectGit(usize),
    Agent(PaneId),
    Tab(usize),
    CloseTab(usize),
    NewTab,
    Pane(PaneId),
    Divider {
        path: u64,
        depth: u8,
        dir: SplitDir,
        parent: Rect,
    },
    Titlebar,
    /// Barra de búsqueda (⌘F) sobre el pane enfocado.
    FindBar,
    /// Botón ".*" de la barra de búsqueda.
    FindRegex,
    /// Fondo traslúcido del modal de configuración.
    SettingsBackdrop,
    /// Tarjeta del modal de configuración.
    SettingsCard,
    SettingsSection(Section),
    SettingsRow(usize),
    SettingsStep {
        setting: usize,
        delta: i8,
    },
    SettingsField(usize),
    SettingsChoice(usize),
    SettingsButton(usize),
    SettingsMenu,
    SettingsMenuItem(usize),
    /// Botón "Abrir config.toml" del modal de configuración.
    SettingsOpenConfig,
    ShortcutsBackdrop,
    ShortcutsCard,
    TaskModalBackdrop,
    TaskModalCard,
    TaskModalField(ModalFocus),
    TaskModalToggle(ModalFocus),
    TaskModalProject(i8),
    TaskModalKind(i8),
    TaskModalProfile(i8),
    TaskModalCreate,
    TaskModalCancel,
    NoteBackdrop,
    NoteCard,
    PickerBackdrop,
    PickerCard,
    PickerRow(usize),
    UpdateIndicator,
    TaskRow(TaskId),
    TaskNew,
    TaskPrincipal,
    TaskLaunch {
        id: TaskId,
        prompt: bool,
    },
    TaskEdit(TaskId),
    TaskRefine(TaskId),
    TaskProposalAccept(TaskId),
    TaskProposalDiscard(TaskId),
    TaskRestoreOriginal(TaskId),
    TaskRelaunch(TaskId),
    TaskOpenAgent(TaskId),
    TaskConversation {
        id: TaskId,
        index: usize,
    },
    TaskCheck {
        id: TaskId,
        index: usize,
    },
    TaskFinish(TaskId),
    TaskOpenPr(TaskId),
    TaskOpenLink(TaskId),
    TaskMerge(TaskId),
    TaskReview(TaskId),
    TaskVerify(TaskId),
    TaskVerifySkip(TaskId),
    TaskVerifyLog(TaskId),
    TaskVerifyConfigure(TaskId),
    TaskReviewerRun(TaskId),
    TaskReviewerStop(TaskId),
    TaskReviewerSkip(TaskId),
    TaskCiSend(TaskId),
    TaskCard(TaskId),
    TaskListMode,
    TaskKindFilter,
    ProjectChecks,
    BackToList,
    ReviewFile(usize),
    ReviewList,
    ReviewDiff,
    ReviewRow(usize),
    ReviewSend,
    ReviewEdit,
    ReviewClose,
    TreePanel,
    TreeRow(usize),
    SearchPanel,
    SearchRow(usize),
    SearchWord,
    SearchRegex,
}

impl Hit {
    pub fn is_button(&self) -> bool {
        !matches!(
            self,
            Hit::Pane(_)
                | Hit::Titlebar
                | Hit::Divider { .. }
                | Hit::FindBar
                | Hit::SettingsBackdrop
                | Hit::SettingsCard
                | Hit::ShortcutsBackdrop
                | Hit::ShortcutsCard
                | Hit::TaskModalBackdrop
                | Hit::TaskModalCard
                | Hit::TaskModalField(_)
                | Hit::NoteBackdrop
                | Hit::NoteCard
                | Hit::PickerBackdrop
                | Hit::PickerCard
                | Hit::ReviewList
                | Hit::ReviewDiff
                | Hit::ReviewRow(_)
                | Hit::TreePanel
                | Hit::SearchPanel
        )
    }

    /// Cuando varias zonas se superponen: el modal tapa el resto de la ventana
    /// (controles sobre tarjeta, tarjeta sobre fondo); debajo, el botón ".*"
    /// sobre la barra de búsqueda, botones y barra sobre tabs, tabs sobre
    /// divisores, divisores sobre panes y todo sobre la barra de título.
    fn priority(&self) -> u8 {
        match self {
            Hit::Titlebar => 0,
            Hit::Pane(_)
            | Hit::ReviewList
            | Hit::ReviewDiff
            | Hit::TreePanel
            | Hit::SearchPanel => 1,
            Hit::Divider { .. } | Hit::ReviewRow(_) => 2,
            Hit::Tab(_) => 3,
            Hit::FindRegex => 5,
            Hit::SettingsBackdrop
            | Hit::ShortcutsBackdrop
            | Hit::TaskModalBackdrop
            | Hit::NoteBackdrop
            | Hit::PickerBackdrop => 10,
            Hit::SettingsCard
            | Hit::ShortcutsCard
            | Hit::TaskModalCard
            | Hit::NoteCard
            | Hit::PickerCard => 11,
            Hit::SettingsSection(_)
            | Hit::SettingsRow(_)
            | Hit::SettingsOpenConfig
            | Hit::TaskModalField(_)
            | Hit::TaskModalToggle(_)
            | Hit::TaskModalProject(_)
            | Hit::TaskModalKind(_)
            | Hit::TaskModalProfile(_)
            | Hit::TaskModalCreate
            | Hit::TaskModalCancel
            | Hit::PickerRow(_) => 12,
            Hit::SettingsStep { .. }
            | Hit::SettingsField(_)
            | Hit::SettingsChoice(_)
            | Hit::SettingsButton(_) => 13,
            Hit::SettingsMenu => 14,
            Hit::SettingsMenuItem(_) => 15,
            _ => 4,
        }
    }
}

/// Zona bajo el punto `(x, y)`. Si hay varias, gana la de mayor prioridad y, a
/// igual prioridad, la última agregada (la que se dibujó encima).
pub fn hit_test(hits: &[HitBox], x: f32, y: f32) -> Option<Hit> {
    hits.iter()
        .filter(|h| h.rect.contains(x, y))
        .map(|h| &h.hit)
        .max_by_key(|h| h.priority())
        .cloned()
}

/// Estado más urgente de un grupo de agentes: el que muestra el punto de un
/// tab o de un proyecto.
pub fn most_urgent(statuses: impl Iterator<Item = AgentStatus>) -> Option<AgentStatus> {
    statuses.max_by_key(|s| s.priority())
}

pub struct HitBox {
    pub rect: Rect,
    pub hit: Hit,
    pub tooltip: Option<String>,
}

/// Geometría vertical de la lista de proyectos en el panel lateral (expandido o rail).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectsLayout {
    pub list_top: f32,
    pub pitch: f32,
    pub item_h: f32,
    pub visible_count: usize,
}

/// Índice destino para un proyecto arrastrado según la posición `mouse_y`.
pub(crate) fn workspace_drag_target(
    mouse_y: f32,
    offset_y: f32,
    layout: ProjectsLayout,
) -> Option<usize> {
    if layout.visible_count < 2 || layout.pitch <= 0.0 {
        return None;
    }
    let last = layout.visible_count - 1;
    let max_y = layout.list_top + last as f32 * layout.pitch;
    let drag_y = (mouse_y - offset_y).clamp(layout.list_top, max_y);
    let center_y = drag_y + layout.item_h / 2.0;
    let idx = (((center_y - layout.list_top) / layout.pitch).floor() as isize)
        .clamp(0, last as isize) as usize;
    Some(idx)
}

pub struct AgentRow {
    pub pane: PaneId,
    pub name: String,
    pub title: Option<String>,
    pub task: Option<String>,
    pub status: AgentStatus,
    pub workspace: String,
    pub tab: usize,
    pub since: Instant,
    pub subagents: usize,
}

pub(crate) fn subagents_label(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 subagente".into()),
        n => Some(format!("{n} subagentes")),
    }
}

impl AgentRow {
    pub fn display_title(&self) -> Option<&str> {
        agent_row_title(self.task.as_deref(), self.title.as_deref())
    }
}

pub(crate) fn agent_row_title<'a>(
    task: Option<&'a str>,
    title: Option<&'a str>,
) -> Option<&'a str> {
    task.map(str::trim)
        .filter(|t| !t.is_empty())
        .or_else(|| title.map(str::trim).filter(|t| !t.is_empty()))
}

fn agent_title_from(
    agent_kind: &str,
    raw_title: Option<&str>,
    pane: PaneId,
    tab: &hw_core::Tab,
    ws_name: Option<&str>,
) -> Option<String> {
    let harness_name = display_name(agent_kind);
    let custom = tab
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(&harness_name));
    let cwd = tab.panes.get(&pane).map(|m| m.cwd.as_path());
    let chat = raw_title.and_then(|t| agent_chat_title(agent_kind, t, cwd, ws_name));
    if tab.tree.leaves().len() == 1 {
        custom.map(str::to_string).or(chat)
    } else {
        chat.or_else(|| custom.map(str::to_string))
    }
}

pub(crate) fn collect_agent_rows<'a>(
    session: &hw_core::Session,
    mut pane_agent: impl FnMut(PaneId) -> Option<(&'a crate::AgentUi, Option<&'a str>)>,
) -> Vec<AgentRow> {
    let mut rows = Vec::new();
    for w in &session.workspaces {
        for (task, ti, t) in w.all_tabs_with_context() {
            let task_title = task
                .map(|tk| tk.title.trim())
                .filter(|title| !title.is_empty());
            for p in t.tree.leaves() {
                if let Some((a, raw_title)) = pane_agent(p) {
                    rows.push(AgentRow {
                        pane: p,
                        name: display_name(&a.kind),
                        title: agent_title_from(&a.kind, raw_title, p, t, Some(&w.name)),
                        task: task_title.map(str::to_string),
                        status: a.status(),
                        workspace: w.name.clone(),
                        tab: ti,
                        since: a.since,
                        subagents: a.subagents.len(),
                    });
                }
            }
        }
    }
    rows
}

fn c(color: Color) -> Rgba {
    color.pack()
}

fn ca(color: Color, a: f32) -> Rgba {
    color.with_alpha(a).pack()
}

pub fn status_color(app: &App, s: AgentStatus) -> Color {
    match s {
        AgentStatus::Working => app.theme.working,
        AgentStatus::Blocked => app.theme.blocked,
        AgentStatus::Idle => app.theme.idle,
        AgentStatus::DoneUnseen => app.theme.done,
    }
}

fn spinner(now: Instant, start: Instant) -> char {
    const FRAMES: [char; 4] = ['◐', '◓', '◑', '◒'];
    let i = (now.duration_since(start).as_millis() / 250) as usize % 4;
    FRAMES[i]
}

fn elapsed(since: Instant) -> String {
    let s = since.elapsed().as_secs();
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m", s / 60)
    } else {
        format!("{}h", s / 3600)
    }
}

impl App {
    /// Ancho actual del panel lateral en puntos (animado).
    pub fn sidebar_pt(&self) -> f32 {
        let target = if self.session.sidebar_collapsed {
            RAIL_W
        } else {
            self.config.sidebar_width
        };
        match self.sidebar_anim {
            Some((from, start)) if self.config.animations => {
                let t = (start.elapsed().as_secs_f32() / 0.12).min(1.0);
                let e = 1.0 - (1.0 - t).powi(3);
                from + (target - from) * e
            }
            _ => target,
        }
    }

    pub fn animating(&self) -> bool {
        self.sidebar_anim
            .is_some_and(|(_, s)| s.elapsed().as_secs_f32() < 0.12)
            && self.config.animations
    }

    pub fn sidebar_rect(&self) -> Rect {
        let s = self.scale;
        let h = self.size.1 as f32;
        Rect::new(
            GAP * s,
            TITLE_H * s,
            self.sidebar_pt() * s,
            (h - TITLE_H * s - GAP * s).max(1.0),
        )
    }

    pub fn sidebar_is_rail(&self) -> bool {
        self.sidebar_pt() < (RAIL_W + self.config.sidebar_width) / 2.0
    }

    /// Geometría vertical de la lista de proyectos. Fuente única de verdad
    /// compartida por el dibujo del panel lateral y el arrastre de proyectos.
    pub fn projects_layout(&self, has_agents: bool) -> ProjectsLayout {
        let s = self.scale;
        let sb = self.sidebar_rect();
        let dash_offset = (SIDEBAR_ITEM_H + DASHBOARD_GAP) * s;
        if self.sidebar_is_rail() {
            let av = SIDEBAR_ITEM_H * s;
            let list_top = sb.y + 10.0 * s + dash_offset;
            let pitch = av + 10.0 * s;
            let bottom_reserve = if has_agents {
                av + 12.0 * s + 10.0 * s + 28.0 * s + 4.0 * s
            } else {
                av + 8.0 * s
            };
            let max_bottom = (sb.bottom() - bottom_reserve).max(list_top);
            let max_fit = ((max_bottom - list_top) / pitch).floor().max(0.0) as usize;
            ProjectsLayout {
                list_top,
                pitch,
                item_h: av,
                visible_count: self.session.workspaces.len().min(max_fit),
            }
        } else {
            let hh = self
                .renderer
                .as_ref()
                .map_or(14.0 * s, |r| r.text.ui_line(FontStyle::UiSmallBold).1);
            let list_top = sb.y + 12.0 * s + dash_offset + hh + 10.0 * s;
            let item_h = SIDEBAR_PROJECT_H * s;
            let pitch = item_h + 4.0 * s;
            let max_bottom = (sb.bottom() - 60.0 * s - 8.0 * s).max(list_top);
            let max_fit = ((max_bottom - list_top) / pitch).floor().max(0.0) as usize;
            ProjectsLayout {
                list_top,
                pitch,
                item_h,
                visible_count: self.session.workspaces.len().min(max_fit),
            }
        }
    }

    /// Rect del área de panes (px).
    pub fn main_rect(&self) -> Rect {
        let s = self.scale;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let x0 = (GAP + self.sidebar_pt() + GAP) * s;
        let y0 = TITLE_H * s;
        Rect::new(
            x0,
            y0,
            (w - x0 - GAP * s).max(1.0),
            (h - y0 - GAP * s).max(1.0),
        )
    }

    /// Rects (px) de los panes visibles del tab activo.
    pub fn visible_panes(&self) -> Vec<(PaneId, Rect)> {
        let Some(tab) = self.session.active_tab() else {
            return Vec::new();
        };
        let area = self.main_rect();
        if tab.zoomed {
            return vec![(tab.focused, area)];
        }
        tab.tree.layout(area, GAP * self.scale)
    }

    /// Área de celdas dentro de una isla. El sobrante (alto o ancho que no
    /// completa una celda) se reparte a ambos lados, como el "padding balance"
    /// de Ghostty, para no dejar una franja vacía abajo.
    pub fn content_rect(&self, island: Rect) -> Rect {
        let s = self.scale;
        let (cw, ch) = self.cell_metrics();
        let avail_w = (island.w - 2.0 * PAD_X * s).max(cw);
        let avail_h = (island.h - 2.0 * PAD_Y * s).max(ch);
        let cols = (avail_w / cw).floor().max(2.0);
        let lines = (avail_h / ch).floor().max(1.0);
        let extra_w = (avail_w - cols * cw).max(0.0);
        let extra_h = (avail_h - lines * ch).max(0.0);
        Rect::new(
            (island.x + PAD_X * s + extra_w / 2.0).floor(),
            (island.y + PAD_Y * s + extra_h / 2.0).floor(),
            cols * cw,
            lines * ch,
        )
    }

    pub fn agent_title_for(
        &self,
        pane: PaneId,
        tab: &hw_core::Tab,
        ws_name: Option<&str>,
    ) -> Option<String> {
        let pu = self.panes.get(&pane)?;
        let a = pu.agent.as_ref()?;
        agent_title_from(&a.kind, pu.title.as_deref(), pane, tab, ws_name)
    }

    pub fn agent_rows(&self) -> Vec<AgentRow> {
        collect_agent_rows(&self.session, |p| {
            let pu = self.panes.get(&p)?;
            let a = pu.agent.as_ref()?;
            Some((a, pu.title.as_deref()))
        })
    }

    /// Estado agregado de los agentes de un conjunto de panes.
    pub fn aggregate(&self, panes: impl Iterator<Item = PaneId>) -> Option<AgentStatus> {
        most_urgent(panes.filter_map(|p| {
            self.panes
                .get(&p)
                .and_then(|pu| pu.agent.as_ref())
                .map(|a| a.status())
        }))
    }

    pub fn build_scene(&mut self) -> Scene {
        let now = Instant::now();
        let s = self.scale;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let mut hits: Vec<HitBox> = Vec::new();
        let mut base = Layer::default();
        let mut overlay = Layer::default();
        let theme = self.theme.clone();
        let Some(renderer) = self.renderer.as_mut() else {
            return Scene::default();
        };
        let _ = &renderer;

        // Fondo de ventana.
        base.rect(0.0, 0.0, w, h, c(theme.window_bg));

        // ---------------------------------------------------- barra de título
        hits.push(HitBox {
            rect: Rect::new(0.0, 0.0, w, TITLE_H * s),
            hit: Hit::Titlebar,
            tooltip: None,
        });
        let tb = Rect::new(
            TRAFFIC_W * s,
            (TITLE_H * s - 26.0 * s) / 2.0,
            28.0 * s,
            26.0 * s,
        );
        self.draw_toggle_icon(&mut base, tb);
        hits.push(HitBox {
            rect: tb,
            hit: Hit::ToggleSidebar,
            tooltip: Some(if self.session.sidebar_collapsed {
                "Expandir panel (⌘B)".into()
            } else {
                "Minimizar panel (⌘B)".into()
            }),
        });

        let main = self.main_rect();
        let tabs_x0 = main.x.max(tb.right() + 10.0 * s);
        self.draw_tabs(&mut base, &mut hits, tabs_x0, w);

        // ---------------------------------------------------- panel lateral
        let sb = self.sidebar_rect();
        base.rounded(sb.x, sb.y, sb.w, sb.h, RADIUS * s, c(theme.sidebar_bg));
        if self.sidebar_is_rail() {
            self.draw_rail(&mut base, &mut hits, sb, now);
        } else {
            self.draw_sidebar(&mut base, &mut hits, sb, now);
        }

        // ---------------------------------------------------- panes
        let visible = self.visible_panes();
        let focused = self.session.focused_pane();
        let multi = visible.len() > 1;
        let nav = self.nav.is_some();
        for (pane, rect) in &visible {
            base.rounded(rect.x, rect.y, rect.w, rect.h, RADIUS * s, c(theme.term_bg));
            hits.push(HitBox {
                rect: *rect,
                hit: Hit::Pane(*pane),
                tooltip: None,
            });
            let is_focused = Some(*pane) == focused;
            self.draw_pane(&mut base, *pane, *rect, is_focused);
            if (multi || nav) && is_focused {
                base.bordered(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    RADIUS * s,
                    0,
                    if nav { 1.5 } else { 1.0 } * s,
                    ca(theme.accent, if nav { 0.9 } else { 0.55 }),
                );
            }
        }
        if let Some(tab) = self.session.active_tab()
            && !tab.zoomed
        {
            for d in tab.tree.dividers(main, GAP * s) {
                let grow = 2.0 * s;
                let r = Rect::new(
                    d.rect.x - grow,
                    d.rect.y - grow,
                    d.rect.w + 2.0 * grow,
                    d.rect.h + 2.0 * grow,
                );
                hits.push(HitBox {
                    rect: r,
                    hit: Hit::Divider {
                        path: d.path,
                        depth: d.depth,
                        dir: d.dir,
                        parent: d.parent,
                    },
                    tooltip: None,
                });
            }
        }
        if self.session.workspaces.is_empty() {
            self.draw_empty(&mut base, main);
        } else if let Some(screen) = self.session.screen {
            match screen {
                MainScreen::Review(_) => self.draw_review(&mut base, &mut hits, main),
                MainScreen::Files(_) => self.draw_tree(&mut base, &mut hits, main),
                MainScreen::Search(_) => self.draw_search(&mut base, &mut hits, main),
            }
        } else if self.session.dashboard {
            self.draw_task_list(&mut base, &mut hits, main);
        } else if let Some(ws) = self.session.active_workspace() {
            match ws.view {
                WorkspaceView::List => self.draw_task_list(&mut base, &mut hits, main),
                WorkspaceView::Task(id)
                    if ws.active_tab().is_none() || ws.showing_task_card() == Some(id) =>
                {
                    self.draw_task_detail(&mut base, &mut hits, main, id);
                }
                WorkspaceView::Principal if ws.active_tab().is_none() => {
                    let name = ws.name.clone();
                    let path = hw_core::paths::tildify(&ws.root);
                    self.draw_empty_workspace(&mut base, &mut hits, main, &name, &path);
                }
                _ => {}
            }
        }

        // ---------------------------------------------------- overlays
        if let Some(pane) = self.find.as_ref().map(|b| b.pane)
            && let Some((_, island)) = visible.iter().find(|(p, _)| *p == pane)
        {
            self.draw_find_bar(&mut overlay, &mut hits, *island);
        }
        // Con un campo de texto abierto, el preedit se dibuja en el campo.
        if self.tab_edit.is_none()
            && self.task_modal.is_none()
            && self.note_editor.is_none()
            && self.picker.is_none()
            && self.find.is_none()
            && self.search.is_none()
            && self.settings.is_none()
            && !self.keyboard_captured()
            && let Some(text) = self.preedit.clone()
            && let Some(fp) = focused
        {
            self.draw_preedit(&mut overlay, fp, &visible, &text);
        }
        if nav {
            self.draw_hints(&mut overlay, &hits);
            self.draw_nav_pill(&mut overlay);
        }
        let mut layers = vec![base, overlay];
        if self.settings.is_some() {
            let mut modal = Layer::default();
            self.draw_settings(&mut modal, &mut hits);
            layers.push(modal);
            let mut menu = Layer::default();
            self.draw_settings_menu(&mut menu, &mut hits);
            layers.push(menu);
        } else if self.task_modal.is_some() {
            let mut modal = Layer::default();
            self.draw_task_modal(&mut modal, &mut hits);
            layers.push(modal);
        } else if self.note_editor.is_some() {
            let mut modal = Layer::default();
            self.draw_note_editor(&mut modal, &mut hits);
            layers.push(modal);
        } else if self.picker.is_some() {
            let mut modal = Layer::default();
            self.draw_picker(&mut modal, &mut hits);
            layers.push(modal);
        } else if self.shortcuts.is_some() {
            let mut modal = Layer::default();
            self.draw_shortcuts(&mut modal, &mut hits);
            layers.push(modal);
        }
        if let Some(toast) = &self.toast
            && toast.until > now
        {
            let msg = toast.msg.clone();
            let accent = toast.accent;
            if self.settings.is_some()
                || self.task_modal.is_some()
                || self.note_editor.is_some()
                || self.picker.is_some()
                || self.shortcuts.is_some()
            {
                let mut top = Layer::default();
                self.draw_toast(&mut top, main, &msg, accent);
                layers.push(top);
            } else {
                self.draw_toast(layers.last_mut().expect("overlay"), main, &msg, accent);
            }
        }
        // Tooltip del elemento bajo el mouse (suprimido durante arrastres).
        let (mx, my) = self.mouse;
        if !self.is_pressing()
            && let Some(hb) = hits.iter().rev().find(|hb| hb.rect.contains(mx, my))
            && let Some(tip) = hb.tooltip.clone()
        {
            self.draw_tooltip(layers.last_mut().expect("overlay"), hb.rect, &tip, false);
        }
        // Destino real del hipervínculo OSC 8 bajo el mouse (con ⌘), debajo de la celda.
        if let Some(lh) = self.link_hover.clone()
            && !self.is_pressing()
            && let Some((_, island)) = visible.iter().find(|(p, _)| *p == lh.pane)
        {
            let content = self.content_rect(*island);
            let (cw, ch) = self.cell_metrics();
            let anchor = Rect::new(
                content.x + lh.cell.1 as f32 * cw,
                content.y + lh.cell.0 as f32 * ch,
                cw,
                ch,
            );
            self.draw_tooltip(
                layers.last_mut().expect("overlay"),
                anchor,
                &crate::links::tooltip(&lh.uri),
                true,
            );
        }

        self.hits = hits;
        Scene { layers }
    }

    fn ts(&mut self) -> &mut hw_render::TextSystem {
        &mut self.renderer.as_mut().expect("renderer").text
    }

    fn hovered(&self, r: Rect) -> bool {
        r.contains(self.mouse.0, self.mouse.1)
    }

    fn draw_toggle_icon(&mut self, l: &mut Layer, r: Rect) {
        let s = self.scale;
        let t = &self.theme;
        if self.hovered(r) {
            l.rounded(r.x, r.y, r.w, r.h, 6.0 * s, c(t.hover_bg));
        }
        let iw = 16.0 * s;
        let ih = 13.0 * s;
        let x = (r.x + (r.w - iw) / 2.0).round();
        let y = (r.y + (r.h - ih) / 2.0).round();
        let color = if self.hovered(r) {
            c(t.text_bright)
        } else {
            c(t.text_dim)
        };
        let th = (1.5 * s).round();
        l.bordered(x, y, iw, ih, 3.0 * s, 0, th, color);
        let bar = if self.session.sidebar_collapsed {
            4.0
        } else {
            6.0
        } * s;
        l.rect(x + bar, y, th, ih, color);
        if !self.session.sidebar_collapsed {
            l.rounded(
                x + th,
                y + th,
                bar - th,
                ih - 2.0 * th,
                1.0 * s,
                ca(self.theme.text_dim, 0.5),
            );
        }
    }

    fn draw_plus(&self, l: &mut Layer, r: Rect, color: Rgba) {
        let s = self.scale;
        let len = 10.0 * s;
        let th = (1.5 * s).round();
        let (cx, cy) = r.center();
        l.rect(
            (cx - len / 2.0).round(),
            (cy - th / 2.0).round(),
            len,
            th,
            color,
        );
        l.rect(
            (cx - th / 2.0).round(),
            (cy - len / 2.0).round(),
            th,
            len,
            color,
        );
    }

    fn dot(&self, l: &mut Layer, cx: f32, cy: f32, d: f32, color: Color, ring: Option<Color>) {
        let s = self.scale;
        if let Some(ring) = ring {
            let rr = d + 4.0 * s;
            l.rounded(cx - rr / 2.0, cy - rr / 2.0, rr, rr, rr / 2.0, c(ring));
        }
        l.rounded(cx - d / 2.0, cy - d / 2.0, d, d, d / 2.0, c(color));
    }

    fn draw_pane(&mut self, l: &mut Layer, pane: PaneId, island: Rect, focused: bool) {
        let content = self.content_rect(island);
        self.ensure_spawned(pane, content);
        let window_focused = self.window_focused;
        let scale = self.scale;
        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        let ts = &mut renderer.text;
        let m = ts.metrics;
        let generation = ts.generation();
        let Some(pu) = self.panes.get_mut(&pane) else {
            return;
        };
        let ox = content.x.round();
        let oy = content.y.round();
        if !pu.dirty
            && pu
                .cache
                .is_valid(ox, oy, focused, window_focused, generation)
        {
            pu.cache.emit(l);
            self.draw_find_spans(l, pane, ox, oy);
            return;
        }
        let ctx = Ctx {
            theme: &self.theme,
            palette: &self.palette,
            cell_w: m.width,
            cell_h: m.height,
            baseline: m.baseline,
            underline_pos: m.underline_pos,
            underline_th: m.underline_thickness,
            scale,
        };
        {
            let wait = Instant::now();
            let mut term = pu.handle.term.lock();
            let waited = wait.elapsed().as_micros() as u64;
            self.stats.record_lock_wait(waited);
            term_view::update(
                &mut pu.cache,
                ts,
                &mut term,
                ox,
                oy,
                &ctx,
                focused,
                window_focused,
                generation,
            );
            // El caché cambió (salida, desplazamiento o geometría): la actual,
            // el cursor y el origen de la búsqueda se corrigen por la salida
            // nueva o el resize, y los tramos resaltados se recalculan ahora,
            // bajo el mismo lock.
            if let Some(bar) = self.find.as_mut().filter(|b| b.pane == pane) {
                bar.sync(&term, pu.scrollback);
                bar.refresh_spans(&term);
            }
        }
        pu.dirty = false;
        pu.cache.emit(l);
        self.draw_find_spans(l, pane, ox, oy);
    }

    fn draw_empty(&mut self, l: &mut Layer, main: Rect) {
        let s = self.scale;
        let t = self.theme.clone();
        l.rounded(main.x, main.y, main.w, main.h, RADIUS * s, c(t.term_bg));
        let lines = [
            "Heavyweight",
            "⌘N  nuevo espacio de trabajo",
            "⌘T  nueva terminal",
        ];
        let mut y = main.y + main.h / 2.0 - 40.0 * s;
        for (i, line) in lines.iter().enumerate() {
            let style = if i == 0 {
                FontStyle::UiBold
            } else {
                FontStyle::Ui
            };
            let ts = self.ts();
            let w = ts.measure(line, style);
            l.text(
                ts,
                line,
                main.x + (main.w - w) / 2.0,
                y,
                style,
                c(if i == 0 { t.text_bright } else { t.text_dim }),
                main.w,
            );
            y += 26.0 * s;
        }
    }

    pub(super) fn shortcut_line(&self, action: Action, label: &str) -> String {
        match self.keymap.chord_for(action) {
            Some(c) => format!("{}  {label}", c.to_symbols()),
            None => label.to_string(),
        }
    }

    fn draw_empty_workspace(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        main: Rect,
        name: &str,
        path: &str,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        l.rounded(main.x, main.y, main.w, main.h, RADIUS * s, c(t.term_bg));
        let new_line = self.shortcut_line(Action::NewTab, "nueva terminal");
        let close_line = self.shortcut_line(Action::CloseProject, "quitar proyecto");
        let max_w = (main.w - 32.0 * s).max(1.0);
        let (bold_a, bold_lh, small_a, small_lh, ui_a, ui_lh, name_w, path_w, new_w, close_w) = {
            let ts = self.ts();
            let (ba, blh) = ts.ui_line(FontStyle::UiBold);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let nw = ts.measure(name, FontStyle::UiBold);
            let pw = ts.measure(path, FontStyle::UiSmall);
            let ntw = ts.measure(&new_line, FontStyle::Ui);
            let cw = ts.measure(&close_line, FontStyle::Ui);
            (ba, blh, sa, slh, ua, ulh, nw, pw, ntw, cw)
        };
        let btn_h = (ui_lh + 10.0 * s).round();
        let btn_w = (new_w + 24.0 * s).min(max_w).round();
        let total_h = bold_lh + 4.0 * s + small_lh + 18.0 * s + btn_h + 8.0 * s + ui_lh;
        let mut y = (main.y + (main.h - total_h) / 2.0).round();

        let name_x = main.x + (main.w - name_w.min(max_w)) / 2.0;
        let path_x = main.x + (main.w - path_w.min(max_w)) / 2.0;
        {
            let ts = self.ts();
            l.text(
                ts,
                name,
                name_x,
                (y + bold_a).round(),
                FontStyle::UiBold,
                c(t.text_bright),
                max_w,
            );
            y += bold_lh + 4.0 * s;
            l.text(
                ts,
                path,
                path_x,
                (y + small_a).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                max_w,
            );
        }
        y += small_lh + 18.0 * s;

        let btn = Rect::new(
            (main.x + (main.w - btn_w) / 2.0).round(),
            y.round(),
            btn_w,
            btn_h,
        );
        let hovered = self.settings.is_none() && self.hovered(btn);
        if hovered {
            l.rounded(btn.x, btn.y, btn.w, btn.h, 7.0 * s, c(t.hover_bg));
        }
        hits.push(HitBox {
            rect: btn,
            hit: Hit::NewTab,
            tooltip: None,
        });
        let new_max = (btn.w - 16.0 * s).max(1.0);
        let new_x = btn.x + (btn.w - new_w.min(new_max)) / 2.0;
        let close_x = main.x + (main.w - close_w.min(max_w)) / 2.0;
        let close_y = btn.bottom() + 8.0 * s;
        let ts = self.ts();
        l.text(
            ts,
            &new_line,
            new_x,
            (btn.y + (btn.h - ui_lh) / 2.0 + ui_a).round(),
            FontStyle::Ui,
            c(if hovered { t.text_bright } else { t.text_dim }),
            new_max,
        );
        l.text(
            ts,
            &close_line,
            close_x,
            (close_y + ui_a).round(),
            FontStyle::Ui,
            c(t.text_dim),
            max_w,
        );
    }
}

#[cfg(test)]
mod tests {
    use hw_core::{AgentStatus, PaneId, Rect, SplitDir};

    use super::{Hit, HitBox, ProjectsLayout, hit_test, most_urgent, workspace_drag_target};

    fn hb(x: f32, y: f32, w: f32, h: f32, hit: Hit) -> HitBox {
        HitBox {
            rect: Rect::new(x, y, w, h),
            hit,
            tooltip: None,
        }
    }

    #[test]
    fn hit_test_prefers_buttons_and_the_topmost() {
        let divider = Hit::Divider {
            path: 0,
            depth: 0,
            dir: SplitDir::Horizontal,
            parent: Rect::new(0.0, 40.0, 200.0, 100.0),
        };
        let hits = vec![
            hb(0.0, 0.0, 200.0, 40.0, Hit::Titlebar),
            hb(10.0, 5.0, 80.0, 30.0, Hit::Tab(0)),
            hb(70.0, 10.0, 16.0, 16.0, Hit::CloseTab(0)),
            hb(0.0, 40.0, 100.0, 100.0, Hit::Pane(PaneId(1))),
            hb(100.0, 40.0, 100.0, 100.0, Hit::Pane(PaneId(2))),
            hb(96.0, 40.0, 8.0, 100.0, divider.clone()),
            hb(130.0, 45.0, 60.0, 20.0, Hit::FindBar),
            hb(170.0, 47.0, 16.0, 16.0, Hit::FindRegex),
        ];
        // La barra de búsqueda tapa el pane, y su botón ".*" a la barra.
        assert_eq!(hit_test(&hits, 140.0, 50.0), Some(Hit::FindBar));
        assert_eq!(hit_test(&hits, 175.0, 50.0), Some(Hit::FindRegex));
        assert_eq!(hit_test(&hits, 140.0, 70.0), Some(Hit::Pane(PaneId(2))));
        assert_eq!(hit_test(&hits, 150.0, 20.0), Some(Hit::Titlebar));
        assert_eq!(hit_test(&hits, 20.0, 20.0), Some(Hit::Tab(0)));
        assert_eq!(hit_test(&hits, 75.0, 15.0), Some(Hit::CloseTab(0)));
        assert_eq!(hit_test(&hits, 50.0, 80.0), Some(Hit::Pane(PaneId(1))));
        assert_eq!(hit_test(&hits, 101.0, 80.0), Some(divider));
        assert_eq!(hit_test(&hits, 300.0, 80.0), None);
        // A igual prioridad gana la última agregada.
        let stacked = vec![
            hb(0.0, 0.0, 50.0, 50.0, Hit::Agent(PaneId(1))),
            hb(0.0, 0.0, 50.0, 50.0, Hit::Agent(PaneId(2))),
        ];
        assert_eq!(hit_test(&stacked, 10.0, 10.0), Some(Hit::Agent(PaneId(2))));

        // El modal de configuración tapa los panes y controles debajo:
        // interruptor/botón > tarjeta > fondo > todo lo demás.
        let mut with_modal = hits;
        with_modal.push(hb(0.0, 0.0, 200.0, 140.0, Hit::SettingsBackdrop));
        with_modal.push(hb(30.0, 20.0, 140.0, 100.0, Hit::SettingsCard));
        with_modal.push(hb(
            35.0,
            25.0,
            40.0,
            20.0,
            Hit::SettingsSection(crate::settings::Section::Agents),
        ));
        with_modal.push(hb(40.0, 50.0, 120.0, 20.0, Hit::SettingsRow(2)));
        with_modal.push(hb(100.0, 95.0, 60.0, 18.0, Hit::SettingsOpenConfig));
        assert_eq!(
            hit_test(&with_modal, 10.0, 80.0),
            Some(Hit::SettingsBackdrop)
        );
        assert_eq!(
            hit_test(&with_modal, 175.0, 50.0),
            Some(Hit::SettingsBackdrop)
        );
        assert_eq!(hit_test(&with_modal, 100.0, 30.0), Some(Hit::SettingsCard));
        assert_eq!(
            hit_test(&with_modal, 50.0, 30.0),
            Some(Hit::SettingsSection(crate::settings::Section::Agents))
        );
        assert_eq!(hit_test(&with_modal, 80.0, 60.0), Some(Hit::SettingsRow(2)));
        assert_eq!(
            hit_test(&with_modal, 120.0, 100.0),
            Some(Hit::SettingsOpenConfig)
        );
        assert!(!Hit::SettingsBackdrop.is_button());
        assert!(!Hit::SettingsCard.is_button());
        assert!(Hit::SettingsSection(crate::settings::Section::Agents).is_button());
        assert!(Hit::SettingsRow(0).is_button());
        assert!(Hit::SettingsOpenConfig.is_button());
    }

    #[test]
    fn hit_test_task_modal_layers_and_buttons() {
        use crate::task_modal::ModalFocus;

        let hits = vec![
            hb(0.0, 0.0, 200.0, 140.0, Hit::Pane(PaneId(1))),
            hb(0.0, 0.0, 200.0, 140.0, Hit::TaskModalBackdrop),
            hb(20.0, 10.0, 160.0, 120.0, Hit::TaskModalCard),
            hb(30.0, 18.0, 80.0, 10.0, Hit::TaskModalProject(1)),
            hb(120.0, 18.0, 40.0, 10.0, Hit::TaskModalKind(1)),
            hb(
                30.0,
                30.0,
                140.0,
                20.0,
                Hit::TaskModalField(ModalFocus::Title),
            ),
            hb(
                30.0,
                55.0,
                140.0,
                30.0,
                Hit::TaskModalField(ModalFocus::Description),
            ),
            hb(
                30.0,
                90.0,
                140.0,
                16.0,
                Hit::TaskModalToggle(ModalFocus::Launch),
            ),
            hb(80.0, 110.0, 40.0, 16.0, Hit::TaskModalCancel),
            hb(125.0, 110.0, 45.0, 16.0, Hit::TaskModalCreate),
        ];
        assert_eq!(hit_test(&hits, 5.0, 5.0), Some(Hit::TaskModalBackdrop));
        assert_eq!(hit_test(&hits, 25.0, 15.0), Some(Hit::TaskModalCard));
        assert_eq!(hit_test(&hits, 50.0, 22.0), Some(Hit::TaskModalProject(1)));
        assert_eq!(hit_test(&hits, 130.0, 22.0), Some(Hit::TaskModalKind(1)));
        assert_eq!(
            hit_test(&hits, 50.0, 40.0),
            Some(Hit::TaskModalField(ModalFocus::Title))
        );
        assert_eq!(
            hit_test(&hits, 50.0, 70.0),
            Some(Hit::TaskModalField(ModalFocus::Description))
        );
        assert_eq!(
            hit_test(&hits, 50.0, 95.0),
            Some(Hit::TaskModalToggle(ModalFocus::Launch))
        );
        assert_eq!(hit_test(&hits, 90.0, 115.0), Some(Hit::TaskModalCancel));
        assert_eq!(hit_test(&hits, 140.0, 115.0), Some(Hit::TaskModalCreate));
        assert!(!Hit::TaskModalBackdrop.is_button());
        assert!(!Hit::TaskModalCard.is_button());
        assert!(!Hit::TaskModalField(ModalFocus::Title).is_button());
        assert!(!Hit::TaskModalField(ModalFocus::Description).is_button());
        assert!(Hit::TaskModalToggle(ModalFocus::Launch).is_button());
        assert!(Hit::TaskModalProject(1).is_button());
        assert!(Hit::TaskModalKind(1).is_button());
        assert!(Hit::TaskModalCancel.is_button());
        assert!(Hit::TaskModalCreate.is_button());
    }

    #[test]
    fn hit_test_elige_project_git_sobre_la_linea_y_workspace_en_el_resto() {
        let hits = vec![
            hb(10.0, 50.0, 180.0, 44.0, Hit::Workspace(0)),
            hb(50.0, 72.0, 140.0, 18.0, Hit::ProjectGit(0)),
        ];
        assert_eq!(hit_test(&hits, 80.0, 80.0), Some(Hit::ProjectGit(0)));
        assert_eq!(hit_test(&hits, 80.0, 60.0), Some(Hit::Workspace(0)));
        assert_eq!(hit_test(&hits, 25.0, 80.0), Some(Hit::Workspace(0)));
        assert!(Hit::ProjectGit(0).is_button());
    }

    #[test]
    fn hit_test_editor_de_comentarios_tapa_el_fondo() {
        let hits = vec![
            hb(0.0, 0.0, 200.0, 140.0, Hit::ReviewDiff),
            hb(0.0, 0.0, 200.0, 140.0, Hit::NoteBackdrop),
            hb(20.0, 10.0, 160.0, 120.0, Hit::NoteCard),
        ];
        assert_eq!(hit_test(&hits, 5.0, 5.0), Some(Hit::NoteBackdrop));
        assert_eq!(hit_test(&hits, 40.0, 40.0), Some(Hit::NoteCard));
        assert!(!Hit::NoteBackdrop.is_button());
        assert!(!Hit::NoteCard.is_button());
    }

    #[test]
    fn hit_test_picker_capas_y_botones() {
        let hits = vec![
            hb(0.0, 0.0, 200.0, 140.0, Hit::Pane(PaneId(1))),
            hb(130.0, 10.0, 60.0, 20.0, Hit::FindRegex),
            hb(0.0, 0.0, 200.0, 140.0, Hit::PickerBackdrop),
            hb(20.0, 10.0, 160.0, 120.0, Hit::PickerCard),
            hb(28.0, 40.0, 144.0, 24.0, Hit::PickerRow(0)),
            hb(28.0, 64.0, 144.0, 24.0, Hit::PickerRow(1)),
        ];
        assert_eq!(hit_test(&hits, 5.0, 5.0), Some(Hit::PickerBackdrop));
        assert_eq!(hit_test(&hits, 190.0, 20.0), Some(Hit::PickerBackdrop));
        assert_eq!(hit_test(&hits, 25.0, 20.0), Some(Hit::PickerCard));
        assert_eq!(hit_test(&hits, 150.0, 20.0), Some(Hit::PickerCard));
        assert_eq!(hit_test(&hits, 50.0, 50.0), Some(Hit::PickerRow(0)));
        assert_eq!(hit_test(&hits, 50.0, 70.0), Some(Hit::PickerRow(1)));
        assert!(!Hit::PickerBackdrop.is_button());
        assert!(!Hit::PickerCard.is_button());
        assert!(Hit::PickerRow(0).is_button());
    }

    #[test]
    fn most_urgent_status_wins() {
        use AgentStatus::*;
        assert_eq!(most_urgent([].into_iter()), None);
        assert_eq!(most_urgent([Idle, Working].into_iter()), Some(Working));
        assert_eq!(
            most_urgent([Working, DoneUnseen, Idle].into_iter()),
            Some(DoneUnseen)
        );
        assert_eq!(
            most_urgent([DoneUnseen, Blocked, Working].into_iter()),
            Some(Blocked)
        );
    }

    #[test]
    fn workspace_drag_target_tracks_slots_and_clamps() {
        let layout = ProjectsLayout {
            list_top: 100.0,
            pitch: 34.0,
            item_h: 30.0,
            visible_count: 4,
        };
        // Agarre al centro de la fila 1 (y=134..164, centro=149, offset=15).
        assert_eq!(workspace_drag_target(149.0, 15.0, layout), Some(1));
        // Al subir pasando el borde entre 0 y 1 (y=134) salta a 0.
        assert_eq!(workspace_drag_target(133.0, 15.0, layout), Some(0));
        // Al bajar hacia fila 2 y 3.
        assert_eq!(workspace_drag_target(169.0, 15.0, layout), Some(2));
        assert_eq!(workspace_drag_target(210.0, 15.0, layout), Some(3));
        // Límites fuera de la lista se sujetan a 0 y last.
        assert_eq!(workspace_drag_target(0.0, 15.0, layout), Some(0));
        assert_eq!(workspace_drag_target(999.0, 15.0, layout), Some(3));
        // Con menos de 2 proyectos no hay reordenamiento.
        let single = ProjectsLayout {
            visible_count: 1,
            ..layout
        };
        assert_eq!(workspace_drag_target(115.0, 15.0, single), None);
    }

    #[test]
    fn agent_row_title_prioriza_titulo_de_tarea_no_vacio() {
        use super::agent_row_title;

        assert_eq!(
            agent_row_title(Some("Arreglar login"), Some("Refactor auth")),
            Some("Arreglar login")
        );
        assert_eq!(
            agent_row_title(Some("  Arreglar login  "), None),
            Some("Arreglar login")
        );
        assert_eq!(
            agent_row_title(Some(""), Some("Refactor auth")),
            Some("Refactor auth")
        );
        assert_eq!(
            agent_row_title(Some("   "), Some("Refactor auth")),
            Some("Refactor auth")
        );
        assert_eq!(agent_row_title(Some(""), None), None);
        assert_eq!(
            agent_row_title(None, Some("Refactor auth")),
            Some("Refactor auth")
        );
        assert_eq!(agent_row_title(None, Some("  ")), None);
        assert_eq!(agent_row_title(None, None), None);
    }

    #[test]
    fn collect_agent_rows_distingue_principal_y_tareas() {
        use std::collections::HashMap;
        use std::path::PathBuf;
        use std::time::Instant;

        use hw_core::{AgentState, Session};

        use super::collect_agent_rows;
        use crate::AgentUi;

        let mut session = Session::new();
        let p_principal_chat = session.add_workspace(PathBuf::from("/tmp/repo"));
        let p_principal_plain = session.add_tab(PathBuf::from("/tmp/repo")).unwrap();
        let _p_shell = session.add_tab(PathBuf::from("/tmp/repo")).unwrap();

        let t_named = session
            .add_task("Arreglar login".into(), String::new(), 10)
            .unwrap();
        let p_task_named_0 = session
            .add_task_tab(t_named, PathBuf::from("/tmp/wt/login"))
            .unwrap();
        let p_task_named_1 = session
            .add_task_tab(t_named, PathBuf::from("/tmp/wt/login"))
            .unwrap();
        let loc = session.locate(p_task_named_0).unwrap();
        session.tab_at_mut(loc).unwrap().name = Some("API".into());

        let t_empty = session.add_task("   ".into(), String::new(), 20).unwrap();
        let p_task_empty_chat = session
            .add_task_tab(t_empty, PathBuf::from("/tmp/wt/empty"))
            .unwrap();
        let p_task_empty_plain = session
            .add_task_tab(t_empty, PathBuf::from("/tmp/wt/empty"))
            .unwrap();

        let now = Instant::now();
        let mk = |kind: &str, state: AgentState| AgentUi {
            kind: kind.into(),
            state,
            reported: true,
            since: now,
            unseen: false,
            worked: state == AgentState::Working,
            subagents: std::collections::HashSet::new(),
        };
        let agents: HashMap<PaneId, (AgentUi, Option<&str>)> = HashMap::from([
            (
                p_principal_chat,
                (mk("claude", AgentState::Working), Some("✳ Revisar tests")),
            ),
            (p_principal_plain, (mk("codex", AgentState::Idle), None)),
            (
                p_task_named_0,
                (mk("claude", AgentState::Working), Some("✳ Chat interno")),
            ),
            (p_task_named_1, (mk("claude", AgentState::Blocked), None)),
            (
                p_task_empty_chat,
                (mk("claude", AgentState::Idle), Some("✳ Fallback chat")),
            ),
            (p_task_empty_plain, (mk("claude", AgentState::Idle), None)),
        ]);

        let rows = collect_agent_rows(&session, |p| agents.get(&p).map(|(a, raw)| (a, *raw)));

        assert_eq!(rows.len(), 6);

        assert_eq!(rows[0].pane, p_principal_chat);
        assert_eq!(rows[0].workspace, "repo");
        assert_eq!(rows[0].tab, 0);
        assert_eq!(rows[0].task, None);
        assert_eq!(rows[0].title.as_deref(), Some("Revisar tests"));
        assert_eq!(rows[0].display_title(), Some("Revisar tests"));

        assert_eq!(rows[1].pane, p_principal_plain);
        assert_eq!(rows[1].tab, 1);
        assert_eq!(rows[1].task, None);
        assert_eq!(rows[1].title, None);
        assert_eq!(rows[1].display_title(), None);

        assert_eq!(rows[2].pane, p_task_named_0);
        assert_eq!(rows[2].tab, 0);
        assert_eq!(rows[2].task.as_deref(), Some("Arreglar login"));
        assert_eq!(rows[2].title.as_deref(), Some("API"));
        assert_eq!(rows[2].display_title(), Some("Arreglar login"));

        assert_eq!(rows[3].pane, p_task_named_1);
        assert_eq!(rows[3].tab, 1);
        assert_eq!(rows[3].task.as_deref(), Some("Arreglar login"));
        assert_eq!(rows[3].title, None);
        assert_eq!(rows[3].display_title(), Some("Arreglar login"));

        assert_eq!(rows[4].pane, p_task_empty_chat);
        assert_eq!(rows[4].tab, 0);
        assert_eq!(rows[4].task, None);
        assert_eq!(rows[4].title.as_deref(), Some("Fallback chat"));
        assert_eq!(rows[4].display_title(), Some("Fallback chat"));

        assert_eq!(rows[5].pane, p_task_empty_plain);
        assert_eq!(rows[5].tab, 1);
        assert_eq!(rows[5].task, None);
        assert_eq!(rows[5].title, None);
        assert_eq!(rows[5].display_title(), None);
    }

    #[test]
    fn subagents_label_formatea_cantidad() {
        use super::subagents_label;

        assert_eq!(subagents_label(0), None);
        assert_eq!(subagents_label(1).as_deref(), Some("1 subagente"));
        assert_eq!(subagents_label(2).as_deref(), Some("2 subagentes"));
        assert_eq!(subagents_label(3).as_deref(), Some("3 subagentes"));
    }
}
