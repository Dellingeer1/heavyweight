use std::ops::Range;
use std::time::{SystemTime, UNIX_EPOCH};

use hw_core::theme::{Color, Theme};
use hw_core::{AgentStatus, Rect, Task, TaskId, TaskStatus};
use hw_render::{FontStyle, Layer};

use super::{Hit, HitBox, RADIUS, c, ca};
use crate::App;
use crate::keys::{Action, Keymap};
use crate::task_list::can_relaunch;

const HEADER_TITLE: &str = "Tareas";
const NEW_TASK_LABEL: &str = "+ Nueva tarea";
const NEW_TASK_TIP: &str = "Nueva tarea (n)";
const PRINCIPAL_LABEL: &str = "Terminales";
const PRINCIPAL_TIP: &str = "Terminales del proyecto (p)";
const EMPTY_LIST_TEXT: &str = "Sin tareas. Pulsa n para crear una.";
const PENDING_DELETE_LABEL: &str = "⌫ otra vez para borrar";
const LAUNCHING_LABEL: &str = "preparando…";
const CREATING_PR_LABEL: &str = "creando PR…";
const CLOSING_LABEL: &str = "cerrando…";
const MISSING_WORKTREE_LABEL: &str = "falta el worktree";
const UNLAUNCHED_BRANCH: &str = "sin lanzar";
const IN_PROJECT_LABEL: &str = "en el proyecto";
const LAUNCH_LABEL: &str = "Lanzar";
const LAUNCH_TIP: &str = "Lanzar con la descripción como prompt (l)";
const RELAUNCH_LABEL: &str = "Relanzar";
const RELAUNCH_TIP: &str = "Recrear el worktree de la tarea (l)";
const LAUNCH_NO_PROMPT_LABEL: &str = "Lanzar sin prompt";
const LAUNCH_NO_PROMPT_TIP: &str = "Lanzar y abrir el agente sin prompt (a)";
const OPEN_AGENT_LABEL: &str = "Iniciar agente";
const OPEN_AGENT_TIP: &str = "Iniciar el agente sin prompt (a)";
const NEW_TERMINAL_LABEL: &str = "Nueva terminal";
const LAUNCHING_DETAIL_TEXT: &str = "Preparando el worktree…";

pub(crate) fn task_new_tab_tooltip(keymap: &Keymap) -> String {
    match keymap.chord_for(Action::NewTab) {
        Some(chord) => format!("{NEW_TERMINAL_LABEL} ({})", chord.to_symbols()),
        None => NEW_TERMINAL_LABEL.to_string(),
    }
}

pub(crate) fn format_age(created: u64, now: u64) -> String {
    let Some(secs) = now.checked_sub(created) else {
        return "ahora".into();
    };
    if secs < 60 {
        "ahora".into()
    } else if secs < 3600 {
        format!("hace {} min", secs / 60)
    } else if secs < 86_400 {
        format!("hace {} h", secs / 3600)
    } else {
        format!("hace {} d", secs / 86_400)
    }
}

pub(crate) fn task_status_badge(
    status: TaskStatus,
    live: Option<AgentStatus>,
    theme: &Theme,
) -> (&'static str, Color) {
    match live {
        Some(AgentStatus::Blocked) => ("necesita input", theme.blocked),
        Some(AgentStatus::DoneUnseen) => ("listo", theme.done),
        Some(AgentStatus::Working) => ("trabajando", theme.working),
        Some(AgentStatus::Idle) | None => match status {
            TaskStatus::Active => ("en reposo", theme.idle),
            TaskStatus::WithPr => ("con PR", theme.accent),
            TaskStatus::Pending => ("pendiente", theme.text_dim),
            TaskStatus::Closed => ("cerrada", theme.text_dim),
        },
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct RowStatusFlags {
    pub launching: bool,
    pub creating_pr: bool,
    pub closing: bool,
    pub missing_worktree: bool,
    pub pending_delete: bool,
}

pub(crate) fn task_row_status(
    status: TaskStatus,
    live: Option<AgentStatus>,
    flags: RowStatusFlags,
    theme: &Theme,
) -> (Color, &'static str, Color) {
    if flags.launching {
        return (theme.working, LAUNCHING_LABEL, theme.working);
    }
    if flags.creating_pr {
        return (theme.working, CREATING_PR_LABEL, theme.working);
    }
    if flags.closing {
        return (theme.working, CLOSING_LABEL, theme.working);
    }
    if flags.missing_worktree {
        return (theme.blocked, MISSING_WORKTREE_LABEL, theme.blocked);
    }
    let (base_label, dot_color) = task_status_badge(status, live, theme);
    if flags.pending_delete {
        (dot_color, PENDING_DELETE_LABEL, theme.blocked)
    } else {
        (dot_color, base_label, dot_color)
    }
}

fn task_place(task: &Task) -> Option<&str> {
    let branch = task.branch.as_deref().map(str::trim);
    branch
        .filter(|b| !b.is_empty())
        .or((!task.use_worktree).then_some(IN_PROJECT_LABEL))
}

pub(crate) fn row_place(task: &Task) -> &str {
    if task.status == TaskStatus::Pending && task.branch.is_none() {
        return UNLAUNCHED_BRANCH;
    }
    task_place(task).unwrap_or(UNLAUNCHED_BRANCH)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DetailButton {
    pub label: &'static str,
    pub tooltip: String,
    pub hit: Hit,
}

impl DetailButton {
    fn new(label: &'static str, tooltip: impl Into<String>, hit: Hit) -> Self {
        Self {
            label,
            tooltip: tooltip.into(),
            hit,
        }
    }
}

pub(crate) fn task_detail_buttons(
    task: &Task,
    missing_worktree: bool,
    busy: bool,
    keymap: &Keymap,
) -> Vec<DetailButton> {
    if busy || task.status == TaskStatus::Closed {
        return Vec::new();
    }
    let id = task.id;
    if can_relaunch(task, missing_worktree) {
        return vec![DetailButton::new(
            RELAUNCH_LABEL,
            RELAUNCH_TIP,
            Hit::TaskRelaunch(id),
        )];
    }
    if !missing_worktree && task.has_workdir() {
        return vec![
            DetailButton::new(OPEN_AGENT_LABEL, OPEN_AGENT_TIP, Hit::TaskOpenAgent(id)),
            DetailButton::new(
                NEW_TERMINAL_LABEL,
                task_new_tab_tooltip(keymap),
                Hit::NewTab,
            ),
        ];
    }
    if task.worktree.is_none() && task.status == TaskStatus::Pending {
        return vec![
            DetailButton::new(
                LAUNCH_LABEL,
                LAUNCH_TIP,
                Hit::TaskLaunch { id, prompt: true },
            ),
            DetailButton::new(
                LAUNCH_NO_PROMPT_LABEL,
                LAUNCH_NO_PROMPT_TIP,
                Hit::TaskLaunch { id, prompt: false },
            ),
        ];
    }
    Vec::new()
}

pub(crate) fn flow_buttons(widths: &[f32], gap: f32, max_w: f32) -> Vec<(usize, f32)> {
    let mut row = 0;
    let mut x = 0.0;
    widths
        .iter()
        .map(|&w| {
            if x > 0.0 && x + w > max_w {
                row += 1;
                x = 0.0;
            }
            let at = (row, x);
            x += w + gap;
            at
        })
        .collect()
}

pub(crate) fn visible_range(
    total: usize,
    selected: Option<usize>,
    capacity: usize,
) -> Range<usize> {
    if total == 0 || capacity == 0 {
        return 0..0;
    }
    if total <= capacity {
        return 0..total;
    }
    let start = match selected {
        Some(idx) => {
            let idx = idx.min(total - 1);
            if idx >= capacity {
                (idx + 1 - capacity).min(total - capacity)
            } else {
                0
            }
        }
        None => 0,
    };
    start..start + capacity
}

pub(crate) fn wrap_words(
    text: &str,
    max_w: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for para in text.lines() {
        let mut words = para.split_whitespace();
        let Some(first) = words.next() else {
            out.push(String::new());
            continue;
        };
        let mut current = String::new();
        for word in std::iter::once(first).chain(words) {
            if current.is_empty() {
                push_word(&mut out, &mut current, word, max_w, &mut measure);
            } else {
                let candidate = format!("{current} {word}");
                if measure(&candidate) <= max_w {
                    current = candidate;
                } else {
                    out.push(std::mem::take(&mut current));
                    push_word(&mut out, &mut current, word, max_w, &mut measure);
                }
            }
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    out
}

fn push_word(
    out: &mut Vec<String>,
    current: &mut String,
    word: &str,
    max_w: f32,
    measure: &mut impl FnMut(&str) -> f32,
) {
    if max_w <= 0.0 || measure(word) <= max_w {
        current.push_str(word);
        return;
    }
    let mut rest = word;
    while !rest.is_empty() {
        if measure(rest) <= max_w {
            current.push_str(rest);
            return;
        }
        let mut cut = 0;
        for (idx, ch) in rest.char_indices() {
            let next = idx + ch.len_utf8();
            if measure(&rest[..next]) <= max_w {
                cut = next;
            } else {
                break;
            }
        }
        if cut == 0 {
            cut = rest.chars().next().map_or(rest.len(), char::len_utf8);
        }
        let (head, tail) = rest.split_at(cut);
        if tail.is_empty() {
            current.push_str(head);
            return;
        }
        out.push(head.to_string());
        rest = tail;
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

struct TaskRowView {
    id: TaskId,
    title: String,
    status: TaskStatus,
    live: Option<AgentStatus>,
    flags: RowStatusFlags,
    branch: String,
    pr: Option<String>,
    age: String,
    selected: bool,
}

impl App {
    pub(super) fn draw_task_list(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, main: Rect) {
        let s = self.scale;
        let t = self.theme.clone();
        l.rounded(main.x, main.y, main.w, main.h, RADIUS * s, c(t.term_bg));

        let Some(ws_name) = self.session.active_workspace().map(|w| w.name.clone()) else {
            return;
        };

        let selected_id = self.task_list.selected;
        let pending_delete = self.task_list.pending_delete;
        let allow_hover =
            self.settings.is_none() && self.task_modal.is_none() && self.shortcuts.is_none();
        let now = unix_now();

        let rows: Vec<TaskRowView> = self
            .visible_tasks()
            .into_iter()
            .map(|(task, live)| {
                let selected = selected_id == Some(task.id);
                let branch = row_place(task).to_string();
                let pr = task.pr.as_ref().map(|p| format!("#{}", p.number));
                TaskRowView {
                    id: task.id,
                    title: task.title.clone(),
                    status: task.status,
                    live,
                    flags: RowStatusFlags {
                        launching: self.is_launching(task.id),
                        creating_pr: self.is_creating_pr(task.id),
                        closing: self.is_closing(task.id),
                        missing_worktree: self.task_list.is_missing(task.id),
                        pending_delete: selected && pending_delete == Some(task.id),
                    },
                    branch,
                    pr,
                    age: format_age(task.created, now),
                    selected,
                }
            })
            .collect();

        let pad_x = (24.0 * s).min((main.w * 0.1).max(8.0 * s));
        let pad_top = 20.0 * s;
        let pad_bottom = 16.0 * s;
        let x0 = (main.x + pad_x).round();
        let x1 = (main.right() - pad_x).round();
        let content_w = (x1 - x0).max(1.0);

        let (
            bold_a,
            bold_lh,
            ui_a,
            ui_lh,
            small_a,
            small_lh,
            hdr_title_w,
            new_btn_tw,
            principal_btn_tw,
        ) = {
            let ts = self.ts();
            let (ba, blh) = ts.ui_line(FontStyle::UiBold);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let htw = ts.measure(HEADER_TITLE, FontStyle::UiBold);
            let ntw = ts.measure(NEW_TASK_LABEL, FontStyle::UiSmall);
            let ptw = ts.measure(PRINCIPAL_LABEL, FontStyle::UiSmall);
            (ba, blh, ua, ulh, sa, slh, htw, ntw, ptw)
        };

        let btn_h = (small_lh + 10.0 * s).max(26.0 * s).round();
        let btn_pad_x = 10.0 * s;
        let btn_gap = 8.0 * s;
        let principal_w = (principal_btn_tw + 2.0 * btn_pad_x).round();
        let new_w = (new_btn_tw + 2.0 * btn_pad_x).round();
        let hdr_h = btn_h.max(bold_lh);
        let hdr_y = (main.y + pad_top).round();
        let btn_y = (hdr_y + (hdr_h - btn_h) / 2.0).round();

        let principal_rect = Rect::new((x1 - principal_w).round(), btn_y, principal_w, btn_h);
        let new_rect = Rect::new(
            (principal_rect.x - btn_gap - new_w).round(),
            btn_y,
            new_w,
            btn_h,
        );

        let new_hover = allow_hover && self.hovered(new_rect);
        l.bordered(
            new_rect.x,
            new_rect.y,
            new_rect.w,
            new_rect.h,
            6.0 * s,
            ca(t.accent, if new_hover { 0.24 } else { 0.14 }),
            1.0 * s,
            ca(t.accent, if new_hover { 0.85 } else { 0.55 }),
        );
        hits.push(HitBox {
            rect: new_rect,
            hit: Hit::TaskNew,
            tooltip: Some(NEW_TASK_TIP.into()),
        });

        let principal_hover = allow_hover && self.hovered(principal_rect);
        l.bordered(
            principal_rect.x,
            principal_rect.y,
            principal_rect.w,
            principal_rect.h,
            6.0 * s,
            if principal_hover {
                c(t.hover_bg)
            } else {
                c(t.active_bg)
            },
            1.0 * s,
            ca(t.text_dim, if principal_hover { 0.45 } else { 0.25 }),
        );
        hits.push(HitBox {
            rect: principal_rect,
            hit: Hit::TaskPrincipal,
            tooltip: Some(PRINCIPAL_TIP.into()),
        });

        let btn_baseline = (btn_y + (btn_h - small_lh) / 2.0 + small_a).round();
        let left_limit = (new_rect.x - 12.0 * s).max(x0);
        {
            let ts = self.ts();
            l.text(
                ts,
                NEW_TASK_LABEL,
                new_rect.x + btn_pad_x,
                btn_baseline,
                FontStyle::UiSmall,
                if new_hover {
                    c(t.text_bright)
                } else {
                    c(t.accent)
                },
                new_btn_tw + 2.0,
            );
            l.text(
                ts,
                PRINCIPAL_LABEL,
                principal_rect.x + btn_pad_x,
                btn_baseline,
                FontStyle::UiSmall,
                if principal_hover {
                    c(t.text_bright)
                } else {
                    c(t.text)
                },
                principal_btn_tw + 2.0,
            );
            let title_avail = (left_limit - x0).max(0.0);
            if title_avail > 0.0 {
                l.text(
                    ts,
                    HEADER_TITLE,
                    x0,
                    (hdr_y + (hdr_h - bold_lh) / 2.0 + bold_a).round(),
                    FontStyle::UiBold,
                    c(t.text_bright),
                    title_avail,
                );
            }
            let proj_x = x0 + hdr_title_w + 10.0 * s;
            let proj_avail = (left_limit - proj_x).max(0.0);
            if proj_avail > 8.0 * s {
                l.text(
                    ts,
                    &ws_name,
                    proj_x,
                    (hdr_y + (hdr_h - ui_lh) / 2.0 + ui_a).round(),
                    FontStyle::Ui,
                    c(t.text_dim),
                    proj_avail,
                );
            }
        }

        let sep_y = (hdr_y + hdr_h + 12.0 * s).round();
        l.rect(x0, sep_y, content_w, (1.0 * s).max(1.0), c(t.border));
        let list_y = sep_y + 12.0 * s;

        let avail_h = (main.bottom() - pad_bottom - list_y).max(0.0);
        if rows.is_empty() {
            let ts = self.ts();
            let ew = ts.measure(EMPTY_LIST_TEXT, FontStyle::Ui).min(content_w);
            let ex = main.x + (main.w - ew) / 2.0;
            let ey = (list_y + (avail_h - ui_lh).max(0.0) / 2.0 + ui_a).round();
            l.text(
                ts,
                EMPTY_LIST_TEXT,
                ex,
                ey,
                FontStyle::Ui,
                c(t.text_dim),
                content_w,
            );
            return;
        }

        let row_h = (ui_lh + 18.0 * s).max(38.0 * s).round();
        let row_gap = 4.0 * s;
        let pitch = row_h + row_gap;
        let capacity = if avail_h >= row_h {
            ((avail_h + row_gap) / pitch).floor() as usize
        } else {
            0
        };
        let selected_idx = selected_id.and_then(|sel| rows.iter().position(|r| r.id == sel));
        let range = visible_range(rows.len(), selected_idx, capacity);

        let meta_gap = 12.0 * s;
        let right_pad = 12.0 * s;
        let dot_d = 7.0 * s;
        let label_gap = 10.0 * s;

        for (vis_i, row) in rows[range].iter().enumerate() {
            let ry = (list_y + vis_i as f32 * pitch).round();
            let rect = Rect::new(x0, ry, content_w, row_h);
            let hover = allow_hover && self.hovered(rect);
            if row.selected {
                l.rounded(rect.x, rect.y, rect.w, rect.h, 7.0 * s, c(t.active_bg));
            } else if hover {
                l.rounded(rect.x, rect.y, rect.w, rect.h, 7.0 * s, c(t.hover_bg));
            }
            hits.push(HitBox {
                rect,
                hit: Hit::TaskRow(row.id),
                tooltip: None,
            });

            let (dot_color, status_label, status_color) =
                task_row_status(row.status, row.live, row.flags, &t);

            self.dot(
                l,
                rect.x + 14.0 * s,
                rect.y + rect.h / 2.0,
                dot_d,
                dot_color,
                None,
            );

            let left_start = rect.x + 28.0 * s;
            let title_baseline = (rect.y + (rect.h - ui_lh) / 2.0 + ui_a).round();
            let meta_baseline = (rect.y + (rect.h - small_lh) / 2.0 + small_a).round();
            let title_color = if row.selected || hover {
                c(t.text_bright)
            } else {
                c(t.text)
            };

            let ts = self.ts();
            let age_w = ts.measure(&row.age, FontStyle::UiSmall);
            let pr_w = row
                .pr
                .as_deref()
                .map_or(0.0, |p| ts.measure(p, FontStyle::UiSmall));
            let branch_max_w = (rect.w * 0.24).clamp(64.0 * s, 200.0 * s);
            let branch_w = ts
                .measure(&row.branch, FontStyle::UiSmall)
                .min(branch_max_w);
            let label_w = ts.measure(status_label, FontStyle::UiSmall);

            let mut rx = rect.right() - right_pad;
            let min_left_end = left_start + 120.0 * s;

            if rx - age_w > min_left_end {
                let ax = rx - age_w;
                l.text(
                    ts,
                    &row.age,
                    ax,
                    meta_baseline,
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    age_w + 1.0,
                );
                rx = ax - meta_gap;
            }
            if let Some(pr) = &row.pr
                && rx - pr_w > min_left_end
            {
                let px = rx - pr_w;
                l.text(
                    ts,
                    pr,
                    px,
                    meta_baseline,
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    pr_w + 1.0,
                );
                rx = px - meta_gap;
            }
            if rx - branch_w > min_left_end {
                let bx = rx - branch_w;
                l.text(
                    ts,
                    &row.branch,
                    bx,
                    meta_baseline,
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    branch_max_w,
                );
                rx = bx - meta_gap;
            }

            let left_end = rx.max(left_start);
            let left_avail = (left_end - left_start).max(0.0);
            let label_reserve = label_w.min((left_avail - 60.0 * s).max(0.0));
            let title_max_w = (left_avail - label_reserve - label_gap).max(0.0);
            let drawn_title_w = if title_max_w > 0.0 {
                l.text(
                    ts,
                    &row.title,
                    left_start,
                    title_baseline,
                    FontStyle::Ui,
                    title_color,
                    title_max_w,
                )
            } else {
                0.0
            };
            let label_x = left_start + drawn_title_w + label_gap;
            let label_avail = (left_end - label_x).max(0.0);
            if label_avail > 8.0 * s {
                l.text(
                    ts,
                    status_label,
                    label_x,
                    meta_baseline,
                    FontStyle::UiSmall,
                    c(status_color),
                    label_avail,
                );
            }
        }
    }

    pub(super) fn draw_task_detail(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        main: Rect,
        id: TaskId,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        l.rounded(main.x, main.y, main.w, main.h, RADIUS * s, c(t.term_bg));

        let launching = self.is_launching(id);
        let creating_pr = self.is_creating_pr(id);
        let closing = self.is_closing(id);
        let busy = launching || creating_pr || closing;
        let missing_worktree = self.task_list.is_missing(id);
        let Some((title, description, status, live, branch, buttons)) = self
            .session
            .active_workspace()
            .and_then(|ws| ws.tasks.iter().find(|task| task.id == id))
            .map(|task| {
                (
                    task.title.clone(),
                    task.description.clone(),
                    task.status,
                    self.task_live_status(task),
                    task_place(task).map(str::to_string),
                    task_detail_buttons(task, missing_worktree, busy, &self.keymap),
                )
            })
        else {
            return;
        };

        let (_, status_label, status_color) = task_row_status(
            status,
            live,
            RowStatusFlags {
                launching,
                creating_pr,
                closing,
                missing_worktree,
                pending_delete: false,
            },
            &t,
        );
        let pad_x = (24.0 * s).min((main.w * 0.1).max(8.0 * s));
        let pad_y = 24.0 * s;
        let col_w = (main.w - 2.0 * pad_x).min(560.0 * s).max(1.0);
        let col_x = (main.x + (main.w - col_w) / 2.0).round();

        let (bold_a, bold_lh, ui_a, ui_lh, small_a, small_lh, desc_lines, label_ws) = {
            let ts = self.ts();
            let (ba, blh) = ts.ui_line(FontStyle::UiBold);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let wrapped = wrap_words(&description, col_w, |line| ts.measure(line, FontStyle::Ui));
            let label_ws: Vec<f32> = buttons
                .iter()
                .map(|b| ts.measure(b.label, FontStyle::Ui))
                .collect();
            (ba, blh, ua, ulh, sa, slh, wrapped, label_ws)
        };

        let meta_gap = 8.0 * s;
        let meta_h = small_lh.max(14.0 * s);
        let desc_top_gap = 16.0 * s;
        let desc_step = ui_lh + 4.0 * s;
        let btn_h = (ui_lh + 10.0 * s).round();
        let btn_pad_x = 12.0 * s;
        let btn_gap = 10.0 * s;
        let btn_ws: Vec<f32> = label_ws
            .iter()
            .map(|w| (w + 2.0 * btn_pad_x).min(col_w).round())
            .collect();
        let btn_slots = flow_buttons(&btn_ws, btn_gap, col_w);
        let footer_h = if let Some(&(last_row, _)) = btn_slots.last() {
            btn_h + last_row as f32 * (btn_h + btn_gap)
        } else if launching {
            ui_lh
        } else {
            0.0
        };
        let footer_gap = if footer_h > 0.0 { 20.0 * s } else { 0.0 };

        let fixed_h = bold_lh + meta_gap + meta_h + footer_gap + footer_h;
        let avail_desc_h = (main.h - 2.0 * pad_y - fixed_h - desc_top_gap).max(0.0);
        let max_desc_lines = if desc_lines.is_empty() {
            0
        } else {
            (avail_desc_h / desc_step).floor() as usize
        };
        let shown_desc = &desc_lines[..desc_lines.len().min(max_desc_lines)];
        let desc_block_h = if shown_desc.is_empty() {
            0.0
        } else {
            desc_top_gap + shown_desc.len() as f32 * desc_step - 4.0 * s
        };
        let total_h = fixed_h + desc_block_h;
        let mut y = (main.y + (main.h - total_h) / 2.0)
            .max(main.y + pad_y)
            .round();

        {
            let ts = self.ts();
            l.text(
                ts,
                &title,
                col_x,
                (y + bold_a).round(),
                FontStyle::UiBold,
                c(t.text_bright),
                col_w,
            );
        }
        y += bold_lh + meta_gap;

        self.dot(
            l,
            col_x + 4.0 * s,
            y + meta_h / 2.0,
            7.0 * s,
            status_color,
            None,
        );
        let status_x = col_x + 14.0 * s;
        let meta_baseline = (y + (meta_h - small_lh) / 2.0 + small_a).round();
        {
            let ts = self.ts();
            let drawn_status = l.text(
                ts,
                status_label,
                status_x,
                meta_baseline,
                FontStyle::UiSmall,
                c(status_color),
                (col_x + col_w - status_x).max(0.0),
            );
            if let Some(branch) = &branch {
                let sep_x = status_x + drawn_status;
                let branch_avail = (col_x + col_w - sep_x).max(0.0);
                if branch_avail > 12.0 * s {
                    let branch_text = format!("  ·  {branch}");
                    l.text(
                        ts,
                        &branch_text,
                        sep_x,
                        meta_baseline,
                        FontStyle::UiSmall,
                        c(t.text_dim),
                        branch_avail,
                    );
                }
            }
        }
        y += meta_h;

        if !shown_desc.is_empty() {
            y += desc_top_gap;
            let ts = self.ts();
            for line in shown_desc {
                if !line.is_empty() {
                    l.text(
                        ts,
                        line,
                        col_x,
                        (y + ui_a).round(),
                        FontStyle::Ui,
                        c(t.text_dim),
                        col_w,
                    );
                }
                y += desc_step;
            }
            y -= 4.0 * s;
        }

        y += footer_gap;
        if !buttons.is_empty() {
            let allow_hover = self.settings.is_none() && self.shortcuts.is_none();
            for (i, button) in buttons.into_iter().enumerate() {
                let (row, dx) = btn_slots[i];
                let rect = Rect::new(
                    (col_x + dx).round(),
                    (y + row as f32 * (btn_h + btn_gap)).round(),
                    btn_ws[i],
                    btn_h,
                );
                let hover = allow_hover && self.hovered(rect);
                let (bg, border, fg) = if i == 0 {
                    (
                        ca(t.accent, if hover { 0.24 } else { 0.14 }),
                        ca(t.accent, if hover { 0.85 } else { 0.55 }),
                        c(if hover { t.text_bright } else { t.accent }),
                    )
                } else {
                    (
                        c(if hover { t.hover_bg } else { t.active_bg }),
                        ca(t.text_dim, if hover { 0.45 } else { 0.25 }),
                        c(if hover { t.text_bright } else { t.text }),
                    )
                };
                l.bordered(rect.x, rect.y, rect.w, rect.h, 7.0 * s, bg, 1.0 * s, border);
                let label_max = (rect.w - 16.0 * s).max(1.0);
                let label_x = rect.x + (rect.w - label_ws[i].min(label_max)) / 2.0;
                let ts = self.ts();
                l.text(
                    ts,
                    button.label,
                    label_x,
                    (rect.y + (rect.h - ui_lh) / 2.0 + ui_a).round(),
                    FontStyle::Ui,
                    fg,
                    label_max,
                );
                hits.push(HitBox {
                    rect,
                    hit: button.hit,
                    tooltip: Some(button.tooltip),
                });
            }
        } else if launching {
            let ts = self.ts();
            l.text(
                ts,
                LAUNCHING_DETAIL_TEXT,
                col_x,
                (y + ui_a).round(),
                FontStyle::Ui,
                c(t.text_dim),
                col_w,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use hw_core::theme::Theme;
    use hw_core::{AgentStatus, Task, TaskId, TaskStatus};

    use super::{
        CLOSING_LABEL, CREATING_PR_LABEL, DetailButton, Hit, LAUNCHING_LABEL,
        MISSING_WORKTREE_LABEL, NEW_TASK_LABEL, NEW_TASK_TIP, PENDING_DELETE_LABEL,
        PRINCIPAL_LABEL, PRINCIPAL_TIP, RowStatusFlags, flow_buttons, format_age, row_place,
        task_detail_buttons, task_new_tab_tooltip, task_place, task_row_status, task_status_badge,
        visible_range, wrap_words,
    };
    use crate::keys::Keymap;

    #[test]
    fn antiguedad_cubre_todos_los_cortes_y_futuro() {
        let base = 10_000;
        assert_eq!(format_age(base, base), "ahora");
        assert_eq!(format_age(base, base + 59), "ahora");
        assert_eq!(format_age(base, base + 60), "hace 1 min");
        assert_eq!(format_age(base, base + 59 * 60), "hace 59 min");
        assert_eq!(format_age(base, base + 59 * 60 + 59), "hace 59 min");
        assert_eq!(format_age(base, base + 3600), "hace 1 h");
        assert_eq!(format_age(base, base + 23 * 3600), "hace 23 h");
        assert_eq!(format_age(base, base + 86_399), "hace 23 h");
        assert_eq!(format_age(base, base + 86_400), "hace 1 d");
        assert_eq!(format_age(base, base + 3 * 86_400), "hace 3 d");
        assert_eq!(format_age(base + 120, base), "ahora");
    }

    #[test]
    fn etiqueta_y_color_segun_estado_vivo_y_de_tarea() {
        let theme = Theme::one_dark();

        assert_eq!(
            task_status_badge(TaskStatus::Pending, Some(AgentStatus::Blocked), &theme),
            ("necesita input", theme.blocked)
        );
        assert_eq!(
            task_status_badge(TaskStatus::WithPr, Some(AgentStatus::DoneUnseen), &theme),
            ("listo", theme.done)
        );
        assert_eq!(
            task_status_badge(TaskStatus::Active, Some(AgentStatus::Working), &theme),
            ("trabajando", theme.working)
        );
        assert_eq!(
            task_status_badge(TaskStatus::Active, Some(AgentStatus::Idle), &theme),
            ("en reposo", theme.idle)
        );
        assert_eq!(
            task_status_badge(TaskStatus::Active, None, &theme),
            ("en reposo", theme.idle)
        );
        assert_eq!(
            task_status_badge(TaskStatus::WithPr, Some(AgentStatus::Idle), &theme),
            ("con PR", theme.accent)
        );
        assert_eq!(
            task_status_badge(TaskStatus::WithPr, None, &theme),
            ("con PR", theme.accent)
        );
        assert_eq!(
            task_status_badge(TaskStatus::Pending, Some(AgentStatus::Idle), &theme),
            ("pendiente", theme.text_dim)
        );
        assert_eq!(
            task_status_badge(TaskStatus::Pending, None, &theme),
            ("pendiente", theme.text_dim)
        );

        assert_eq!(
            task_row_status(
                TaskStatus::Pending,
                None,
                RowStatusFlags {
                    pending_delete: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.text_dim, PENDING_DELETE_LABEL, theme.blocked)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Pending,
                None,
                RowStatusFlags {
                    launching: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, LAUNCHING_LABEL, theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Pending,
                None,
                RowStatusFlags {
                    launching: true,
                    pending_delete: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, LAUNCHING_LABEL, theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Idle),
                RowStatusFlags {
                    creating_pr: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, CREATING_PR_LABEL, theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::WithPr,
                Some(AgentStatus::Blocked),
                RowStatusFlags {
                    closing: true,
                    pending_delete: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, CLOSING_LABEL, theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                None,
                RowStatusFlags {
                    creating_pr: true,
                    closing: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, CREATING_PR_LABEL, theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                RowStatusFlags {
                    missing_worktree: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.blocked, MISSING_WORKTREE_LABEL, theme.blocked)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                RowStatusFlags {
                    launching: true,
                    missing_worktree: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, LAUNCHING_LABEL, theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::WithPr,
                None,
                RowStatusFlags {
                    closing: true,
                    missing_worktree: true,
                    ..Default::default()
                },
                &theme
            ),
            (theme.working, CLOSING_LABEL, theme.working)
        );
        assert_eq!(
            task_row_status(
                TaskStatus::Active,
                Some(AgentStatus::Working),
                RowStatusFlags::default(),
                &theme
            ),
            (theme.working, "trabajando", theme.working)
        );
    }

    fn labels_and_hits(buttons: Vec<DetailButton>) -> Vec<(&'static str, Hit)> {
        buttons.into_iter().map(|b| (b.label, b.hit)).collect()
    }

    fn launched_task(id: u64, status: TaskStatus) -> Task {
        let mut task = Task::new(TaskId(id), "Activa".into(), String::new(), 20);
        task.status = status;
        task.worktree = Some(PathBuf::from("/tmp/wt/activa"));
        task.branch = Some("hw/activa".into());
        task
    }

    #[test]
    fn botones_de_detalle_para_pendiente_lanzada_y_sin_worktree() {
        let km = Keymap::new(&BTreeMap::new());
        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        assert_eq!(
            labels_and_hits(task_detail_buttons(&pending, false, false, &km)),
            vec![
                (
                    "Lanzar",
                    Hit::TaskLaunch {
                        id: TaskId(1),
                        prompt: true,
                    }
                ),
                (
                    "Lanzar sin prompt",
                    Hit::TaskLaunch {
                        id: TaskId(1),
                        prompt: false,
                    }
                ),
            ]
        );
        assert!(task_detail_buttons(&pending, false, true, &km).is_empty());

        let active = launched_task(2, TaskStatus::Active);
        assert_eq!(
            labels_and_hits(task_detail_buttons(&active, false, false, &km)),
            vec![
                ("Iniciar agente", Hit::TaskOpenAgent(TaskId(2))),
                ("Nueva terminal", Hit::NewTab),
            ]
        );
        assert!(task_detail_buttons(&active, true, true, &km).is_empty());

        for status in [TaskStatus::Active, TaskStatus::WithPr] {
            assert_eq!(
                labels_and_hits(task_detail_buttons(
                    &launched_task(2, status),
                    true,
                    false,
                    &km
                )),
                vec![("Relanzar", Hit::TaskRelaunch(TaskId(2)))]
            );
        }
        let closed = launched_task(2, TaskStatus::Closed);
        assert!(task_detail_buttons(&closed, true, false, &km).is_empty());
    }

    #[test]
    fn tarea_sin_worktree_ofrece_agente_y_terminal_en_el_proyecto() {
        let km = Keymap::new(&BTreeMap::new());
        let mut task = Task::new(TaskId(3), "En el proyecto".into(), String::new(), 10);
        task.use_worktree = false;
        assert_eq!(row_place(&task), "sin lanzar");
        assert_eq!(task_place(&task), Some("en el proyecto"));
        assert_eq!(
            task_detail_buttons(&task, false, false, &km)[0].label,
            "Lanzar"
        );

        task.status = TaskStatus::Active;
        assert_eq!(row_place(&task), "en el proyecto");
        assert_eq!(
            labels_and_hits(task_detail_buttons(&task, false, false, &km)),
            vec![
                ("Iniciar agente", Hit::TaskOpenAgent(TaskId(3))),
                ("Nueva terminal", Hit::NewTab),
            ]
        );
        assert_eq!(
            row_place(&launched_task(2, TaskStatus::Active)),
            "hw/activa"
        );
        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        assert_eq!(task_place(&pending), None);
    }

    #[test]
    fn los_botones_muestran_su_tecla_solo_en_el_tooltip() {
        let km = Keymap::new(&BTreeMap::new());
        let pending = Task::new(TaskId(1), "Pendiente".into(), String::new(), 10);
        let active = launched_task(2, TaskStatus::Active);
        let mut texts: Vec<(&str, String)> = vec![
            (NEW_TASK_LABEL, NEW_TASK_TIP.into()),
            (PRINCIPAL_LABEL, PRINCIPAL_TIP.into()),
        ];
        for buttons in [
            task_detail_buttons(&pending, false, false, &km),
            task_detail_buttons(&active, false, false, &km),
            task_detail_buttons(&active, true, false, &km),
        ] {
            texts.extend(buttons.into_iter().map(|b| (b.label, b.tooltip)));
        }
        for (label, tooltip) in texts {
            assert!(!label.contains("  "), "{label}");
            assert!(
                tooltip.ends_with(')') && tooltip.contains(" ("),
                "{label}: {tooltip}"
            );
        }
    }

    #[test]
    fn los_botones_pasan_a_otra_fila_si_no_caben() {
        assert!(flow_buttons(&[], 10.0, 100.0).is_empty());
        assert_eq!(
            flow_buttons(&[40.0, 50.0], 10.0, 100.0),
            vec![(0, 0.0), (0, 50.0)]
        );
        assert_eq!(
            flow_buttons(&[40.0, 51.0, 30.0], 10.0, 100.0),
            vec![(0, 0.0), (1, 0.0), (1, 61.0)]
        );
        assert_eq!(
            flow_buttons(&[120.0, 120.0], 10.0, 100.0),
            vec![(0, 0.0), (1, 0.0)]
        );
    }

    #[test]
    fn rango_visible_mantiene_la_seleccionada() {
        assert_eq!(visible_range(10, None, 4), 0..4);
        assert_eq!(visible_range(10, Some(0), 4), 0..4);
        assert_eq!(visible_range(10, Some(3), 4), 0..4);
        assert_eq!(visible_range(10, Some(4), 4), 1..5);
        assert_eq!(visible_range(10, Some(9), 4), 6..10);
        assert_eq!(visible_range(10, Some(50), 4), 6..10);
        assert_eq!(visible_range(2, None, 4), 0..2);
        assert_eq!(visible_range(2, Some(1), 4), 0..2);
        assert_eq!(visible_range(0, None, 4), 0..0);
        assert_eq!(visible_range(5, Some(2), 0), 0..0);
    }

    #[test]
    fn hits_de_lista_de_tareas_son_botones() {
        assert!(Hit::TaskRow(TaskId(1)).is_button());
        assert!(Hit::TaskNew.is_button());
        assert!(Hit::TaskPrincipal.is_button());
        assert!(
            Hit::TaskLaunch {
                id: TaskId(1),
                prompt: true,
            }
            .is_button()
        );
        assert!(
            Hit::TaskLaunch {
                id: TaskId(1),
                prompt: false,
            }
            .is_button()
        );
        assert!(Hit::TaskRelaunch(TaskId(1)).is_button());
        assert!(Hit::TaskOpenAgent(TaskId(1)).is_button());
        assert!(Hit::BackToList.is_button());
    }

    #[test]
    fn tooltip_nueva_terminal_en_tarea_refleja_keymap() {
        let default_map = Keymap::new(&BTreeMap::new());
        assert_eq!(task_new_tab_tooltip(&default_map), "Nueva terminal (⌘T)");

        let mut custom = BTreeMap::new();
        custom.insert("cmd+t".to_string(), "none".to_string());
        custom.insert("cmd+shift+t".to_string(), "new_tab".to_string());
        assert_eq!(
            task_new_tab_tooltip(&Keymap::new(&custom)),
            "Nueva terminal (⌘⇧T)"
        );

        let mut unbound = BTreeMap::new();
        unbound.insert("cmd+t".to_string(), "none".to_string());
        assert_eq!(
            task_new_tab_tooltip(&Keymap::new(&unbound)),
            "Nueva terminal"
        );
    }

    #[test]
    fn ajuste_por_palabras_vacio_saltos_y_palabras_largas() {
        let mono = |s: &str| s.chars().count() as f32 * 10.0;

        assert!(wrap_words("", 80.0, mono).is_empty());
        assert!(wrap_words("   \n  \t ", 80.0, mono).is_empty());

        assert_eq!(
            wrap_words("uno dos tres cuatro", 80.0, mono),
            vec!["uno dos", "tres", "cuatro"]
        );

        assert_eq!(
            wrap_words("primera línea\n\nsegunda línea\r\ntercera", 200.0, mono),
            vec!["primera línea", "", "segunda línea", "tercera"]
        );

        assert_eq!(
            wrap_words("a supercalifragilistico b", 50.0, mono),
            vec!["a", "super", "calif", "ragil", "istic", "o b"]
        );

        assert_eq!(wrap_words("ñandú", 30.0, mono), vec!["ñan", "dú"]);

        assert_eq!(wrap_words("abc", 5.0, mono), vec!["a", "b", "c"]);
    }
}
