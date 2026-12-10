//! Barra de título: tabs del proyecto activo y sus nombres.

use hw_core::agent::display_name;
use hw_core::{AgentStatus, Rect};
use hw_render::{FontStyle, Layer};

use super::overlays::slice_around_cursor;
use super::titles::{agent_chat_title, clean_title};
use super::{GAP, Hit, HitBox, TITLE_H, c, ca, status_color};
use crate::App;
use crate::update::update_indicator;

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
                if bx > pr.right() + 12.0 * s {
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
            } else {
                let path = hw_core::paths::tildify(&ws.root);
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
