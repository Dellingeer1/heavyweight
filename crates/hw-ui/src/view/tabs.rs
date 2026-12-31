//! Barra de título: tabs del proyecto activo y sus nombres.

use hw_core::agent::display_name;
use hw_core::{
    AgentStatus, MainScreen, Rect, ReviewTarget, Session, TaskId, Workspace, WorkspaceView,
};
use hw_render::{FontStyle, Layer};

use super::overlays::slice_around_cursor;
use super::task_list::{FINISH_TIP, finish_label};
use super::titles::{agent_chat_title, clean_title};
use super::{GAP, Hit, HitBox, TITLE_H, c, ca, status_color};
use crate::App;
use crate::actions::viewed_task_tab_block;
use crate::keys::{Action, Keymap};
use crate::update::update_indicator;

const BACK_TO_LIST_LABEL: &str = "← Tareas";
const REVIEW_LABEL: &str = "Cambios";

fn screen_label(screen: MainScreen, name: Option<&str>, with_commits: bool) -> String {
    let mut label = match screen {
        MainScreen::Review(_) => REVIEW_LABEL,
        MainScreen::Files(_) => "Archivos",
        MainScreen::Search(_) => "Buscar",
    }
    .to_string();
    if let Some(name) = name {
        label.push_str(" · ");
        label.push_str(name);
    }
    if with_commits {
        label.push_str(" · con los commits sin subir");
    }
    label
}

pub(crate) fn show_new_tab_button(session: &Session) -> bool {
    !session.dashboard
        && session.screen.is_none()
        && session
            .active_workspace()
            .is_some_and(|ws| ws.view != WorkspaceView::List)
        && viewed_task_tab_block(session).is_none()
}

fn finishable_task(ws: &Workspace) -> Option<TaskId> {
    let WorkspaceView::Task(id) = ws.view else {
        return None;
    };
    ws.tasks
        .iter()
        .any(|t| t.id == id && !t.is_closed() && !t.tabs.is_empty())
        .then_some(id)
}

fn reviewable_task(ws: &Workspace) -> Option<TaskId> {
    let WorkspaceView::Task(id) = ws.view else {
        return None;
    };
    ws.tasks
        .iter()
        .any(|t| t.id == id && !t.is_closed() && t.has_workdir())
        .then_some(id)
}

pub(crate) fn review_task_tooltip(keymap: &Keymap) -> String {
    match keymap.chord_for(Action::ReviewTask) {
        Some(c) => format!("Ver los cambios ({})", c.to_symbols()),
        None => "Ver los cambios".into(),
    }
}

pub(crate) fn task_card_tooltip(keymap: &Keymap) -> String {
    match keymap.chord_for(Action::TaskCard) {
        Some(c) => format!("Ficha de la tarea ({})", c.to_symbols()),
        None => "Ficha de la tarea".into(),
    }
}

fn fit_task_bar_buttons(
    review_w: Option<f32>,
    finish_w: Option<f32>,
    gap: f32,
    avail: f32,
) -> (bool, bool) {
    match (review_w, finish_w) {
        (Some(rw), Some(fw)) => {
            if rw + gap + fw <= avail {
                (true, true)
            } else if fw <= avail {
                (false, true)
            } else {
                (false, false)
            }
        }
        (Some(rw), None) => (rw <= avail, false),
        (None, Some(fw)) => (false, fw <= avail),
        (None, None) => (false, false),
    }
}

pub(crate) fn back_to_list_tooltip(keymap: &Keymap) -> String {
    match keymap.chord_for(Action::TaskList) {
        Some(c) => format!("Lista de tareas ({})", c.to_symbols()),
        None => "Lista de tareas".into(),
    }
}

pub(crate) fn bar_path(ws: &Workspace) -> &std::path::Path {
    if let WorkspaceView::Task(id) = ws.view
        && let Some(p) = ws
            .tasks
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.worktree.as_deref())
    {
        return p;
    }
    &ws.root
}

pub(crate) fn fit_path_tail(
    path: &str,
    max_w: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> (String, bool) {
    if measure(path) <= max_w {
        return (path.to_string(), false);
    }
    for (idx, _) in path.match_indices('/') {
        if idx == 0 {
            continue;
        }
        let candidate = format!("…{}", &path[idx..]);
        if measure(&candidate) <= max_w {
            return (candidate, true);
        }
    }
    for (idx, _) in path.char_indices().skip(1) {
        let candidate = format!("…{}", &path[idx..]);
        if measure(&candidate) <= max_w {
            return (candidate, true);
        }
    }
    ("…".to_string(), true)
}

impl App {
    pub(super) fn draw_tabs(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, x0: f32, win_w: f32) {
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

        let screen = self.session.screen;
        let global = self.session.dashboard || screen.is_some();
        let content_right = if global || ws.view == WorkspaceView::List {
            let label = if let Some(screen) = screen {
                let name = match screen.target() {
                    ReviewTarget::Task(id) => self
                        .session
                        .task(id)
                        .map(|task| task.title.trim())
                        .filter(|title| !title.is_empty()),
                    ReviewTarget::Project(id) => self
                        .session
                        .workspaces
                        .iter()
                        .find(|w| w.id == id)
                        .map(|w| w.name.trim())
                        .filter(|name| !name.is_empty()),
                };
                let with_commits = matches!(screen, MainScreen::Review(ReviewTarget::Project(_)))
                    && self.review.as_ref().is_some_and(|r| r.base.is_some());
                screen_label(screen, name, with_commits)
            } else if self.session.dashboard {
                "Todas las tareas".to_string()
            } else {
                format!("Tareas · {}", ws.name)
            };
            let avail = (max_right - x0).max(0.0);
            let ts = self.ts();
            let drawn = l.text(ts, &label, x0, baseline, FontStyle::Ui, c(t.text), avail);
            x0 + drawn
        } else {
            let back_pad_x = 8.0 * s;
            let back_tw = self.ts().measure(BACK_TO_LIST_LABEL, FontStyle::Ui);
            let back_w = (back_tw + 2.0 * back_pad_x).round();
            let back_r = Rect::new(x, y, back_w, pill_h);
            let back_hover = self.settings.is_none()
                && self.shortcuts.is_none()
                && self.picker.is_none()
                && self.hovered(back_r);
            if back_hover {
                l.rounded(
                    back_r.x,
                    back_r.y,
                    back_r.w,
                    back_r.h,
                    7.0 * s,
                    c(t.hover_bg),
                );
            }
            {
                let ts = self.ts();
                l.text(
                    ts,
                    BACK_TO_LIST_LABEL,
                    back_r.x + back_pad_x,
                    baseline,
                    FontStyle::Ui,
                    if back_hover {
                        c(t.text_bright)
                    } else {
                        c(t.text_dim)
                    },
                    back_tw + 2.0,
                );
            }
            hits.push(HitBox {
                rect: back_r,
                hit: Hit::BackToList,
                tooltip: Some(back_to_list_tooltip(&self.keymap)),
            });
            x = back_r.right() + 6.0 * s;

            let current_tabs = ws.current_tabs();
            let active_idx = if ws.showing_task_card().is_some() {
                None
            } else {
                ws.current_active_index()
            };
            let show_new_tab = show_new_tab_button(&self.session);
            let plus_w = if show_new_tab { pill_h } else { 0.0 };

            struct TabItem {
                label: String,
                num: String,
                num_w: f32,
                natural_w: f32,
                agent: Option<AgentStatus>,
                agent_name: Option<String>,
                editing: bool,
            }

            let mut items = Vec::with_capacity(current_tabs.len());
            let mut total_natural_w = 0.0f32;
            let mut total_fixed_w = 0.0f32;
            for (i, tab) in current_tabs.iter().enumerate() {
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

            let new_tab_reserve = if show_new_tab { pill_h + 6.0 * s } else { 0.0 };

            if let WorkspaceView::Task(task_id) = ws.view
                && let Some(title) = ws
                    .tasks
                    .iter()
                    .find(|task| task.id == task_id)
                    .map(|task| task.title.as_str())
                    .filter(|title| !title.is_empty())
            {
                let avail_after_back = (max_right - x - plus_w - 16.0 * s).max(0.0);
                let title_cap = if current_tabs.is_empty() {
                    220.0 * s
                } else {
                    (160.0 * s).min(avail_after_back * 0.35)
                }
                .min(avail_after_back);
                if title_cap > 16.0 * s {
                    l.rect(
                        x,
                        y + 6.0 * s,
                        (1.0 * s).max(1.0),
                        pill_h - 12.0 * s,
                        c(t.border),
                    );
                    x += 8.0 * s;
                    if current_tabs.is_empty() {
                        let ts = self.ts();
                        let drawn = l.text(
                            ts,
                            title,
                            x,
                            baseline,
                            FontStyle::Ui,
                            c(t.text_dim),
                            title_cap,
                        );
                        x += drawn.min(title_cap) + 8.0 * s;
                    } else {
                        let card_pad_x = 10.0 * s;
                        let title_w = self.ts().measure(title, FontStyle::Ui).min(title_cap);
                        let rect = Rect::new(x, y, (title_w + 2.0 * card_pad_x).round(), pill_h);
                        let active = ws.showing_task_card() == Some(task_id);
                        let hover = self.hovered(rect);
                        if active {
                            l.rounded(rect.x, rect.y, rect.w, rect.h, 7.0 * s, c(t.active_bg));
                        } else if hover {
                            l.rounded(rect.x, rect.y, rect.w, rect.h, 7.0 * s, c(t.hover_bg));
                        }
                        let fg = if active {
                            c(t.text_bright)
                        } else {
                            c(t.text_dim)
                        };
                        let ts = self.ts();
                        l.text(
                            ts,
                            title,
                            rect.x + card_pad_x,
                            baseline,
                            FontStyle::Ui,
                            fg,
                            title_cap,
                        );
                        hits.push(HitBox {
                            rect,
                            hit: Hit::TaskCard(task_id),
                            tooltip: Some(task_card_tooltip(&self.keymap)),
                        });
                        x = rect.right() + 8.0 * s;
                    }
                }
            }

            let pad_x = 8.0 * s;
            let btn_gap = 6.0 * s;
            let review_id = reviewable_task(&ws);
            let finish_id = finishable_task(&ws).filter(|&id| !self.task_busy(id));
            let review_info = review_id.map(|id| {
                let text_w = self.ts().measure(REVIEW_LABEL, FontStyle::Ui);
                let w = (text_w + 2.0 * pad_x).round();
                (id, text_w, w)
            });
            let finish_info = finish_id.map(|id| {
                let armed = self.finish_armed(id);
                let label = finish_label(armed);
                let text_w = self.ts().measure(label, FontStyle::Ui);
                let w = (text_w + 2.0 * pad_x).round();
                (id, armed, label, text_w, w)
            });
            let tabs_w = total_natural_w + new_tab_reserve + 8.0 * s;
            let avail_btns = max_right - x - tabs_w - 8.0 * s;
            let (show_review, show_finish) = fit_task_bar_buttons(
                review_info.map(|(_, _, w)| w),
                finish_info.map(|(_, _, _, _, w)| w),
                btn_gap,
                avail_btns,
            );
            if show_review && let Some((id, text_w, w)) = review_info {
                let rect = Rect::new(x, y + 2.0 * s, w, pill_h - 4.0 * s);
                let hover = self.settings.is_none()
                    && self.shortcuts.is_none()
                    && self.picker.is_none()
                    && self.hovered(rect);
                let (bg, border, fg) = if hover {
                    (c(t.hover_bg), ca(t.text_dim, 0.45), t.text_bright)
                } else {
                    (ca(t.active_bg, 0.7), ca(t.text_dim, 0.25), t.text)
                };
                l.bordered(rect.x, rect.y, rect.w, rect.h, 6.0 * s, bg, 1.0 * s, border);
                let ts = self.ts();
                l.text(
                    ts,
                    REVIEW_LABEL,
                    rect.x + pad_x,
                    baseline,
                    FontStyle::Ui,
                    c(fg),
                    text_w + 2.0,
                );
                hits.push(HitBox {
                    rect,
                    hit: Hit::TaskReview(id),
                    tooltip: Some(review_task_tooltip(&self.keymap)),
                });
                x = rect.right() + if show_finish { btn_gap } else { 8.0 * s };
            }
            if show_finish && let Some((id, armed, label, text_w, w)) = finish_info {
                let rect = Rect::new(x, y + 2.0 * s, w, pill_h - 4.0 * s);
                let hover = self.settings.is_none()
                    && self.shortcuts.is_none()
                    && self.picker.is_none()
                    && self.hovered(rect);
                let (bg, border, fg) = if armed {
                    (ca(t.blocked, 0.14), ca(t.blocked, 0.55), t.blocked)
                } else if hover {
                    (c(t.hover_bg), ca(t.text_dim, 0.45), t.text_bright)
                } else {
                    (ca(t.active_bg, 0.7), ca(t.text_dim, 0.25), t.text)
                };
                l.bordered(rect.x, rect.y, rect.w, rect.h, 6.0 * s, bg, 1.0 * s, border);
                let ts = self.ts();
                l.text(
                    ts,
                    label,
                    rect.x + pad_x,
                    baseline,
                    FontStyle::Ui,
                    c(fg),
                    text_w + 2.0,
                );
                hits.push(HitBox {
                    rect,
                    hit: Hit::TaskFinish(id),
                    tooltip: Some(FINISH_TIP.into()),
                });
                x = rect.right() + 8.0 * s;
            }

            if !current_tabs.is_empty() || show_new_tab {
                l.rect(
                    x,
                    y + 6.0 * s,
                    (1.0 * s).max(1.0),
                    pill_h - 12.0 * s,
                    c(t.border),
                );
                x += 8.0 * s;
            }

            let avail_tabs_w = (max_right - x - new_tab_reserve).max(120.0 * s);
            let max_label_w = if total_natural_w > avail_tabs_w && !items.is_empty() {
                ((avail_tabs_w - total_fixed_w) / items.len() as f32)
                    .clamp(56.0 * s, base_max_label_w)
            } else {
                base_max_label_w
            };

            for (i, item) in items.iter().enumerate() {
                let active = active_idx == Some(i);
                let dot_w = if item.agent.is_some() { 14.0 * s } else { 0.0 };
                let label_w = if item.editing {
                    max_label_w.max(base_max_label_w)
                } else {
                    item.natural_w.min(max_label_w)
                };
                let pw = (12.0 * s + item.num_w + 8.0 * s + label_w + dot_w + close_w + 6.0 * s)
                    .max(90.0 * s);
                if x + pw > max_right && active_idx.is_none_or(|a| i > a) && !item.editing {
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
                    let mut composed = edit.line.text().to_string();
                    let mut caret = edit.line.cursor().min(composed.len());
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
                    if edit.line.is_all_selected() && !vis.is_empty() && preedit.is_none() {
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
            if show_new_tab {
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
                pr.right()
            } else {
                x
            }
        };

        let nav = self.nav.is_some();
        if !nav {
            if let Some(ind) = update_indicator(self.update_status.as_ref()) {
                let style = if ind.accent {
                    FontStyle::UiSmallBold
                } else {
                    FontStyle::UiSmall
                };
                let (sa, sh, text_w) = {
                    let ts = self.ts();
                    let (sa, sh) = ts.ui_line(style);
                    let w = ts.measure(&ind.text, style).min(200.0 * s);
                    (sa, sh, w)
                };
                let pad_x = 10.0 * s;
                let bw = (text_w + 2.0 * pad_x).round();
                let bh = (sh + 8.0 * s).round();
                let bx = (win_w - GAP * s - 4.0 * s - bw).round();
                let by = ((TITLE_H * s - bh) / 2.0).round();
                if bx > content_right + 12.0 * s {
                    let rect = Rect::new(bx, by, bw, bh);
                    let hovered = ind.action.is_some() && self.hovered(rect);
                    let (bg, border, fg) = if ind.accent {
                        (
                            ca(t.accent, if hovered { 0.24 } else { 0.14 }),
                            ca(t.accent, if hovered { 0.85 } else { 0.55 }),
                            c(t.accent),
                        )
                    } else {
                        (
                            if hovered {
                                c(t.hover_bg)
                            } else {
                                ca(t.active_bg, 0.7)
                            },
                            ca(t.text_dim, if hovered { 0.45 } else { 0.25 }),
                            if hovered {
                                c(t.text_bright)
                            } else {
                                c(t.text_dim)
                            },
                        )
                    };
                    l.bordered(
                        rect.x,
                        rect.y,
                        rect.w,
                        rect.h,
                        rect.h / 2.0,
                        bg,
                        1.0 * s,
                        border,
                    );
                    let baseline = (rect.y + (rect.h - sh) / 2.0 + sa).round();
                    let ts = self.ts();
                    l.text(
                        ts,
                        &ind.text,
                        rect.x + pad_x,
                        baseline,
                        style,
                        fg,
                        200.0 * s,
                    );
                    hits.push(HitBox {
                        rect,
                        hit: Hit::UpdateIndicator,
                        tooltip: Some(ind.tooltip),
                    });
                }
            } else if !global {
                let path = hw_core::paths::tildify(bar_path(&ws));
                let ts = self.ts();
                let (sa, sh) = ts.ui_line(FontStyle::UiSmall);
                let (display, truncated) =
                    fit_path_tail(&path, 200.0 * s, |t| ts.measure(t, FontStyle::UiSmall));
                let pw = ts.measure(&display, FontStyle::UiSmall);
                let px = win_w - GAP * s - 8.0 * s - pw;
                if px > content_right + 12.0 * s {
                    let b = ((TITLE_H * s - sh) / 2.0 + sa).round();
                    l.text(
                        ts,
                        &display,
                        px,
                        b,
                        FontStyle::UiSmall,
                        c(t.text_dim),
                        200.0 * s,
                    );
                    if truncated {
                        hits.push(HitBox {
                            rect: Rect::new(px, ((TITLE_H * s - sh) / 2.0).round(), pw, sh),
                            hit: Hit::Titlebar,
                            tooltip: Some(path),
                        });
                    }
                }
            }
        }
    }

    pub fn tab_label(&self, tab: &hw_core::Tab) -> String {
        let ws_name = self.session.active_workspace().map(|w| w.name.as_str());
        self.tab_label_for(tab, ws_name)
    }

    pub fn tab_label_for(&self, tab: &hw_core::Tab, ws_name: Option<&str>) -> String {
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
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use hw_core::{MainScreen, ReviewTarget, Session, TaskId, WorkspaceId, WorkspaceView};

    use super::{
        back_to_list_tooltip, bar_path, finishable_task, fit_path_tail, fit_task_bar_buttons,
        review_task_tooltip, reviewable_task, screen_label, show_new_tab_button, task_card_tooltip,
    };
    use crate::keys::Keymap;

    #[test]
    fn titulo_de_cada_pantalla_con_y_sin_nombre() {
        let target = ReviewTarget::Project(WorkspaceId(1));
        let review = MainScreen::Review(target);
        let files = MainScreen::Files(target);
        let search = MainScreen::Search(target);

        assert_eq!(screen_label(files, Some("alfa"), false), "Archivos · alfa");
        assert_eq!(screen_label(files, None, false), "Archivos");
        assert_eq!(screen_label(search, Some("alfa"), false), "Buscar · alfa");
        assert_eq!(screen_label(search, None, false), "Buscar");
        assert_eq!(screen_label(review, Some("alfa"), false), "Cambios · alfa");
        assert_eq!(screen_label(review, None, false), "Cambios");
        assert_eq!(
            screen_label(review, Some("alfa"), true),
            "Cambios · alfa · con los commits sin subir"
        );
        assert_eq!(
            screen_label(review, None, true),
            "Cambios · con los commits sin subir"
        );
    }

    #[test]
    fn tooltip_volver_a_tareas_refleja_atajo_efectivo() {
        let default_km = Keymap::new(&BTreeMap::new());
        assert_eq!(back_to_list_tooltip(&default_km), "Lista de tareas (⌘L)");

        let mut custom = BTreeMap::new();
        custom.insert("cmd+l".into(), "none".into());
        custom.insert("cmd+shift+t".into(), "task_list".into());
        let custom_km = Keymap::new(&custom);
        assert_eq!(back_to_list_tooltip(&custom_km), "Lista de tareas (⌘⇧T)");

        let mut unbound = BTreeMap::new();
        unbound.insert("cmd+l".into(), "none".into());
        let unbound_km = Keymap::new(&unbound);
        assert_eq!(back_to_list_tooltip(&unbound_km), "Lista de tareas");
    }

    #[test]
    fn boton_nueva_terminal_se_oculta_en_tarea_pendiente_y_en_lista() {
        let mut session = Session::new();
        assert!(!show_new_tab_button(&session));

        session.add_workspace(PathBuf::from("/tmp/repo"));
        let tid = session
            .add_task("pendiente".into(), String::new(), 1)
            .unwrap();

        assert!(show_new_tab_button(&session));

        session.set_view(WorkspaceView::List);
        assert!(!show_new_tab_button(&session));

        session.set_view(WorkspaceView::Task(tid));
        assert!(!show_new_tab_button(&session));

        session.task_mut(tid).unwrap().worktree = Some(PathBuf::from("/tmp/wt"));
        assert!(show_new_tab_button(&session));

        let task = session.task_mut(tid).unwrap();
        task.worktree = None;
        task.use_worktree = false;
        assert!(!show_new_tab_button(&session));
        session.task_mut(tid).unwrap().status = hw_core::TaskStatus::Active;
        assert!(show_new_tab_button(&session));

        session.task_mut(tid).unwrap().status = hw_core::TaskStatus::Closed;
        assert!(!show_new_tab_button(&session));
    }

    #[test]
    fn boton_nueva_terminal_se_oculta_en_vista_global() {
        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/repo"));
        assert!(show_new_tab_button(&session));

        assert!(session.toggle_dashboard());
        assert!(!show_new_tab_button(&session));

        assert!(session.toggle_dashboard());
        assert!(show_new_tab_button(&session));
    }

    #[test]
    fn boton_terminar_solo_dentro_de_una_tarea_abierta() {
        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/repo"));
        let tid = session.add_task("t".into(), String::new(), 1).unwrap();
        assert_eq!(finishable_task(&session.workspaces[0]), None);
        session.set_view(WorkspaceView::List);
        assert_eq!(finishable_task(&session.workspaces[0]), None);
        session.set_view(WorkspaceView::Task(tid));
        assert_eq!(finishable_task(&session.workspaces[0]), None);
        session.add_task_tab(tid, PathBuf::from("/tmp/wt"));
        assert_eq!(finishable_task(&session.workspaces[0]), Some(tid));
        session.task_mut(tid).unwrap().status = hw_core::TaskStatus::Closed;
        assert_eq!(finishable_task(&session.workspaces[0]), None);
    }

    #[test]
    fn tooltip_cambios_refleja_atajo_efectivo() {
        let default_km = Keymap::new(&BTreeMap::new());
        assert_eq!(review_task_tooltip(&default_km), "Ver los cambios (⌘⇧V)");

        let mut custom = BTreeMap::new();
        custom.insert("cmd+shift+v".into(), "none".into());
        custom.insert("cmd+shift+d".into(), "review_task".into());
        assert_eq!(
            review_task_tooltip(&Keymap::new(&custom)),
            "Ver los cambios (⌘⇧D)"
        );

        let mut unbound = BTreeMap::new();
        unbound.insert("cmd+shift+v".into(), "none".into());
        assert_eq!(
            review_task_tooltip(&Keymap::new(&unbound)),
            "Ver los cambios"
        );
    }

    #[test]
    fn tooltip_ficha_refleja_atajo_efectivo() {
        let default_km = Keymap::new(&BTreeMap::new());
        assert_eq!(task_card_tooltip(&default_km), "Ficha de la tarea (⌘I)");

        let mut custom = BTreeMap::new();
        custom.insert("cmd+i".into(), "none".into());
        custom.insert("cmd+shift+i".into(), "task_card".into());
        assert_eq!(
            task_card_tooltip(&Keymap::new(&custom)),
            "Ficha de la tarea (⌘⇧I)"
        );

        let mut unbound = BTreeMap::new();
        unbound.insert("cmd+i".into(), "none".into());
        assert_eq!(
            task_card_tooltip(&Keymap::new(&unbound)),
            "Ficha de la tarea"
        );
    }

    #[test]
    fn boton_cambios_solo_en_tarea_abierta_con_carpeta() {
        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/repo"));
        let tid = session.add_task("t".into(), String::new(), 1).unwrap();
        assert_eq!(reviewable_task(&session.workspaces[0]), None);

        session.set_view(WorkspaceView::Task(tid));
        assert_eq!(reviewable_task(&session.workspaces[0]), None);

        session.task_mut(tid).unwrap().worktree = Some(PathBuf::from("/tmp/wt"));
        assert_eq!(reviewable_task(&session.workspaces[0]), Some(tid));

        let task = session.task_mut(tid).unwrap();
        task.worktree = None;
        task.use_worktree = false;
        assert_eq!(reviewable_task(&session.workspaces[0]), None);
        session.task_mut(tid).unwrap().status = hw_core::TaskStatus::Active;
        assert_eq!(reviewable_task(&session.workspaces[0]), Some(tid));

        session.task_mut(tid).unwrap().status = hw_core::TaskStatus::Closed;
        assert_eq!(reviewable_task(&session.workspaces[0]), None);
    }

    #[test]
    fn botones_de_barra_de_tarea_omiten_cambios_antes_que_terminar() {
        assert_eq!(
            fit_task_bar_buttons(Some(70.0), Some(80.0), 6.0, 200.0),
            (true, true)
        );
        assert_eq!(
            fit_task_bar_buttons(Some(70.0), Some(80.0), 6.0, 156.0),
            (true, true)
        );
        assert_eq!(
            fit_task_bar_buttons(Some(70.0), Some(80.0), 6.0, 120.0),
            (false, true)
        );
        assert_eq!(
            fit_task_bar_buttons(Some(70.0), Some(80.0), 6.0, 79.0),
            (false, false)
        );
        assert_eq!(
            fit_task_bar_buttons(Some(70.0), None, 6.0, 70.0),
            (true, false)
        );
        assert_eq!(
            fit_task_bar_buttons(Some(70.0), None, 6.0, 69.0),
            (false, false)
        );
        assert_eq!(
            fit_task_bar_buttons(None, Some(80.0), 6.0, 80.0),
            (false, true)
        );
    }

    #[test]
    fn ruta_de_la_barra_es_el_worktree_de_la_tarea_abierta() {
        let mut session = Session::new();
        session.add_workspace(PathBuf::from("/tmp/repo"));
        let tid = session.add_task("t".into(), String::new(), 1).unwrap();
        let root = std::path::Path::new("/tmp/repo");
        let wt = std::path::Path::new("/tmp/wt");

        session.set_view(WorkspaceView::List);
        assert_eq!(bar_path(&session.workspaces[0]), root);

        session.set_view(WorkspaceView::Principal);
        assert_eq!(bar_path(&session.workspaces[0]), root);

        session.set_view(WorkspaceView::Task(tid));
        assert_eq!(bar_path(&session.workspaces[0]), root);

        session.task_mut(tid).unwrap().worktree = Some(wt.to_path_buf());
        assert_eq!(bar_path(&session.workspaces[0]), wt);

        session.workspaces[0].view = WorkspaceView::Task(TaskId(999));
        assert_eq!(bar_path(&session.workspaces[0]), root);
    }

    #[test]
    fn ruta_larga_se_recorta_por_el_inicio() {
        let m = |t: &str| t.chars().count() as f32;
        assert_eq!(
            fit_path_tail("~/proj", 20.0, m),
            ("~/proj".to_string(), false)
        );
        assert_eq!(
            fit_path_tail(
                "~/heavyweight-worktrees/heavyweight/hw-cerrar-pendientes",
                25.0,
                m,
            ),
            ("…/hw-cerrar-pendientes".to_string(), true)
        );
        assert_eq!(
            fit_path_tail("~/a/abcdefghijklmnopqrstuvwxyz", 10.0, m),
            ("…rstuvwxyz".to_string(), true)
        );
        assert_eq!(
            fit_path_tail("~/ñandú/árbol-ñ", 6.0, m),
            ("…bol-ñ".to_string(), true)
        );
        assert_eq!(fit_path_tail("~/abc", 0.5, m), ("…".to_string(), true));
    }
}
