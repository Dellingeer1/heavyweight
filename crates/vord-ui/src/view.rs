//! Construcción de la escena: barra de título con tabs, panel lateral
//! (expandido o rail de iconos), panes como "islas" y overlays.

use std::path::Path;
use std::time::Instant;

use vord_core::agent::display_name;
use vord_core::theme::Color;
use vord_core::{AgentStatus, PaneId, Rect, SplitDir, WorkspaceId};
use vord_render::{FontStyle, Layer, Rgba, Scene};

use crate::App;
use crate::term_view::{self, Ctx};

pub const TITLE_H: f32 = 38.0;
pub const GAP: f32 = 6.0;
pub const RADIUS: f32 = 10.0;
pub const RAIL_W: f32 = 52.0;
pub const PAD_X: f32 = 10.0;
pub const PAD_Y: f32 = 6.0;
const TRAFFIC_W: f32 = 78.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    ToggleSidebar,
    NewProject,
    Workspace(usize),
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
}

impl Hit {
    pub fn is_button(&self) -> bool {
        !matches!(self, Hit::Pane(_) | Hit::Titlebar | Hit::Divider { .. })
    }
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

struct WsItem {
    id: WorkspaceId,
    idx: usize,
    name: String,
    initials: String,
    panes: Vec<PaneId>,
    ntabs: usize,
}

/// Fila de la lista de agentes.
pub struct AgentRow {
    pub pane: PaneId,
    pub name: String,
    /// Título del chat (vía OSC 0/2) o nombre manual del tab, si existe.
    pub title: Option<String>,
    pub status: AgentStatus,
    pub workspace: String,
    pub tab: usize,
    pub since: Instant,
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
        if self.sidebar_is_rail() {
            let av = 30.0 * s;
            let list_top = sb.y + 10.0 * s;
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
            let list_top = sb.y + 12.0 * s + hh + 10.0 * s;
            let pitch = 34.0 * s;
            let item_h = pitch - 4.0 * s;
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

    /// Título útil para un pane con agente: nombre manual del tab (prioritario
    /// si el tab tiene un solo pane) o título de chat emitido por el harness vía
    /// OSC 0/2. Devuelve `None` si no hay título propio (p. ej. Antigravity).
    pub fn agent_title_for(
        &self,
        pane: PaneId,
        tab: &vord_core::Tab,
        ws_name: Option<&str>,
    ) -> Option<String> {
        let pu = self.panes.get(&pane)?;
        let a = pu.agent.as_ref()?;
        let harness_name = display_name(&a.kind);
        let custom = tab
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(&harness_name));
        let cwd = tab.panes.get(&pane).map(|m| m.cwd.as_path());
        let chat = pu
            .title
            .as_deref()
            .and_then(|t| agent_chat_title(&a.kind, t, cwd, ws_name));
        if tab.tree.leaves().len() == 1 {
            custom.map(str::to_string).or(chat)
        } else {
            chat.or_else(|| custom.map(str::to_string))
        }
    }

    pub fn agent_rows(&self) -> Vec<AgentRow> {
        let mut rows = Vec::new();
        for w in &self.session.workspaces {
            for (ti, t) in w.tabs.iter().enumerate() {
                for p in t.tree.leaves() {
                    if let Some(a) = self.panes.get(&p).and_then(|pu| pu.agent.as_ref()) {
                        rows.push(AgentRow {
                            pane: p,
                            name: display_name(&a.kind),
                            title: self.agent_title_for(p, t, Some(&w.name)),
                            status: a.status(),
                            workspace: w.name.clone(),
                            tab: ti,
                            since: a.since,
                        });
                    }
                }
            }
        }
        rows
    }

    /// Estado agregado de los agentes de un conjunto de panes.
    pub fn aggregate(&self, panes: impl Iterator<Item = PaneId>) -> Option<AgentStatus> {
        panes
            .filter_map(|p| {
                self.panes
                    .get(&p)
                    .and_then(|pu| pu.agent.as_ref())
                    .map(|a| a.status())
            })
            .max_by_key(|s| s.priority())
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
        for (pane, rect) in &visible {
            base.rounded(rect.x, rect.y, rect.w, rect.h, RADIUS * s, c(theme.term_bg));
            hits.push(HitBox {
                rect: *rect,
                hit: Hit::Pane(*pane),
                tooltip: None,
            });
            let is_focused = Some(*pane) == focused;
            self.draw_pane(&mut base, *pane, *rect, is_focused);
            if multi && is_focused {
                base.bordered(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    RADIUS * s,
                    0,
                    1.0 * s,
                    ca(theme.accent, 0.55),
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
        }

        // ---------------------------------------------------- overlays
        if self.tab_edit.is_none()
            && let Some(text) = self.preedit.clone()
            && let Some(fp) = focused
        {
            self.draw_preedit(&mut overlay, fp, &visible, &text);
        }
        if let Some(toast) = &self.toast
            && toast.until > now
        {
            let msg = toast.msg.clone();
            let accent = toast.accent;
            self.draw_toast(&mut overlay, main, &msg, accent);
        }
        // Tooltip del elemento bajo el mouse (suprimido durante arrastres).
        let (mx, my) = self.mouse;
        if !self.is_pressing()
            && let Some(hb) = hits.iter().rev().find(|hb| hb.rect.contains(mx, my))
            && let Some(tip) = hb.tooltip.clone()
        {
            self.draw_tooltip(&mut overlay, hb.rect, &tip, false);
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
            self.draw_tooltip(&mut overlay, anchor, &crate::links::tooltip(&lh.uri), true);
        }

        self.hits = hits;
        Scene {
            layers: vec![base, overlay],
        }
    }

    fn ts(&mut self) -> &mut vord_render::TextSystem {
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

    fn draw_tabs(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, x0: f32, win_w: f32) {
        let s = self.scale;
        let t = self.theme.clone();
        let Some(ws_idx) = (!self.session.workspaces.is_empty()).then_some(self.session.active)
        else {
            return;
        };
        let ws = self.session.workspaces[ws_idx].clone();
        let edit_state = self
            .tab_edit
            .as_ref()
            .filter(|e| e.workspace == ws_idx)
            .cloned();
        let preedit = self.preedit.clone();
        let pill_h = 26.0 * s;
        let y = ((TITLE_H * s - pill_h) / 2.0).round();
        let mut x = x0;
        let (ascent, line_h) = self.ts().ui_line(FontStyle::Ui);
        let baseline = (y + (pill_h - line_h) / 2.0 + ascent).round();
        let max_right = win_w - 220.0 * s;
        let close_w = 18.0 * s;
        let base_max_label_w = 150.0 * s;

        struct TabItem {
            label: String,
            num: String,
            num_w: f32,
            natural_w: f32,
            agent: Option<AgentStatus>,
            agent_name: Option<String>,
            editing: bool,
        }

        let mut items = Vec::with_capacity(ws.tabs.len());
        let mut total_natural_w = 0.0f32;
        let mut total_fixed_w = 0.0f32;
        for (i, tab) in ws.tabs.iter().enumerate() {
            let label = self.tab_label_for(tab, Some(&ws.name));
            let num = format!("{}", i + 1);
            let agent = self.aggregate(tab.tree.leaves().into_iter());
            let agent_name = self
                .panes
                .get(&tab.focused)
                .and_then(|pu| pu.agent.as_ref())
                .map(|a| display_name(&a.kind));
            let editing = edit_state.as_ref().is_some_and(|e| e.tab_id == tab.id);
            let (num_w, natural_w) = {
                let ts = self.ts();
                (
                    ts.measure(&num, FontStyle::UiSmallBold),
                    ts.measure(&label, FontStyle::Ui),
                )
            };
            let dot_w = if agent.is_some() { 14.0 * s } else { 0.0 };
            let fixed = 12.0 * s + num_w + 8.0 * s + dot_w + close_w + 6.0 * s;
            let lw = if editing {
                base_max_label_w
            } else {
                natural_w.min(base_max_label_w)
            };
            total_natural_w += (fixed + lw).max(90.0 * s) + 4.0 * s;
            total_fixed_w += fixed + 4.0 * s;
            items.push(TabItem {
                label,
                num,
                num_w,
                natural_w,
                agent,
                agent_name,
                editing,
            });
        }

        let avail_tabs_w = (max_right - x0 - pill_h - 6.0 * s).max(120.0 * s);
        let max_label_w = if total_natural_w > avail_tabs_w && !items.is_empty() {
            ((avail_tabs_w - total_fixed_w) / items.len() as f32).clamp(56.0 * s, base_max_label_w)
        } else {
            base_max_label_w
        };

        for (i, item) in items.iter().enumerate() {
            let active = i == ws.active_tab;
            let dot_w = if item.agent.is_some() { 14.0 * s } else { 0.0 };
            let label_w = if item.editing {
                max_label_w.max(base_max_label_w)
            } else {
                item.natural_w.min(max_label_w)
            };
            let pw = (12.0 * s + item.num_w + 8.0 * s + label_w + dot_w + close_w + 6.0 * s)
                .max(90.0 * s);
            if x + pw > max_right && i > ws.active_tab && !item.editing {
                break;
            }
            let r = Rect::new(x, y, pw, pill_h);
            let hover = self.hovered(r);
            if item.editing {
                l.bordered(
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    7.0 * s,
                    c(t.active_bg),
                    1.0 * s,
                    ca(t.accent, 0.85),
                );
            } else if active {
                l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.active_bg));
            } else if hover {
                l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.hover_bg));
            }
            let fg = if active || item.editing {
                c(t.text_bright)
            } else {
                c(t.text_dim)
            };
            let mut px = x + 12.0 * s;
            let ts = self.ts();
            let (sa, sh) = ts.ui_line(FontStyle::UiSmallBold);
            let nb = (y + (pill_h - sh) / 2.0 + sa).round();
            l.text(
                ts,
                &item.num,
                px,
                nb,
                FontStyle::UiSmallBold,
                c(if active || item.editing {
                    t.accent
                } else {
                    t.text_dim
                }),
                40.0 * s,
            );
            px += item.num_w + 8.0 * s;

            if item.editing
                && let Some(edit) = &edit_state
            {
                let mut composed = edit.text.clone();
                let mut caret = edit.cursor.min(composed.len());
                if let Some(pre) = &preedit {
                    composed.insert_str(caret, pre);
                    caret += pre.len();
                }
                let box_w = label_w;
                let inner_pad = 3.0 * s;
                l.rounded(
                    px - inner_pad,
                    y + 3.0 * s,
                    box_w + 2.0 * inner_pad,
                    pill_h - 6.0 * s,
                    4.0 * s,
                    c(t.term_bg),
                );
                let ts = self.ts();
                let (vis, caret_x) = slice_around_cursor(ts, &composed, caret, box_w - 2.0 * s);
                if edit.selected_all && !vis.is_empty() && preedit.is_none() {
                    let sw = ts.measure(vis, FontStyle::Ui).min(box_w);
                    l.rounded(
                        px - 1.0 * s,
                        y + 5.0 * s,
                        sw + 2.0 * s,
                        pill_h - 10.0 * s,
                        3.0 * s,
                        ca(t.accent, 0.28),
                    );
                }
                let mut pen = px;
                for ch in vis.chars() {
                    let Some(g) = ts.glyph(ch, FontStyle::Ui) else {
                        continue;
                    };
                    if pen + g.advance > px + box_w {
                        break;
                    }
                    l.glyph(&g, pen, baseline, c(t.text_bright));
                    pen += g.advance;
                }
                let cx = (px + caret_x.min(box_w - 1.0 * s)).round();
                l.rect(
                    cx,
                    y + 5.0 * s,
                    (1.5 * s).max(1.0),
                    pill_h - 10.0 * s,
                    c(t.accent),
                );
                px += label_w;
            } else {
                let ts = self.ts();
                let drawn_w = l.text(
                    ts,
                    &item.label,
                    px,
                    baseline,
                    FontStyle::Ui,
                    fg,
                    max_label_w,
                );
                px += drawn_w.min(label_w);
            }

            if let Some(st) = item.agent {
                self.dot(
                    l,
                    px + 8.0 * s,
                    y + pill_h / 2.0,
                    7.0 * s,
                    status_color(self, st),
                    None,
                );
            }
            let cr = Rect::new(
                r.right() - close_w - 4.0 * s,
                y + (pill_h - close_w) / 2.0,
                close_w,
                close_w,
            );
            if (active || hover) && !item.editing {
                let ch = self.hovered(cr);
                if ch {
                    l.rounded(cr.x, cr.y, cr.w, cr.h, 4.0 * s, c(t.hover_bg));
                }
                let ts = self.ts();
                let xw = ts.measure("×", FontStyle::Ui);
                l.text(
                    ts,
                    "×",
                    cr.x + (cr.w - xw) / 2.0,
                    baseline,
                    FontStyle::Ui,
                    if ch { c(t.text_bright) } else { c(t.text_dim) },
                    cr.w,
                );
            }
            let truncated = item.natural_w > max_label_w;
            let tooltip = if item.editing {
                None
            } else if let Some(agent_name) = &item.agent_name {
                if !item.label.eq_ignore_ascii_case(agent_name) {
                    Some(format!("{agent_name} · {}", item.label))
                } else if truncated {
                    Some(item.label.clone())
                } else {
                    None
                }
            } else if truncated {
                Some(item.label.clone())
            } else {
                None
            };
            hits.push(HitBox {
                rect: r,
                hit: Hit::Tab(i),
                tooltip,
            });
            if !item.editing {
                hits.push(HitBox {
                    rect: cr,
                    hit: Hit::CloseTab(i),
                    tooltip: Some("Cerrar (⌘W)".into()),
                });
            }
            x += pw + 4.0 * s;
        }
        let pr = Rect::new(x + 2.0 * s, y, pill_h, pill_h);
        if self.hovered(pr) {
            l.rounded(pr.x, pr.y, pr.w, pr.h, 7.0 * s, c(t.hover_bg));
        }
        self.draw_plus(
            l,
            pr,
            if self.hovered(pr) {
                c(t.text_bright)
            } else {
                c(t.text_dim)
            },
        );
        hits.push(HitBox {
            rect: pr,
            hit: Hit::NewTab,
            tooltip: Some("Nueva terminal (⌘T)".into()),
        });

        // Nombre y ruta del proyecto a la derecha.
        let path = vord_core::paths::tildify(&ws.root);
        let ts = self.ts();
        let (sa, sh) = ts.ui_line(FontStyle::UiSmall);
        let pw = ts.measure(&path, FontStyle::UiSmall).min(200.0 * s);
        let px = win_w - GAP * s - 8.0 * s - pw;
        if px > pr.right() + 12.0 * s {
            let b = ((TITLE_H * s - sh) / 2.0 + sa).round();
            l.text(
                ts,
                &path,
                px,
                b,
                FontStyle::UiSmall,
                c(t.text_dim),
                200.0 * s,
            );
        }
    }

    pub fn tab_label(&self, tab: &vord_core::Tab) -> String {
        let ws_name = self.session.active_workspace().map(|w| w.name.as_str());
        self.tab_label_for(tab, ws_name)
    }

    pub fn tab_label_for(&self, tab: &vord_core::Tab, ws_name: Option<&str>) -> String {
        if let Some(n) = tab.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            return n.to_string();
        }
        let p = tab.focused;
        if let Some(pu) = self.panes.get(&p) {
            if let Some(a) = &pu.agent {
                let cwd = tab.panes.get(&p).map(|m| m.cwd.as_path());
                if let Some(chat) = pu
                    .title
                    .as_deref()
                    .and_then(|t| agent_chat_title(&a.kind, t, cwd, ws_name))
                {
                    return chat;
                }
                return display_name(&a.kind);
            }
            if let Some(t) = pu.title.as_deref().filter(|t| !t.trim().is_empty()) {
                return clean_title(t);
            }
        }
        tab.panes
            .get(&p)
            .and_then(|m| m.cwd.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "terminal".into())
    }

    fn draw_workspace_row(
        &mut self,
        l: &mut Layer,
        r: Rect,
        item: &WsItem,
        floating: bool,
        allow_hover: bool,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        let active = item.idx == self.session.active;
        if floating {
            l.bordered(
                r.x,
                r.y,
                r.w,
                r.h,
                7.0 * s,
                c(t.active_bg),
                1.0 * s,
                ca(t.accent, 0.65),
            );
        } else if active {
            l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.active_bg));
        } else if allow_hover && self.hovered(r) {
            l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.hover_bg));
        }
        let av = 22.0 * s;
        let ax = r.x + 8.0 * s;
        let ay = r.y + (r.h - av) / 2.0;
        let col = t.avatar_color(&item.name);
        l.rounded(ax, ay, av, av, 6.0 * s, ca(col, 0.22));
        let ts = self.ts();
        let iw = ts.measure(&item.initials, FontStyle::UiSmallBold);
        let (sa, sh) = ts.ui_line(FontStyle::UiSmallBold);
        l.text(
            ts,
            &item.initials,
            (ax + (av - iw) / 2.0).round(),
            (ay + (av - sh) / 2.0 + sa).round(),
            FontStyle::UiSmallBold,
            c(col),
            av,
        );
        let (ua, uh) = self.ts().ui_line(FontStyle::Ui);
        let fg = if active || floating {
            c(t.text_bright)
        } else {
            c(t.text)
        };
        let base = (r.y + (r.h - uh) / 2.0 + ua).round();
        let right_w = 40.0 * s;
        let ts = self.ts();
        l.text(
            ts,
            &item.name,
            ax + av + 10.0 * s,
            base,
            FontStyle::Ui,
            fg,
            r.w - av - 26.0 * s - right_w,
        );
        // Derecha: estado agregado + número de tabs.
        let cnt = format!("{}", item.ntabs);
        let ts = self.ts();
        let cw = ts.measure(&cnt, FontStyle::UiSmall);
        let (sa2, sh2) = ts.ui_line(FontStyle::UiSmall);
        l.text(
            ts,
            &cnt,
            r.right() - 10.0 * s - cw,
            (r.y + (r.h - sh2) / 2.0 + sa2).round(),
            FontStyle::UiSmall,
            c(t.text_dim),
            right_w,
        );
        if let Some(st) = self.aggregate(item.panes.iter().copied()) {
            self.dot(
                l,
                r.right() - 22.0 * s - cw,
                r.y + r.h / 2.0,
                7.0 * s,
                status_color(self, st),
                None,
            );
        }
    }

    fn draw_rail_workspace(
        &mut self,
        l: &mut Layer,
        sb_x: f32,
        r: Rect,
        item: &WsItem,
        floating: bool,
        allow_hover: bool,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        let active = item.idx == self.session.active;
        let col = t.avatar_color(&item.name);
        let hover = allow_hover && self.hovered(r);
        if floating {
            l.rounded(r.x, r.y, r.w, r.h, 8.0 * s, c(t.sidebar_bg));
        }
        l.rounded(
            r.x,
            r.y,
            r.w,
            r.h,
            8.0 * s,
            ca(
                col,
                if active || floating {
                    0.32
                } else if hover {
                    0.26
                } else {
                    0.18
                },
            ),
        );
        if floating {
            l.bordered(r.x, r.y, r.w, r.h, 8.0 * s, 0, 1.0 * s, ca(t.accent, 0.75));
        } else if active {
            l.rounded(
                sb_x + 2.0 * s,
                r.y + 6.0 * s,
                3.0 * s,
                r.h - 12.0 * s,
                1.5 * s,
                c(t.accent),
            );
            l.bordered(r.x, r.y, r.w, r.h, 8.0 * s, 0, 1.0 * s, ca(col, 0.7));
        }
        let ts = self.ts();
        let iw = ts.measure(&item.initials, FontStyle::UiSmallBold);
        let (sa, sh) = ts.ui_line(FontStyle::UiSmallBold);
        l.text(
            ts,
            &item.initials,
            (r.x + (r.w - iw) / 2.0).round(),
            (r.y + (r.h - sh) / 2.0 + sa).round(),
            FontStyle::UiSmallBold,
            c(col),
            r.w,
        );
        if let Some(st) = self.aggregate(item.panes.iter().copied()) {
            self.dot(
                l,
                r.right() - 2.0 * s,
                r.y + 2.0 * s,
                8.0 * s,
                status_color(self, st),
                Some(t.sidebar_bg),
            );
        }
    }

    fn workspace_items(&self, count: usize) -> Vec<WsItem> {
        self.session
            .workspaces
            .iter()
            .take(count)
            .enumerate()
            .map(|(idx, w)| WsItem {
                id: w.id,
                idx,
                name: w.name.clone(),
                initials: w.initials(),
                panes: w.tabs.iter().flat_map(|t| t.tree.leaves()).collect(),
                ntabs: w.tabs.len(),
            })
            .collect()
    }

    fn draw_sidebar(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, sb: Rect, now: Instant) {
        let s = self.scale;
        let t = self.theme.clone();
        let x = sb.x;
        let inner_w = sb.w;
        let y = sb.y + 12.0 * s;

        // Encabezado PROYECTOS + botón.
        let (ha, hh) = self.ts().ui_line(FontStyle::UiSmallBold);
        let ts = self.ts();
        l.text(
            ts,
            "PROYECTOS",
            x + 14.0 * s,
            (y + ha).round(),
            FontStyle::UiSmallBold,
            c(t.text_dim),
            inner_w,
        );
        let pr = Rect::new(sb.right() - 30.0 * s, y - 5.0 * s, 22.0 * s, 22.0 * s);
        let drag = self.workspace_drag();
        let allow_hover = drag.is_none();
        if allow_hover && self.hovered(pr) {
            l.rounded(pr.x, pr.y, pr.w, pr.h, 5.0 * s, c(t.hover_bg));
        }
        self.draw_plus(
            l,
            pr,
            if allow_hover && self.hovered(pr) {
                c(t.text_bright)
            } else {
                c(t.text_dim)
            },
        );
        hits.push(HitBox {
            rect: pr,
            hit: Hit::NewProject,
            tooltip: Some("Nuevo espacio de trabajo (⌘N)".into()),
        });

        let agents = self.agent_rows();
        let (sa, sh) = self.ts().ui_line(FontStyle::UiSmall);
        let (ba, bh) = self.ts().ui_line(FontStyle::UiBold);
        let row_h_plain = (11.0 * s + bh + sh).max(40.0 * s);
        let row_h_titled = (13.0 * s + bh + 2.0 * sh).max(54.0 * s);

        let layout = self.projects_layout(!agents.is_empty());
        let ws_list = self.workspace_items(layout.visible_count);
        let mut dragged_item: Option<(WsItem, f32)> = None;

        for item in ws_list {
            let iy = layout.list_top + item.idx as f32 * layout.pitch;
            let r = Rect::new(x + 6.0 * s, iy, inner_w - 12.0 * s, layout.item_h);
            hits.push(HitBox {
                rect: r,
                hit: Hit::Workspace(item.idx),
                tooltip: None,
            });
            if let Some((drag_id, offset_y)) = drag
                && drag_id == item.id
            {
                l.bordered(
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    7.0 * s,
                    ca(t.accent, 0.08),
                    1.0 * s,
                    ca(t.accent, 0.35),
                );
                dragged_item = Some((item, offset_y));
            } else {
                self.draw_workspace_row(l, r, &item, false, allow_hover);
            }
        }
        if let Some((item, offset_y)) = dragged_item {
            let max_y =
                layout.list_top + layout.visible_count.saturating_sub(1) as f32 * layout.pitch;
            let drag_y = (self.mouse.1 - offset_y).clamp(layout.list_top, max_y);
            let r = Rect::new(x + 6.0 * s, drag_y, inner_w - 12.0 * s, layout.item_h);
            self.draw_workspace_row(l, r, &item, true, false);
        }

        // Sección de agentes: comienza justo debajo de los proyectos y ocupa todo
        // el espacio disponible hasta el borde inferior del panel.
        let agents_top = layout.list_top + layout.visible_count as f32 * layout.pitch + 8.0 * s;
        l.rect(
            x + 12.0 * s,
            agents_top,
            inner_w - 24.0 * s,
            (1.0 * s).max(1.0),
            c(t.border),
        );
        let mut ay = agents_top + 12.0 * s;
        let ts = self.ts();
        l.text(
            ts,
            "AGENTES",
            x + 14.0 * s,
            (ay + ha).round(),
            FontStyle::UiSmallBold,
            c(t.text_dim),
            inner_w,
        );
        if !agents.is_empty() {
            let n = format!("{}", agents.len());
            let ts = self.ts();
            let nw = ts.measure(&n, FontStyle::UiSmallBold);
            l.text(
                ts,
                &n,
                sb.right() - 16.0 * s - nw,
                (ay + ha).round(),
                FontStyle::UiSmallBold,
                c(t.text_dim),
                40.0 * s,
            );
        }
        ay += hh + 8.0 * s;
        if agents.is_empty() {
            let ts = self.ts();
            let (sa, _) = ts.ui_line(FontStyle::UiSmall);
            l.text(
                ts,
                "Sin agentes activos",
                x + 14.0 * s,
                (ay + sa).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                inner_w - 28.0 * s,
            );
            return;
        }
        for a in agents {
            let rh = if a.title.is_some() {
                row_h_titled
            } else {
                row_h_plain
            };
            if ay + rh > sb.bottom() - 4.0 * s {
                break;
            }
            let r = Rect::new(x + 6.0 * s, ay, inner_w - 12.0 * s, rh);
            let is_focused = self.session.focused_pane() == Some(a.pane);
            if is_focused {
                l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.active_bg));
            } else if allow_hover && self.hovered(r) {
                l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.hover_bg));
            }
            let col = status_color(self, a.status);
            let top_line = r.y + 5.0 * s;
            self.dot(l, r.x + 14.0 * s, top_line + bh / 2.0, 8.0 * s, col, None);
            let tx = r.x + 26.0 * s;
            let max_w = (r.right() - tx - 8.0 * s).max(20.0 * s);
            let (status_y, tooltip) = if let Some(title) = &a.title {
                let ts = self.ts();
                let natural_w = ts.measure(title, FontStyle::UiBold);
                l.text(
                    ts,
                    title,
                    tx,
                    (top_line + ba).round(),
                    FontStyle::UiBold,
                    c(t.text_bright),
                    max_w,
                );
                let meta_line = top_line + bh + 1.0 * s;
                let meta = format!("{} · {} · {}", a.name, a.workspace, a.tab + 1);
                let ts = self.ts();
                l.text(
                    ts,
                    &meta,
                    tx,
                    (meta_line + sa).round(),
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    max_w,
                );
                let tip = (natural_w > max_w).then(|| format!("{} · {title}", a.name));
                (meta_line + sh + 2.0 * s, tip)
            } else {
                let ts = self.ts();
                let nw = l.text(
                    ts,
                    &a.name,
                    tx,
                    (top_line + ba).round(),
                    FontStyle::UiBold,
                    c(t.text_bright),
                    r.w * 0.5,
                );
                let loc = format!("  {} · {}", a.workspace, a.tab + 1);
                let ts = self.ts();
                l.text(
                    ts,
                    &loc,
                    tx + nw,
                    (top_line + ba).round(),
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    (r.right() - tx - nw - 8.0 * s).max(0.0),
                );
                (top_line + bh + 2.0 * s, None)
            };
            let mut label = String::new();
            if a.status == AgentStatus::Working && self.config.animations {
                label.push(spinner(now, self.started));
                label.push(' ');
            }
            label.push_str(a.status.label());
            let ts = self.ts();
            let lw = l.text(
                ts,
                &label,
                tx,
                (status_y + sa).round(),
                FontStyle::UiSmall,
                c(col),
                r.w * 0.6,
            );
            let el = format!(" · {}", elapsed(a.since));
            let ts = self.ts();
            l.text(
                ts,
                &el,
                tx + lw,
                (status_y + sa).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                60.0 * s,
            );
            hits.push(HitBox {
                rect: r,
                hit: Hit::Agent(a.pane),
                tooltip,
            });
            ay += rh + 4.0 * s;
        }
    }

    fn draw_rail(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, sb: Rect, _now: Instant) {
        let s = self.scale;
        let t = self.theme.clone();
        let cx = sb.x + sb.w / 2.0;
        let agents = self.agent_rows();
        let layout = self.projects_layout(!agents.is_empty());
        let av = layout.item_h;
        let ws_list = self.workspace_items(layout.visible_count);
        let drag = self.workspace_drag();
        let allow_hover = drag.is_none();
        let mut dragged_item: Option<(WsItem, f32)> = None;

        for item in ws_list {
            let iy = layout.list_top + item.idx as f32 * layout.pitch;
            let r = Rect::new(cx - av / 2.0, iy, av, av);
            hits.push(HitBox {
                rect: r,
                hit: Hit::Workspace(item.idx),
                tooltip: Some(item.name.clone()),
            });
            if let Some((drag_id, offset_y)) = drag
                && drag_id == item.id
            {
                l.bordered(
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    8.0 * s,
                    ca(t.accent, 0.08),
                    1.0 * s,
                    ca(t.accent, 0.35),
                );
                dragged_item = Some((item, offset_y));
            } else {
                self.draw_rail_workspace(l, sb.x, r, &item, false, allow_hover);
            }
        }
        if let Some((item, offset_y)) = dragged_item {
            let max_y =
                layout.list_top + layout.visible_count.saturating_sub(1) as f32 * layout.pitch;
            let drag_y = (self.mouse.1 - offset_y).clamp(layout.list_top, max_y);
            let r = Rect::new(cx - av / 2.0, drag_y, av, av);
            self.draw_rail_workspace(l, sb.x, r, &item, true, false);
        }

        let plus_y = layout.list_top + layout.visible_count as f32 * layout.pitch;
        let pr = Rect::new(cx - av / 2.0, plus_y, av, av);
        if allow_hover && self.hovered(pr) {
            l.rounded(pr.x, pr.y, pr.w, pr.h, 8.0 * s, c(t.hover_bg));
        }
        self.draw_plus(
            l,
            pr,
            if allow_hover && self.hovered(pr) {
                c(t.text_bright)
            } else {
                c(t.text_dim)
            },
        );
        hits.push(HitBox {
            rect: pr,
            hit: Hit::NewProject,
            tooltip: Some("Nuevo espacio de trabajo (⌘N)".into()),
        });

        if agents.is_empty() {
            return;
        }
        let mut ay = pr.bottom() + 12.0 * s;
        l.rect(
            sb.x + 12.0 * s,
            ay,
            sb.w - 24.0 * s,
            (1.0 * s).max(1.0),
            c(t.border),
        );
        ay += 10.0 * s;
        let box_sz = 28.0 * s;
        for a in agents {
            if ay + box_sz > sb.bottom() - 4.0 * s {
                break;
            }
            let r = Rect::new(cx - box_sz / 2.0, ay, box_sz, box_sz);
            let col = status_color(self, a.status);
            let focused = self.session.focused_pane() == Some(a.pane);
            l.rounded(
                r.x,
                r.y,
                r.w,
                r.h,
                7.0 * s,
                ca(col, if focused { 0.30 } else { 0.16 }),
            );
            let letter: String = a
                .name
                .chars()
                .next()
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_default();
            let ts = self.ts();
            let lw = ts.measure(&letter, FontStyle::UiBold);
            let (ba, bh) = ts.ui_line(FontStyle::UiBold);
            l.text(
                ts,
                &letter,
                (r.x + (r.w - lw) / 2.0).round(),
                (r.y + (r.h - bh) / 2.0 + ba).round(),
                FontStyle::UiBold,
                c(col),
                r.w,
            );
            self.dot(
                l,
                r.right() - 1.0 * s,
                r.y + 1.0 * s,
                7.0 * s,
                col,
                Some(t.sidebar_bg),
            );
            let tip = match &a.title {
                Some(title) => format!(
                    "{} · {title} ({} {} — {})",
                    a.name,
                    a.workspace,
                    a.tab + 1,
                    a.status.label()
                ),
                None => format!(
                    "{} · {} {} — {}",
                    a.name,
                    a.workspace,
                    a.tab + 1,
                    a.status.label()
                ),
            };
            hits.push(HitBox {
                rect: r,
                hit: Hit::Agent(a.pane),
                tooltip: Some(tip),
            });
            ay += box_sz + 10.0 * s;
        }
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
            self.stats.lock_wait_us_max = self.stats.lock_wait_us_max.max(waited);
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
        }
        pu.dirty = false;
        pu.cache.emit(l);
    }

    fn draw_empty(&mut self, l: &mut Layer, main: Rect) {
        let s = self.scale;
        let t = self.theme.clone();
        l.rounded(main.x, main.y, main.w, main.h, RADIUS * s, c(t.term_bg));
        let lines = ["Vord", "⌘N  nuevo espacio de trabajo", "⌘T  nueva terminal"];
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

    fn draw_toast(&mut self, l: &mut Layer, main: Rect, msg: &str, accent: Option<Color>) {
        let s = self.scale;
        let t = self.theme.clone();
        let dot_d = 7.0 * s;
        let dot_extra = if accent.is_some() {
            dot_d + 8.0 * s
        } else {
            0.0
        };
        let ts = self.ts();
        let w = ts.measure(msg, FontStyle::Ui) + 28.0 * s + dot_extra;
        let (a, lh) = ts.ui_line(FontStyle::Ui);
        let h = lh + 16.0 * s;
        let x = main.x + (main.w - w) / 2.0;
        let y = main.bottom() - h - 18.0 * s;
        let border = accent.map_or(c(t.border), |col| ca(col, 0.55));
        l.bordered(
            x,
            y,
            w,
            h,
            8.0 * s,
            Color::hex(0x111318).pack(),
            1.0 * s,
            border,
        );
        if let Some(col) = accent {
            self.dot(l, x + 14.0 * s + dot_d / 2.0, y + h / 2.0, dot_d, col, None);
        }
        let ts = self.ts();
        l.text(
            ts,
            msg,
            x + 14.0 * s + dot_extra,
            (y + 8.0 * s + a).round(),
            FontStyle::Ui,
            c(t.text_bright),
            w,
        );
    }

    /// Tooltip a la derecha de `anchor`; en la barra de título, centrado debajo.
    /// Con `below` (celdas de la terminal), debajo y empezando en `anchor`, o
    /// arriba si no cabe.
    fn draw_tooltip(&mut self, l: &mut Layer, anchor: Rect, tip: &str, below: bool) {
        let s = self.scale;
        let t = self.theme.clone();
        let max_text_w = (self.size.0 as f32 - 32.0 * s).clamp(80.0 * s, 480.0 * s);
        let ts = self.ts();
        let text_w = ts.measure(tip, FontStyle::UiSmall).min(max_text_w);
        let w = text_w + 16.0 * s;
        let (a, lh) = ts.ui_line(FontStyle::UiSmall);
        let h = lh + 10.0 * s;
        let mut x = anchor.right() + 8.0 * s;
        let mut y = anchor.y + (anchor.h - h) / 2.0;
        if x + w > self.size.0 as f32 - 4.0 * s {
            x = (anchor.x - w).max(4.0 * s);
        }
        if below {
            x = anchor.x.min(self.size.0 as f32 - w - 4.0 * s).max(4.0 * s);
            y = anchor.bottom() + 6.0 * s;
            if y + h > self.size.1 as f32 - 4.0 * s {
                y = anchor.y - h - 6.0 * s;
            }
        } else if anchor.y < TITLE_H * s {
            // Elementos de la barra de título: tooltip debajo.
            x = (anchor.x + anchor.w / 2.0 - w / 2.0)
                .min(self.size.0 as f32 - w - 4.0 * s)
                .max(4.0 * s);
            y = anchor.bottom() + 6.0 * s;
        }
        l.bordered(
            x,
            y,
            w,
            h,
            6.0 * s,
            Color::hex(0x111318).pack(),
            1.0 * s,
            c(t.border),
        );
        let ts = self.ts();
        l.text(
            ts,
            tip,
            x + 8.0 * s,
            (y + 5.0 * s + a).round(),
            FontStyle::UiSmall,
            c(t.text_bright),
            max_text_w,
        );
    }

    fn draw_preedit(
        &mut self,
        l: &mut Layer,
        pane: PaneId,
        visible: &[(PaneId, Rect)],
        text: &str,
    ) {
        let Some((_, island)) = visible.iter().find(|(p, _)| *p == pane) else {
            return;
        };
        let content = self.content_rect(*island);
        let Some(pu) = self.panes.get(&pane) else {
            return;
        };
        let (line, col) = {
            let term = pu.handle.term.lock();
            let cur = term.grid().cursor.point;
            (cur.line.0.max(0) as f32, cur.column.0 as f32)
        };
        let t = self.theme.clone();
        let ts = self.ts();
        let m = ts.metrics;
        let x = content.x + col * m.width;
        let y = content.y + line * m.height;
        let w: f32 = text.chars().count() as f32 * m.width;
        l.rect(x, y, w, m.height, c(t.term_bg));
        let mut px = x;
        for ch in text.chars() {
            if let Some(g) = ts.glyph(ch, FontStyle::Regular) {
                l.glyph(&g, px, y + m.baseline, c(t.text_bright));
            }
            px += m.width;
        }
        l.rect(
            x,
            y + m.height - 2.0 * self.scale,
            w,
            (1.0 * self.scale).max(1.0),
            c(t.accent),
        );
    }
}

/// Recorta por la izquierda el texto en edición para que el cursor siempre
/// quede dentro del ancho `max_w`. Devuelve `(subcadena_visible, x_cursor)`.
fn slice_around_cursor<'a>(
    ts: &mut vord_render::TextSystem,
    text: &'a str,
    cursor: usize,
    max_w: f32,
) -> (&'a str, f32) {
    let cursor = cursor.min(text.len());
    let before = &text[..cursor];
    let before_w = ts.measure(before, FontStyle::Ui);
    if before_w <= max_w {
        return (text, before_w);
    }
    let mut start = 0;
    let mut cur_w = before_w;
    for (idx, ch) in before.char_indices() {
        if cur_w <= max_w {
            break;
        }
        let adv = ts.glyph(ch, FontStyle::Ui).map_or(0.0, |g| g.advance);
        cur_w -= adv;
        start = idx + ch.len_utf8();
    }
    let vis = &text[start..];
    let cx = ts.measure(&text[start..cursor], FontStyle::Ui);
    (vis, cx)
}

/// Glifos de estado/spinner que anteponen los harnesses (Braille, asteriscos, puntos).
fn is_status_glyph(c: char) -> bool {
    matches!(
        c,
        '\u{2800}'
            ..='\u{28FF}'
                | '✳'
                | '✱'
                | '✽'
                | '✻'
                | '✶'
                | '✢'
                | '·'
                | '•'
                | '●'
                | '○'
                | '◉'
                | '◐'
                | '◓'
                | '◑'
                | '◒'
                | '✦'
                | '✧'
                | '★'
                | '☆'
                | '⏳'
                | '⌛'
                | '⚡'
                | '✨'
                | '▸'
                | '▶'
                | '❯'
                | '›'
                | '\u{FE0F}'
                | '\u{200D}'
    )
}

fn strip_leading_status(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_whitespace() || is_status_glyph(c))
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for c in s.chars() {
        if c.is_control() || c.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(c);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn is_shell_or_path_title(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() {
        return true;
    }
    if t.starts_with('~') || t.starts_with('/') || t.starts_with("./") || t.starts_with("../") {
        return true;
    }
    if let Some((pre, _)) = t.split_once(':')
        && pre.contains('@')
        && !pre.contains(char::is_whitespace)
    {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "zsh" | "-zsh" | "bash" | "-bash" | "fish" | "-fish" | "sh" | "-sh" | "login" | "terminal"
    )
}

const HARNESS_PREFIXES: &[&str] = &[
    "claude code",
    "claude",
    "opencode",
    "open code",
    "oc",
    "antigravity cli",
    "antigravity",
    "agy",
    "openai codex",
    "codex cli",
    "codex",
    "cursor-agent",
    "cursor agent",
    "cursor",
    "github copilot",
    "copilot",
    "aider",
    "amp",
];

fn strip_harness_affixes(mut s: &str) -> &str {
    loop {
        let before = s;
        s = strip_leading_status(s).trim();
        let lower = s.to_ascii_lowercase();
        for &prefix in HARNESS_PREFIXES {
            if lower.starts_with(prefix) {
                let rest = &s[prefix.len()..];
                let rest_trimmed = rest.trim_start();
                for sep in ["|", "—", "–", "-", "·", ":"] {
                    if let Some(after) = rest_trimmed.strip_prefix(sep) {
                        // Evitar cortar palabras compuestas ("claude-code") o flags ("claude --resume").
                        let ok_sep = if sep == "-" {
                            rest.starts_with(char::is_whitespace)
                                && after.starts_with(char::is_whitespace)
                        } else {
                            sep == ":"
                                || sep == "|"
                                || rest.starts_with(char::is_whitespace)
                                || after.starts_with(char::is_whitespace)
                        };
                        if ok_sep {
                            s = strip_leading_status(after).trim();
                            break;
                        }
                    }
                }
            }
        }
        // También quitar sufijos tipo " — Claude Code" o " | OpenCode".
        let lower = s.to_ascii_lowercase();
        for &suffix in HARNESS_PREFIXES {
            if lower.ends_with(suffix) && s.len() > suffix.len() {
                let head = &s[..s.len() - suffix.len()];
                let head_trimmed = head.trim_end();
                for sep in ["|", "—", "–", "-", "·"] {
                    if let Some(before_sep) = head_trimmed.strip_suffix(sep) {
                        let ok_sep = sep == "|"
                            || head.ends_with(char::is_whitespace)
                            || before_sep.ends_with(char::is_whitespace);
                        if ok_sep {
                            s = before_sep.trim();
                            break;
                        }
                    }
                }
            }
        }
        if s == before {
            break;
        }
    }
    s
}

fn is_cli_invocation(cleaned: &str, agent_kind: &str) -> bool {
    let mut parts = cleaned.split_whitespace();
    let Some(first) = parts.next() else {
        return false;
    };
    let Some(second) = parts.next() else {
        return false;
    };
    let f = first.to_ascii_lowercase();
    let is_agent_cmd = f == agent_kind.to_ascii_lowercase()
        || matches!(
            f.as_str(),
            "claude" | "agy" | "antigravity" | "opencode" | "codex" | "aider" | "amp" | "copilot"
        );
    if is_agent_cmd && second.starts_with('-') {
        return true;
    }
    matches!(
        f.as_str(),
        "env" | "npx" | "bunx" | "node" | "python" | "python3"
    ) && cleaned
        .to_ascii_lowercase()
        .contains(&agent_kind.to_ascii_lowercase())
}

/// Extrae el título de chat útil emitido por un harness (vía OSC 0/2).
/// Devuelve `None` si el título es del shell, una ruta, un comando CLI, el
/// nombre genérico del harness o el nombre del directorio actual (para que la
/// pestaña muestre el nombre del harness como respaldo limpio).
pub fn agent_chat_title(
    agent_kind: &str,
    raw_title: &str,
    cwd: Option<&Path>,
    workspace_name: Option<&str>,
) -> Option<String> {
    let normalized = collapse_whitespace(raw_title);
    if is_shell_or_path_title(&normalized) || is_cli_invocation(&normalized, agent_kind) {
        return None;
    }
    let cleaned = strip_harness_affixes(&normalized);
    if cleaned.is_empty()
        || is_shell_or_path_title(cleaned)
        || is_cli_invocation(cleaned, agent_kind)
    {
        return None;
    }
    let lower = cleaned.to_ascii_lowercase();
    if lower == agent_kind.to_ascii_lowercase()
        || lower == display_name(agent_kind).to_ascii_lowercase()
        || HARNESS_PREFIXES.contains(&lower.as_str())
    {
        return None;
    }
    // Si solo muestra el nombre de la carpeta/proyecto (p. ej. Codex por defecto
    // o un título viejo de zsh), preferimos el nombre del harness.
    if let Some(dir) = cwd.and_then(|p| p.file_name()).and_then(|n| n.to_str())
        && lower == dir.to_ascii_lowercase()
    {
        return None;
    }
    if let Some(ws) = workspace_name
        && lower == ws.to_ascii_lowercase()
    {
        return None;
    }
    Some(cleaned.to_string())
}

/// Indica si `raw_title` parece provenir de un agente (y no del shell), para
/// limpiarlo cuando el agente sale y el shell no reescribe el título OSC.
pub fn is_agent_like_title(
    agent_kind: &str,
    raw_title: &str,
    cwd: Option<&Path>,
    workspace_name: Option<&str>,
) -> bool {
    let normalized = collapse_whitespace(raw_title);
    if is_shell_or_path_title(&normalized) {
        return false;
    }
    if let Some(dir) = cwd.and_then(|p| p.file_name()).and_then(|n| n.to_str())
        && normalized.eq_ignore_ascii_case(dir)
    {
        return false;
    }
    if let Some(ws) = workspace_name
        && normalized.eq_ignore_ascii_case(ws)
    {
        return false;
    }
    let _ = agent_kind;
    true
}

/// Limpia títulos típicos ("user@host:~/dir" → "dir", "✳ Claude Code" → "Claude Code").
pub fn clean_title(t: &str) -> String {
    let t = collapse_whitespace(t);
    let t = t.as_str();
    let t = strip_leading_status(t);
    let t = match t.rsplit_once(':') {
        Some((pre, path)) if pre.contains('@') && !pre.contains(char::is_whitespace) => path.trim(),
        _ => t,
    };
    let t = if t.starts_with('~') || t.starts_with('/') {
        t.trim_end_matches('/').rsplit('/').next().unwrap_or(t)
    } else {
        t
    };
    if t.is_empty() {
        "terminal".into()
    } else {
        t.to_string()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        ProjectsLayout, agent_chat_title, clean_title, is_agent_like_title, workspace_drag_target,
    };

    #[test]
    fn titles() {
        assert_eq!(clean_title("dell@mac:~/Proyectos/finanzas"), "finanzas");
        assert_eq!(clean_title("✳ Claude Code"), "Claude Code");
        assert_eq!(clean_title("vim"), "vim");
        assert_eq!(clean_title("~"), "~");
        assert_eq!(
            clean_title("fix: user@email validation"),
            "fix: user@email validation"
        );
    }

    #[test]
    fn claude_chat_titles() {
        let cwd = Path::new("/Users/dev/Proyectos/vord");
        assert_eq!(
            agent_chat_title("claude", "✳ Claude Code", Some(cwd), Some("vord")),
            None
        );
        assert_eq!(
            agent_chat_title("claude", "✳ Refactor tab titles", Some(cwd), Some("vord")),
            Some("Refactor tab titles".into())
        );
        assert_eq!(
            agent_chat_title("claude", "⠂ Refactor tab titles", Some(cwd), Some("vord")),
            Some("Refactor tab titles".into())
        );
        assert_eq!(
            agent_chat_title("claude", "⠐ Refactor tab titles", Some(cwd), Some("vord")),
            Some("Refactor tab titles".into())
        );
        assert_eq!(
            agent_chat_title("claude", "claude --resume abc", Some(cwd), Some("vord")),
            None
        );
    }

    #[test]
    fn opencode_antigravity_and_codex_titles() {
        let cwd = Path::new("/Users/dev/Proyectos/vord");
        assert_eq!(
            agent_chat_title("opencode", "OpenCode", Some(cwd), Some("vord")),
            None
        );
        assert_eq!(
            agent_chat_title(
                "opencode",
                "OC | Fix auth race condition",
                Some(cwd),
                Some("vord")
            ),
            Some("Fix auth race condition".into())
        );
        assert_eq!(
            agent_chat_title(
                "antigravity",
                "Antigravity | Tab chat titles",
                Some(cwd),
                Some("vord")
            ),
            Some("Tab chat titles".into())
        );
        assert_eq!(
            agent_chat_title("antigravity", "agy", Some(cwd), Some("vord")),
            None
        );
        assert_eq!(
            agent_chat_title(
                "antigravity",
                "dell@mac:~/Proyectos/vord",
                Some(cwd),
                Some("vord")
            ),
            None
        );
        // Codex por defecto manda ["spinner", "project"] → igual al cwd/proyecto.
        assert_eq!(
            agent_chat_title("codex", "⠋ vord", Some(cwd), Some("vord")),
            None
        );
        // Codex con thread title configurado.
        assert_eq!(
            agent_chat_title("codex", "⠋ Add IPC rename command", Some(cwd), Some("vord")),
            Some("Add IPC rename command".into())
        );
        // Sufijo de harness se limpia también.
        assert_eq!(
            agent_chat_title(
                "claude",
                "Investigate Metal atlas — Claude Code",
                Some(cwd),
                Some("vord")
            ),
            Some("Investigate Metal atlas".into())
        );
    }

    #[test]
    fn agent_exit_title_detection() {
        let cwd = Path::new("/Users/dev/Proyectos/vord");
        assert!(is_agent_like_title(
            "claude",
            "✳ Refactor tab titles",
            Some(cwd),
            Some("vord")
        ));
        assert!(is_agent_like_title(
            "opencode",
            "OC | Fix login",
            Some(cwd),
            Some("vord")
        ));
        assert!(!is_agent_like_title(
            "claude",
            "dell@mac:~/Proyectos/vord",
            Some(cwd),
            Some("vord")
        ));
        assert!(!is_agent_like_title(
            "claude",
            "vord",
            Some(cwd),
            Some("vord")
        ));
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
}
