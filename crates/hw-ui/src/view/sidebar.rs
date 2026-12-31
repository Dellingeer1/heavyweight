//! Panel lateral: proyectos y agentes, expandido o como rail de iconos.

use std::time::Instant;

use hw_core::{
    AgentStatus, PaneId, PrStatus, Rect, Session, TaskId, TaskStatus, Workspace, WorkspaceId,
};
use hw_render::{FontStyle, Layer, Rgba};

use super::project_git::{ProjectGit, git_line_fit, project_git};
use super::{
    AgentRow, DASHBOARD_GAP, Hit, HitBox, SIDEBAR_ITEM_H, c, ca, elapsed, spinner, status_color,
    subagents_label,
};
use crate::App;
use crate::keys::Action;

fn dashboard_tooltip(shortcut: Option<&str>) -> String {
    match shortcut {
        Some(s) if !s.is_empty() => format!("Todas las tareas ({s})"),
        _ => "Todas las tareas".to_string(),
    }
}

fn open_tasks_count(session: &Session) -> usize {
    session
        .workspaces
        .iter()
        .flat_map(|w| &w.tasks)
        .filter(|t| !t.is_closed())
        .count()
}

fn draw_list_icon(l: &mut Layer, r: Rect, s: f32, color: Rgba) {
    let dot = (2.0 * s).round().max(1.0);
    let gap = (2.0 * s).round().max(1.0);
    let bar_w = (8.0 * s).round().max(2.0);
    let bar_h = (1.5 * s).round().max(1.0);
    let step = (4.0 * s).round().max(2.0);
    let iw = dot + gap + bar_w;
    let ih = 2.0 * step + dot;
    let x0 = (r.x + (r.w - iw) / 2.0).round();
    let y0 = (r.y + (r.h - ih) / 2.0).round();
    let bar_dy = ((dot - bar_h) / 2.0).floor();
    for i in 0..3 {
        let ry = y0 + i as f32 * step;
        l.rect(x0, ry, dot, dot, color);
        l.rect(x0 + dot + gap, ry + bar_dy, bar_w, bar_h, color);
    }
}

fn sidebar_agent_tooltip(a: &AgentRow, title: &str) -> String {
    format!("{} · {title}", a.name)
}

fn agent_status_meta(since_text: &str, subagents: usize) -> String {
    match subagents_label(subagents) {
        Some(sub) => format!(" · {since_text} · {sub}"),
        None => format!(" · {since_text}"),
    }
}

fn rail_agent_tooltip(a: &AgentRow) -> String {
    match a.display_title() {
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
    }
}

fn sidebar_workspace_tooltip(git: Option<&ProjectGit>) -> Option<String> {
    git.map(|g| g.tooltip.as_str())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

fn project_git_tooltip(git: &ProjectGit, shortcut: Option<&str>) -> String {
    let review = match shortcut {
        Some(s) if !s.is_empty() => format!("Ver los cambios ({s})"),
        _ => "Ver los cambios".to_string(),
    };
    if git.tooltip.is_empty() {
        review
    } else {
        format!("{} · {review}", git.tooltip)
    }
}

fn rail_workspace_tooltip(name: &str, git: Option<&ProjectGit>) -> String {
    match git.map(|g| g.tooltip.as_str()).filter(|t| !t.is_empty()) {
        Some(tip) => format!("{name} · {tip}"),
        None => name.to_string(),
    }
}

fn workspace_prs<'a>(
    ws: &Workspace,
    pr_status: impl Fn(TaskId) -> Option<&'a PrStatus>,
) -> Vec<(u64, Option<&'a PrStatus>)> {
    ws.tasks
        .iter()
        .filter(|task| task.status == TaskStatus::WithPr)
        .filter_map(|task| task.pr.as_ref().map(|pr| (pr.number, pr_status(task.id))))
        .collect()
}

struct WsItem {
    id: WorkspaceId,
    idx: usize,
    name: String,
    initials: String,
    panes: Vec<PaneId>,
    ntabs: usize,
    git: Option<ProjectGit>,
}

impl App {
    fn draw_dashboard_row(&mut self, l: &mut Layer, r: Rect, allow_hover: bool) {
        let s = self.scale;
        let t = self.theme.clone();
        let active = self.session.dashboard;
        if active && self.nav.is_some() {
            l.bordered(
                r.x,
                r.y,
                r.w,
                r.h,
                7.0 * s,
                c(t.active_bg),
                1.5 * s,
                ca(t.accent, 0.9),
            );
        } else if active {
            l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.active_bg));
        } else if allow_hover && self.hovered(r) {
            l.rounded(r.x, r.y, r.w, r.h, 7.0 * s, c(t.hover_bg));
        }
        let av = 22.0 * s;
        let ax = r.x + 8.0 * s;
        let ay = r.y + (r.h - av) / 2.0;
        let icon_box = Rect::new(ax, ay, av, av);
        l.rounded(
            icon_box.x,
            icon_box.y,
            icon_box.w,
            icon_box.h,
            6.0 * s,
            ca(t.accent, 0.14),
        );
        draw_list_icon(l, icon_box, s, c(t.accent));
        let open = open_tasks_count(&self.session);
        let cnt = (open > 0).then(|| format!("{open}"));
        let cw = cnt
            .as_deref()
            .map_or(0.0, |text| self.ts().measure(text, FontStyle::UiSmall));
        let right_w = if open == 0 { 0.0 } else { cw + 10.0 * s };
        let (ua, uh) = self.ts().ui_line(FontStyle::Ui);
        let fg = if active { c(t.text_bright) } else { c(t.text) };
        let base = (r.y + (r.h - uh) / 2.0 + ua).round();
        let ts = self.ts();
        l.text(
            ts,
            "Todas las tareas",
            ax + av + 10.0 * s,
            base,
            FontStyle::Ui,
            fg,
            (r.w - av - 26.0 * s - right_w).max(0.0),
        );
        if let Some(cnt) = cnt {
            let ts = self.ts();
            let (sa2, sh2) = ts.ui_line(FontStyle::UiSmall);
            l.text(
                ts,
                &cnt,
                r.right() - 10.0 * s - cw,
                (r.y + (r.h - sh2) / 2.0 + sa2).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                cw + 4.0 * s,
            );
        }
    }

    fn draw_rail_dashboard(&mut self, l: &mut Layer, sb_x: f32, r: Rect, allow_hover: bool) {
        let s = self.scale;
        let t = self.theme.clone();
        let active = self.session.dashboard;
        let hover = allow_hover && self.hovered(r);
        let bg_alpha = if active {
            0.32
        } else if hover {
            0.26
        } else {
            0.14
        };
        l.rounded(r.x, r.y, r.w, r.h, 8.0 * s, ca(t.accent, bg_alpha));
        if active {
            l.rounded(
                sb_x + 2.0 * s,
                r.y + 6.0 * s,
                3.0 * s,
                r.h - 12.0 * s,
                1.5 * s,
                c(t.accent),
            );
            if self.nav.is_some() {
                l.bordered(r.x, r.y, r.w, r.h, 8.0 * s, 0, 1.5 * s, ca(t.accent, 0.9));
            } else {
                l.bordered(r.x, r.y, r.w, r.h, 8.0 * s, 0, 1.0 * s, ca(t.accent, 0.7));
            }
        }
        draw_list_icon(l, r, s, c(t.accent));
    }

    fn draw_workspace_row(
        &mut self,
        l: &mut Layer,
        r: Rect,
        item: &WsItem,
        floating: bool,
        allow_hover: bool,
    ) -> Option<Rect> {
        let s = self.scale;
        let t = self.theme.clone();
        let active = !self.session.dashboard && item.idx == self.session.active;
        let empty = item.ntabs == 0;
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
        } else if active && self.nav.is_some() {
            l.bordered(
                r.x,
                r.y,
                r.w,
                r.h,
                7.0 * s,
                c(t.active_bg),
                1.5 * s,
                ca(t.accent, 0.9),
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
        l.rounded(
            ax,
            ay,
            av,
            av,
            6.0 * s,
            ca(col, if empty { 0.10 } else { 0.22 }),
        );
        let ts = self.ts();
        let iw = ts.measure(&item.initials, FontStyle::UiSmallBold);
        let (sa, sh) = ts.ui_line(FontStyle::UiSmallBold);
        l.text(
            ts,
            &item.initials,
            (ax + (av - iw) / 2.0).round(),
            (ay + (av - sh) / 2.0 + sa).round(),
            FontStyle::UiSmallBold,
            if empty { ca(col, 0.45) } else { c(col) },
            av,
        );
        let (ua, uh, sa2, sh2) = {
            let ts = self.ts();
            let (ua, uh) = ts.ui_line(FontStyle::Ui);
            let (sa2, sh2) = ts.ui_line(FontStyle::UiSmall);
            (ua, uh, sa2, sh2)
        };
        let fg = if active || floating {
            c(t.text_bright)
        } else if empty {
            c(t.text_dim)
        } else {
            c(t.text)
        };
        let line_gap = 1.0 * s;
        let name_top = if item.git.is_some() {
            r.y + (r.h - (uh + line_gap + sh2)) / 2.0
        } else {
            r.y + (r.h - uh) / 2.0
        };
        let name_x = ax + av + 10.0 * s;
        let right_w = if empty { 0.0 } else { 40.0 * s };
        let ts = self.ts();
        l.text(
            ts,
            &item.name,
            name_x,
            (name_top + ua).round(),
            FontStyle::Ui,
            fg,
            r.w - av - 26.0 * s - right_w,
        );
        let mut git_rect = None;
        if let Some(git) = &item.git {
            let right_edge = r.right() - 10.0 * s;
            let avail = (right_edge - name_x).max(0.0);
            let gap = 8.0 * s;
            let min_branch = 24.0 * s;
            let git_top = name_top + uh + line_gap;
            let git_hit = Rect::new(
                name_x,
                git_top - 2.0 * s,
                (r.right() - name_x).max(0.0),
                sh2 + 4.0 * s,
            );
            let git_hover = allow_hover && self.hovered(git_hit);
            git_rect = Some(git_hit);
            let git_base = (git_top + sa2).round();
            let ts = self.ts();
            let branch_w = if git.branch.is_empty() {
                0.0
            } else {
                ts.measure(&git.branch, FontStyle::UiSmall)
            };
            let counters_w = if git.counters.is_empty() {
                0.0
            } else {
                ts.measure(&git.counters, FontStyle::UiSmall)
            };
            let pr_w = git
                .pr
                .as_ref()
                .map_or(0.0, |(label, _)| ts.measure(label, FontStyle::UiSmall));
            let (branch_fit, show_counters, show_pr) =
                git_line_fit(branch_w, counters_w, pr_w, gap, min_branch, avail);
            let mut gx = name_x;
            if branch_fit > 0.0 {
                let branch_color = if git_hover {
                    c(t.text_bright)
                } else {
                    c(t.text_dim)
                };
                let w = l.text(
                    ts,
                    &git.branch,
                    gx,
                    git_base,
                    FontStyle::UiSmall,
                    branch_color,
                    branch_fit,
                );
                gx += w + gap;
            }
            if show_counters {
                let counters_color = if empty { c(t.text_dim) } else { c(t.text) };
                let w = l.text(
                    ts,
                    &git.counters,
                    gx,
                    git_base,
                    FontStyle::UiSmall,
                    counters_color,
                    (right_edge - gx + 0.5).max(0.0),
                );
                gx += w + gap;
            }
            if show_pr && let Some((label, color)) = &git.pr {
                l.text(
                    ts,
                    label,
                    gx,
                    git_base,
                    FontStyle::UiSmall,
                    c(*color),
                    (right_edge - gx + 0.5).max(0.0),
                );
            }
        }
        if !empty {
            // Derecha: estado agregado + número de tabs.
            let cnt = format!("{}", item.ntabs);
            let ts = self.ts();
            let cw = ts.measure(&cnt, FontStyle::UiSmall);
            l.text(
                ts,
                &cnt,
                r.right() - 10.0 * s - cw,
                (name_top + (uh - sh2) / 2.0 + sa2).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                right_w,
            );
            if let Some(st) = self.aggregate(item.panes.iter().copied()) {
                self.dot(
                    l,
                    r.right() - 22.0 * s - cw,
                    name_top + uh / 2.0,
                    7.0 * s,
                    status_color(self, st),
                    None,
                );
            }
        }
        git_rect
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
        let active = !self.session.dashboard && item.idx == self.session.active;
        let empty = item.ntabs == 0;
        let col = t.avatar_color(&item.name);
        let hover = allow_hover && self.hovered(r);
        if floating {
            l.rounded(r.x, r.y, r.w, r.h, 8.0 * s, c(t.sidebar_bg));
        }
        let bg_alpha = if active || floating {
            0.32
        } else if hover {
            if empty { 0.16 } else { 0.26 }
        } else if empty {
            0.09
        } else {
            0.18
        };
        l.rounded(r.x, r.y, r.w, r.h, 8.0 * s, ca(col, bg_alpha));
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
            if self.nav.is_some() {
                l.bordered(r.x, r.y, r.w, r.h, 8.0 * s, 0, 1.5 * s, ca(t.accent, 0.9));
            } else {
                l.bordered(r.x, r.y, r.w, r.h, 8.0 * s, 0, 1.0 * s, ca(col, 0.7));
            }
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
            if empty { ca(col, 0.45) } else { c(col) },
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
            .map(|(idx, w)| {
                let prs = workspace_prs(w, |id| self.pr_states.get(id));
                let git = project_git(self.git_status(&w.root), &prs, &self.theme);
                WsItem {
                    id: w.id,
                    idx,
                    name: w.name.clone(),
                    initials: w.initials(),
                    panes: w.all_tabs().flat_map(|t| t.tree.leaves()).collect(),
                    ntabs: w.all_tabs().count(),
                    git,
                }
            })
            .collect()
    }

    pub(super) fn draw_sidebar(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        sb: Rect,
        now: Instant,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        let x = sb.x;
        let inner_w = sb.w;
        let drag = self.workspace_drag();
        let allow_hover = drag.is_none();

        if !self.session.workspaces.is_empty() {
            let dr = Rect::new(
                x + 6.0 * s,
                sb.y + 12.0 * s,
                inner_w - 12.0 * s,
                SIDEBAR_ITEM_H * s,
            );
            self.draw_dashboard_row(l, dr, allow_hover);
            let shortcut = self
                .keymap
                .chord_for(Action::Dashboard)
                .map(|ch| ch.to_symbols());
            hits.push(HitBox {
                rect: dr,
                hit: Hit::Dashboard,
                tooltip: Some(dashboard_tooltip(shortcut.as_deref())),
            });
        }

        let y = sb.y + 12.0 * s + (SIDEBAR_ITEM_H + DASHBOARD_GAP) * s;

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
        let review_shortcut = self
            .keymap
            .chord_for(Action::ReviewProject)
            .map(|ch| ch.to_symbols());
        let mut dragged_item: Option<(WsItem, f32)> = None;

        for item in ws_list {
            let iy = layout.list_top + item.idx as f32 * layout.pitch;
            let r = Rect::new(x + 6.0 * s, iy, inner_w - 12.0 * s, layout.item_h);
            hits.push(HitBox {
                rect: r,
                hit: Hit::Workspace(item.idx),
                tooltip: sidebar_workspace_tooltip(item.git.as_ref()),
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
            } else if let Some(git_rect) = self.draw_workspace_row(l, r, &item, false, allow_hover)
                && let Some(git) = &item.git
            {
                hits.push(HitBox {
                    rect: git_rect,
                    hit: Hit::ProjectGit(item.idx),
                    tooltip: Some(project_git_tooltip(git, review_shortcut.as_deref())),
                });
            }
        }
        if let Some((item, offset_y)) = dragged_item {
            let max_y =
                layout.list_top + layout.visible_count.saturating_sub(1) as f32 * layout.pitch;
            let drag_y = (self.mouse.1 - offset_y).clamp(layout.list_top, max_y);
            let r = Rect::new(x + 6.0 * s, drag_y, inner_w - 12.0 * s, layout.item_h);
            let _ = self.draw_workspace_row(l, r, &item, true, false);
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
            let row_title = a.display_title();
            let rh = if row_title.is_some() {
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
            let (status_y, tooltip) = if let Some(title) = row_title {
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
                let tip = (natural_w > max_w).then(|| sidebar_agent_tooltip(&a, title));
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
            let el = agent_status_meta(&elapsed(a.since), a.subagents);
            let ts = self.ts();
            l.text(
                ts,
                &el,
                tx + lw,
                (status_y + sa).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                (r.right() - tx - lw - 8.0 * s).max(0.0),
            );
            hits.push(HitBox {
                rect: r,
                hit: Hit::Agent(a.pane),
                tooltip,
            });
            ay += rh + 4.0 * s;
        }
    }

    pub(super) fn draw_rail(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        sb: Rect,
        _now: Instant,
    ) {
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

        if !self.session.workspaces.is_empty() {
            let dr = Rect::new(cx - av / 2.0, sb.y + 10.0 * s, av, av);
            self.draw_rail_dashboard(l, sb.x, dr, allow_hover);
            let shortcut = self
                .keymap
                .chord_for(Action::Dashboard)
                .map(|ch| ch.to_symbols());
            hits.push(HitBox {
                rect: dr,
                hit: Hit::Dashboard,
                tooltip: Some(dashboard_tooltip(shortcut.as_deref())),
            });
        }

        for item in ws_list {
            let iy = layout.list_top + item.idx as f32 * layout.pitch;
            let r = Rect::new(cx - av / 2.0, iy, av, av);
            hits.push(HitBox {
                rect: r,
                hit: Hit::Workspace(item.idx),
                tooltip: Some(rail_workspace_tooltip(&item.name, item.git.as_ref())),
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
            hits.push(HitBox {
                rect: r,
                hit: Hit::Agent(a.pane),
                tooltip: Some(rail_agent_tooltip(&a)),
            });
            ay += box_sz + 10.0 * s;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use hw_core::{AgentStatus, PaneId, PrChecks, PrInfo, PrPhase, PrStatus, Session, TaskStatus};

    use super::{
        ProjectGit, agent_status_meta, dashboard_tooltip, open_tasks_count, project_git_tooltip,
        rail_agent_tooltip, rail_workspace_tooltip, sidebar_agent_tooltip,
        sidebar_workspace_tooltip, workspace_prs,
    };
    use crate::view::AgentRow;

    fn sample_row(task: Option<&str>, title: Option<&str>) -> AgentRow {
        AgentRow {
            pane: PaneId(7),
            name: "Claude".into(),
            title: title.map(str::to_string),
            task: task.map(str::to_string),
            status: AgentStatus::Working,
            workspace: "heavyweight".into(),
            tab: 1,
            since: Instant::now(),
            subagents: 0,
        }
    }

    #[test]
    fn tooltips_de_sidebar_y_rail_usan_titulo_de_tarea() {
        let task_row = sample_row(Some("Arreglar login"), Some("Chat interno"));
        let display = task_row.display_title().unwrap();
        assert_eq!(
            sidebar_agent_tooltip(&task_row, display),
            "Claude · Arreglar login"
        );
        assert_eq!(
            rail_agent_tooltip(&task_row),
            format!(
                "Claude · Arreglar login (heavyweight 2 — {})",
                AgentStatus::Working.label()
            )
        );

        let empty_task_row = sample_row(Some(""), Some("Chat interno"));
        assert_eq!(
            rail_agent_tooltip(&empty_task_row),
            format!(
                "Claude · Chat interno (heavyweight 2 — {})",
                AgentStatus::Working.label()
            )
        );

        let plain_row = sample_row(None, None);
        assert_eq!(
            rail_agent_tooltip(&plain_row),
            format!("Claude · heavyweight 2 — {}", AgentStatus::Working.label())
        );
    }

    #[test]
    fn tooltip_del_dashboard_incluye_atajo_si_existe() {
        assert_eq!(dashboard_tooltip(Some("⌘⇧L")), "Todas las tareas (⌘⇧L)");
        assert_eq!(dashboard_tooltip(None), "Todas las tareas");
        assert_eq!(dashboard_tooltip(Some("")), "Todas las tareas");
    }

    #[test]
    fn conteo_de_tareas_abiertas_excluye_cerradas_en_todos_los_proyectos() {
        let mut session = Session::new();
        assert_eq!(open_tasks_count(&session), 0);

        session.add_workspace(PathBuf::from("/tmp/uno"));
        let _t1 = session.add_task("A".into(), String::new(), 1).unwrap();
        let _t2 = session.add_task("B".into(), String::new(), 2).unwrap();
        session.workspaces[0].tasks[0].status = TaskStatus::Active;
        session.workspaces[0].tasks[1].status = TaskStatus::Closed;

        session.add_workspace(PathBuf::from("/tmp/dos"));
        let _t3 = session.add_task("C".into(), String::new(), 3).unwrap();
        let _t4 = session.add_task("D".into(), String::new(), 4).unwrap();
        session.workspaces[1].tasks[1].status = TaskStatus::Closed;

        assert_eq!(open_tasks_count(&session), 2);
    }

    #[test]
    fn meta_de_estado_en_sidebar_incluye_subagentes() {
        assert_eq!(agent_status_meta("5s", 0), " · 5s");
        assert_eq!(agent_status_meta("5s", 1), " · 5s · 1 subagente");
        assert_eq!(agent_status_meta("2m", 3), " · 2m · 3 subagentes");
    }

    #[test]
    fn tooltips_de_proyecto_en_sidebar_y_rail() {
        assert_eq!(sidebar_workspace_tooltip(None), None);
        assert_eq!(rail_workspace_tooltip("heavyweight", None), "heavyweight");

        let empty_tip = ProjectGit {
            branch: String::new(),
            counters: String::new(),
            pr: None,
            tooltip: String::new(),
        };
        assert_eq!(sidebar_workspace_tooltip(Some(&empty_tip)), None);
        assert_eq!(
            rail_workspace_tooltip("heavyweight", Some(&empty_tip)),
            "heavyweight"
        );

        let git = ProjectGit {
            branch: "main".into(),
            counters: "±2".into(),
            pr: None,
            tooltip: "main · 2 archivos sin commitear".into(),
        };
        assert_eq!(
            sidebar_workspace_tooltip(Some(&git)),
            Some("main · 2 archivos sin commitear".into())
        );
        assert_eq!(
            rail_workspace_tooltip("heavyweight", Some(&git)),
            "heavyweight · main · 2 archivos sin commitear"
        );
        assert_eq!(
            project_git_tooltip(&git, Some("⌘⌥V")),
            "main · 2 archivos sin commitear · Ver los cambios (⌘⌥V)"
        );
        assert_eq!(
            project_git_tooltip(&git, None),
            "main · 2 archivos sin commitear · Ver los cambios"
        );
        assert_eq!(
            project_git_tooltip(&empty_tip, Some("⌘⌥V")),
            "Ver los cambios (⌘⌥V)"
        );
        assert_eq!(project_git_tooltip(&empty_tip, None), "Ver los cambios");
    }

    #[test]
    fn workspace_prs_filtra_solo_tareas_with_pr_con_pr() {
        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/repo"));
        let t_with_pr = session.add_task("Con PR".into(), String::new(), 1).unwrap();
        let t_sin_pr = session.add_task("Sin PR".into(), String::new(), 2).unwrap();
        let t_active = session.add_task("Activa".into(), String::new(), 3).unwrap();
        let t_closed = session
            .add_task("Cerrada".into(), String::new(), 4)
            .unwrap();

        let ws = &mut session.workspaces[0];
        ws.tasks[0].status = TaskStatus::WithPr;
        ws.tasks[0].pr = Some(PrInfo {
            number: 9,
            url: "https://example.com/9".into(),
        });
        ws.tasks[1].status = TaskStatus::WithPr;
        ws.tasks[2].status = TaskStatus::Active;
        ws.tasks[2].pr = Some(PrInfo {
            number: 10,
            url: "https://example.com/10".into(),
        });
        ws.tasks[3].status = TaskStatus::Closed;
        ws.tasks[3].pr = Some(PrInfo {
            number: 11,
            url: "https://example.com/11".into(),
        });

        let status = PrStatus {
            phase: PrPhase::Open,
            draft: false,
            checks: PrChecks::Passed,
            list: Vec::new(),
            changes_requested: false,
            approved: false,
            conflict: false,
            head: String::new(),
        };
        let prs = workspace_prs(ws, |id| (id == t_with_pr).then_some(&status));
        assert_eq!(prs, vec![(9, Some(&status))]);
        let _ = (t_sin_pr, t_active, t_closed);
    }
}
