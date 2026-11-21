//! Construcción de la escena: barra de título con tabs, panel lateral
//! (expandido o rail de iconos), panes como "islas" y overlays.

use std::time::Instant;

use vord_core::agent::display_name;
use vord_core::theme::Color;
use vord_core::{AgentStatus, PaneId, Rect, SplitDir};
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

/// Fila de la lista de agentes.
pub struct AgentRow {
    pub pane: PaneId,
    pub name: String,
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

    pub fn agent_rows(&self) -> Vec<AgentRow> {
        let mut rows = Vec::new();
        for w in &self.session.workspaces {
            for (ti, t) in w.tabs.iter().enumerate() {
                for p in t.tree.leaves() {
                    if let Some(a) = self.panes.get(&p).and_then(|pu| pu.agent.as_ref()) {
                        rows.push(AgentRow {
                            pane: p,
                            name: display_name(&a.kind),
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
        let sb = Rect::new(
            GAP * s,
            TITLE_H * s,
            self.sidebar_pt() * s,
            h - TITLE_H * s - GAP * s,
        );
        base.rounded(sb.x, sb.y, sb.w, sb.h, RADIUS * s, c(theme.sidebar_bg));
        if self.sidebar_pt() < (RAIL_W + self.config.sidebar_width) / 2.0 {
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
        if let Some(text) = self.preedit.clone()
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
        // Tooltip del elemento bajo el mouse.
        let (mx, my) = self.mouse;
        if let Some(hb) = hits.iter().rev().find(|hb| hb.rect.contains(mx, my))
            && let Some(tip) = hb.tooltip.clone()
        {
            self.draw_tooltip(&mut overlay, hb.rect, &tip);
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
        let pill_h = 26.0 * s;
        let y = ((TITLE_H * s - pill_h) / 2.0).round();
        let mut x = x0;
        let (ascent, line_h) = self.ts().ui_line(FontStyle::Ui);
        let baseline = (y + (pill_h - line_h) / 2.0 + ascent).round();
        let max_right = win_w - 220.0 * s;
        for (i, tab) in ws.tabs.iter().enumerate() {
            let active = i == ws.active_tab;
            let label = self.tab_label(tab);
            let num = format!("{}", i + 1);
            let num_w = self.ts().measure(&num, FontStyle::UiSmallBold);
            let label_w = self.ts().measure(&label, FontStyle::Ui).min(150.0 * s);
            let agent = self.aggregate(tab.tree.leaves().into_iter());
            let dot_w = if agent.is_some() { 14.0 * s } else { 0.0 };
            let close_w = 18.0 * s;
            let pw =
                (12.0 * s + num_w + 8.0 * s + label_w + dot_w + close_w + 6.0 * s).max(90.0 * s);
            if x + pw > max_right && i > ws.active_tab {
                break;
            }
            let r = Rect::new(x, y, pw, pill_h);
            let hover = self.hovered(r);
            if active {
                l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.active_bg));
            } else if hover {
                l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.hover_bg));
            }
            let fg = if active {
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
                &num,
                px,
                nb,
                FontStyle::UiSmallBold,
                c(if active { t.accent } else { t.text_dim }),
                40.0 * s,
            );
            px += num_w + 8.0 * s;
            let ts = self.ts();
            l.text(ts, &label, px, baseline, FontStyle::Ui, fg, 150.0 * s);
            px += label_w;
            if let Some(st) = agent {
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
            if active || hover {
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
            hits.push(HitBox {
                rect: r,
                hit: Hit::Tab(i),
                tooltip: None,
            });
            hits.push(HitBox {
                rect: cr,
                hit: Hit::CloseTab(i),
                tooltip: Some("Cerrar (⌘W)".into()),
            });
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
        if let Some(n) = &tab.name {
            return n.clone();
        }
        let p = tab.focused;
        if let Some(pu) = self.panes.get(&p) {
            if let Some(a) = &pu.agent {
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

    fn draw_sidebar(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, sb: Rect, now: Instant) {
        let s = self.scale;
        let t = self.theme.clone();
        let x = sb.x;
        let inner_w = sb.w;
        let mut y = sb.y + 12.0 * s;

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
        if self.hovered(pr) {
            l.rounded(pr.x, pr.y, pr.w, pr.h, 5.0 * s, c(t.hover_bg));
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
            hit: Hit::NewProject,
            tooltip: Some("Nuevo espacio de trabajo (⌘N)".into()),
        });
        y += hh + 10.0 * s;

        let agents = self.agent_rows();
        let n_agents = agents.len().max(1) as f32;
        let agents_h = (30.0 + n_agents * 44.0 + 10.0) * s;
        let agents_top_min = sb.y + sb.h * 0.40;
        let row_h = 34.0 * s;
        let ws_list: Vec<(usize, String, String, Vec<PaneId>, usize)> = self
            .session
            .workspaces
            .iter()
            .enumerate()
            .map(|(i, w)| {
                (
                    i,
                    w.name.clone(),
                    w.initials(),
                    w.tabs.iter().flat_map(|t| t.tree.leaves()).collect(),
                    w.tabs.len(),
                )
            })
            .collect();
        let agents_top = (sb.bottom() - agents_h)
            .max(agents_top_min)
            .max(y + ws_list.len() as f32 * row_h + 8.0 * s)
            .min(sb.bottom() - 60.0 * s);

        let (ua, uh) = self.ts().ui_line(FontStyle::Ui);
        for (i, name, initials, panes, ntabs) in ws_list {
            if y + row_h > agents_top {
                break;
            }
            let r = Rect::new(x + 6.0 * s, y, inner_w - 12.0 * s, row_h - 4.0 * s);
            let active = i == self.session.active;
            if active {
                l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.active_bg));
            } else if self.hovered(r) {
                l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.hover_bg));
            }
            let av = 22.0 * s;
            let ax = r.x + 8.0 * s;
            let ay = r.y + (r.h - av) / 2.0;
            let col = t.avatar_color(&name);
            l.rounded(ax, ay, av, av, 6.0 * s, ca(col, 0.22));
            let ts = self.ts();
            let iw = ts.measure(&initials, FontStyle::UiSmallBold);
            let (sa, sh) = ts.ui_line(FontStyle::UiSmallBold);
            l.text(
                ts,
                &initials,
                (ax + (av - iw) / 2.0).round(),
                (ay + (av - sh) / 2.0 + sa).round(),
                FontStyle::UiSmallBold,
                c(col),
                av,
            );
            let fg = if active { c(t.text_bright) } else { c(t.text) };
            let base = (r.y + (r.h - uh) / 2.0 + ua).round();
            let right_w = 40.0 * s;
            let ts = self.ts();
            l.text(
                ts,
                &name,
                ax + av + 10.0 * s,
                base,
                FontStyle::Ui,
                fg,
                r.w - av - 26.0 * s - right_w,
            );
            // Derecha: estado agregado + número de tabs.
            let cnt = format!("{ntabs}");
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
            if let Some(st) = self.aggregate(panes.into_iter()) {
                self.dot(
                    l,
                    r.right() - 22.0 * s - cw,
                    r.y + r.h / 2.0,
                    7.0 * s,
                    status_color(self, st),
                    None,
                );
            }
            hits.push(HitBox {
                rect: r,
                hit: Hit::Workspace(i),
                tooltip: None,
            });
            y += row_h;
        }

        // Sección de agentes.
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
        let (sa, sh) = self.ts().ui_line(FontStyle::UiSmall);
        let (ba, bh) = self.ts().ui_line(FontStyle::UiBold);
        for a in agents {
            let rh = 40.0 * s;
            if ay + rh > sb.bottom() - 4.0 * s {
                break;
            }
            let r = Rect::new(x + 6.0 * s, ay, inner_w - 12.0 * s, rh);
            let is_focused = self.session.focused_pane() == Some(a.pane);
            if is_focused {
                l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.active_bg));
            } else if self.hovered(r) {
                l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.hover_bg));
            }
            let col = status_color(self, a.status);
            let top_line = r.y + 5.0 * s;
            self.dot(l, r.x + 14.0 * s, top_line + bh / 2.0, 8.0 * s, col, None);
            let tx = r.x + 26.0 * s;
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
                r.right() - tx - nw - 8.0 * s,
            );
            let second = top_line + bh + 2.0 * s;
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
                (second + sa).round(),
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
                (second + sa).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                60.0 * s,
            );
            let _ = sh;
            hits.push(HitBox {
                rect: r,
                hit: Hit::Agent(a.pane),
                tooltip: None,
            });
            ay += rh + 4.0 * s;
        }
    }

    fn draw_rail(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, sb: Rect, _now: Instant) {
        let s = self.scale;
        let t = self.theme.clone();
        let cx = sb.x + sb.w / 2.0;
        let mut y = sb.y + 10.0 * s;
        let av = 30.0 * s;
        let ws_list: Vec<(usize, String, String, Vec<PaneId>)> = self
            .session
            .workspaces
            .iter()
            .enumerate()
            .map(|(i, w)| {
                (
                    i,
                    w.name.clone(),
                    w.initials(),
                    w.tabs.iter().flat_map(|t| t.tree.leaves()).collect(),
                )
            })
            .collect();
        let agents = self.agent_rows();
        let agents_h = (agents.len() as f32 * 38.0 + 14.0) * s;
        let limit = (sb.bottom() - agents_h).max(sb.y + sb.h * 0.45);
        for (i, name, initials, panes) in ws_list {
            if y + av + 40.0 * s > limit {
                break;
            }
            let r = Rect::new(cx - av / 2.0, y, av, av);
            let active = i == self.session.active;
            let col = t.avatar_color(&name);
            let hover = self.hovered(r);
            l.rounded(
                r.x,
                r.y,
                r.w,
                r.h,
                8.0 * s,
                ca(
                    col,
                    if active {
                        0.32
                    } else if hover {
                        0.26
                    } else {
                        0.18
                    },
                ),
            );
            if active {
                l.rounded(
                    sb.x + 2.0 * s,
                    r.y + 6.0 * s,
                    3.0 * s,
                    av - 12.0 * s,
                    1.5 * s,
                    c(t.accent),
                );
                l.bordered(r.x, r.y, r.w, r.h, 8.0 * s, 0, 1.0 * s, ca(col, 0.7));
            }
            let ts = self.ts();
            let iw = ts.measure(&initials, FontStyle::UiSmallBold);
            let (sa, sh) = ts.ui_line(FontStyle::UiSmallBold);
            l.text(
                ts,
                &initials,
                (r.x + (av - iw) / 2.0).round(),
                (r.y + (av - sh) / 2.0 + sa).round(),
                FontStyle::UiSmallBold,
                c(col),
                av,
            );
            if let Some(st) = self.aggregate(panes.into_iter()) {
                self.dot(
                    l,
                    r.right() - 2.0 * s,
                    r.y + 2.0 * s,
                    8.0 * s,
                    status_color(self, st),
                    Some(t.sidebar_bg),
                );
            }
            hits.push(HitBox {
                rect: r,
                hit: Hit::Workspace(i),
                tooltip: Some(name),
            });
            y += av + 10.0 * s;
        }
        let pr = Rect::new(cx - av / 2.0, y, av, av);
        if self.hovered(pr) {
            l.rounded(pr.x, pr.y, pr.w, pr.h, 8.0 * s, c(t.hover_bg));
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
            hit: Hit::NewProject,
            tooltip: Some("Nuevo espacio de trabajo (⌘N)".into()),
        });

        if agents.is_empty() {
            return;
        }
        let mut ay = (sb.bottom() - agents_h).max(pr.bottom() + 12.0 * s);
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
            let tip = format!(
                "{} · {} {} — {}",
                a.name,
                a.workspace,
                a.tab + 1,
                a.status.label()
            );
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
        if !pu.dirty && pu.cache.is_valid(ox, oy, focused, window_focused, generation) {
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
            let mut term = pu.handle.term.lock();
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
        let lines = [
            "Vord",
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
            self.dot(
                l,
                x + 14.0 * s + dot_d / 2.0,
                y + h / 2.0,
                dot_d,
                col,
                None,
            );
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

    fn draw_tooltip(&mut self, l: &mut Layer, anchor: Rect, tip: &str) {
        let s = self.scale;
        let t = self.theme.clone();
        let ts = self.ts();
        let w = ts.measure(tip, FontStyle::UiSmall) + 16.0 * s;
        let (a, lh) = ts.ui_line(FontStyle::UiSmall);
        let h = lh + 10.0 * s;
        let mut x = anchor.right() + 8.0 * s;
        let mut y = anchor.y + (anchor.h - h) / 2.0;
        if x + w > self.size.0 as f32 - 4.0 * s {
            x = (anchor.x - w).max(4.0 * s);
        }
        if anchor.y < TITLE_H * s {
            // Elementos de la barra de título: tooltip debajo.
            x = (anchor.x + anchor.w / 2.0 - w / 2.0).max(4.0 * s);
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
            w,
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

/// Limpia títulos típicos ("user@host:~/dir" → "dir", "✳ Claude Code" → "Claude Code").
pub fn clean_title(t: &str) -> String {
    let t = t.trim();
    let t =
        t.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '~' && c != '/' && c != '.');
    let t = match t.rsplit_once(':') {
        Some((pre, path)) if pre.contains('@') => path.trim(),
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
    use super::clean_title;

    #[test]
    fn titles() {
        assert_eq!(clean_title("dell@mac:~/Proyectos/finanzas"), "finanzas");
        assert_eq!(clean_title("✳ Claude Code"), "Claude Code");
        assert_eq!(clean_title("vim"), "vim");
        assert_eq!(clean_title("~"), "~");
    }
}
