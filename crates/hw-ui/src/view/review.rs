use std::borrow::Cow;

use hw_core::git::ChangeKind;
use hw_core::theme::{Color, Theme};
use hw_core::{Rect, ReviewTarget};
use hw_render::{FontStyle, Layer};

use super::{GAP, Hit, HitBox, RADIUS, c, ca};
use crate::App;
use crate::pr_merge::{MERGE_LABEL, MERGE_TIP, offers_merge};
use crate::review::{ReviewState, row_line};
use crate::review_rows::{LineMarks, RowKind};

const SPLIT_MIN_W: f32 = 560.0;
const LIST_MIN_W: f32 = 200.0;
const LIST_MAX_W: f32 = 360.0;
const LIST_RATIO: f32 = 0.3;
const SUMMARY_MAX_LINES: usize = 8;
const SUMMARY_MAX_RATIO: f32 = 0.4;
const SUMMARY_LABEL: &str = "Resumen del agente";

fn files_label(count: usize) -> String {
    if count == 1 {
        "1 archivo".to_string()
    } else {
        format!("{count} archivos")
    }
}

fn seen_label(seen: usize, total: usize) -> String {
    if seen == 0 {
        files_label(total)
    } else {
        format!("{seen} de {total} vistos")
    }
}

fn send_label(count: usize) -> String {
    if count == 1 {
        "Enviar 1 comentario".to_string()
    } else {
        format!("Enviar {count} comentarios")
    }
}

fn count_label(sign: &str, n: u64) -> Option<String> {
    (n > 0).then(|| format!("{sign}{n}"))
}

fn split_path(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((dir, name)) => (dir, name),
        None => ("", path),
    }
}

pub(super) fn kind_letter(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "A",
        ChangeKind::Modified => "M",
        ChangeKind::Deleted => "D",
        ChangeKind::Renamed => "R",
        ChangeKind::Copied => "C",
        ChangeKind::TypeChanged => "T",
        ChangeKind::Unmerged => "U",
        ChangeKind::Untracked => "N",
    }
}

pub(super) fn kind_color(kind: ChangeKind, theme: &Theme) -> Color {
    match kind {
        ChangeKind::Added | ChangeKind::Untracked => theme.done,
        ChangeKind::Modified | ChangeKind::TypeChanged => theme.accent,
        ChangeKind::Deleted => theme.ansi[1],
        ChangeKind::Renamed | ChangeKind::Copied => theme.ansi[5],
        ChangeKind::Unmerged => theme.blocked,
    }
}

fn clip_lines(
    mut lines: Vec<String>,
    max: usize,
    max_w: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<String> {
    if max == 0 {
        return Vec::new();
    }
    if lines.len() <= max {
        return lines;
    }
    lines.truncate(max);
    if let Some(last) = lines.last_mut() {
        while last.ends_with(char::is_whitespace) {
            last.pop();
        }
        while !last.is_empty() {
            let candidate = format!("{last}…");
            if measure(&candidate) <= max_w {
                *last = candidate;
                return lines;
            }
            last.pop();
            while last.ends_with(char::is_whitespace) {
                last.pop();
            }
        }
        *last = "…".to_string();
    }
    lines
}

fn empty_message(review: &ReviewState) -> Option<Cow<'static, str>> {
    if !review.loaded {
        return review
            .error
            .is_none()
            .then_some(Cow::Borrowed("Leyendo los cambios…"));
    }
    if review.files.is_empty() {
        return Some(match review.target {
            ReviewTarget::Task(_) => Cow::Borrowed("La tarea no tiene cambios"),
            ReviewTarget::Project(_) => match review.base.as_deref() {
                Some(base) => Cow::Owned(format!("No hay cambios respecto a {base}")),
                None => Cow::Borrowed("No hay cambios sin commitear"),
            },
        });
    }
    let Some(diff) = review.current_diff() else {
        return review
            .error
            .is_none()
            .then_some(Cow::Borrowed("Leyendo el archivo…"));
    };
    if diff.binary {
        return Some(Cow::Borrowed("Archivo binario"));
    }
    if diff.hunks.is_empty() {
        let renamed_or_copied = review
            .current()
            .is_some_and(|file| matches!(file.kind, ChangeKind::Renamed | ChangeKind::Copied));
        return Some(Cow::Borrowed(if renamed_or_copied {
            "Solo cambió el nombre"
        } else {
            "Sin cambios de contenido"
        }));
    }
    None
}

impl App {
    pub(super) fn draw_review(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, main: Rect) {
        let Some(mut review) = self.review.take() else {
            return;
        };
        self.draw_review_panels(l, hits, main, &mut review);
        self.review = Some(review);
    }

    fn draw_review_panels(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        main: Rect,
        review: &mut ReviewState,
    ) {
        let s = self.scale;
        if main.w >= SPLIT_MIN_W * s {
            let list_w = (main.w * LIST_RATIO)
                .clamp(LIST_MIN_W * s, LIST_MAX_W * s)
                .round();
            let gap = GAP * s;
            let list_area = Rect::new(main.x, main.y, list_w, main.h);
            let diff_area = Rect::new(
                main.x + list_w + gap,
                main.y,
                (main.w - list_w - gap).max(1.0),
                main.h,
            );
            self.draw_review_list(l, hits, list_area, review);
            self.draw_review_diff(l, hits, diff_area, review);
        } else {
            self.draw_review_diff(l, hits, main, review);
        }
    }

    fn draw_review_list(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        area: Rect,
        review: &mut ReviewState,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        l.rounded(area.x, area.y, area.w, area.h, RADIUS * s, c(t.term_bg));
        hits.push(HitBox {
            rect: area,
            hit: Hit::ReviewList,
            tooltip: None,
        });

        let pad = 12.0 * s;
        let x0 = (area.x + pad).round();
        let x1 = (area.right() - pad).round();
        let content_w = (x1 - x0).max(0.0);
        let y0 = (area.y + pad).round();

        let (bold_a, bold_lh, ui_a, ui_lh, small_a, small_lh, small_bold_a, small_bold_lh) = {
            let ts = self.ts();
            let (ba, blh) = ts.ui_line(FontStyle::UiBold);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let (sba, sblh) = ts.ui_line(FontStyle::UiSmallBold);
            (ba, blh, ua, ulh, sa, slh, sba, sblh)
        };

        let hdr_h = bold_lh.max(small_lh);
        let stat_gap = 6.0 * s;
        if review.loaded && content_w > 0.0 {
            let label = seen_label(review.seen_count(), review.files.len());
            let (added, removed) = review.totals();
            let added_text = count_label("+", added);
            let removed_text = count_label("−", removed);
            let ts = self.ts();
            let added_w = added_text
                .as_deref()
                .map_or(0.0, |text| ts.measure(text, FontStyle::UiSmall));
            let removed_w = removed_text
                .as_deref()
                .map_or(0.0, |text| ts.measure(text, FontStyle::UiSmall));
            let stats_w = match (added_text.is_some(), removed_text.is_some()) {
                (true, true) => added_w + stat_gap + removed_w,
                (true, false) => added_w,
                (false, true) => removed_w,
                (false, false) => 0.0,
            };
            let hdr_small_base = (y0 + (hdr_h - small_lh) / 2.0 + small_a).round();
            let hdr_bold_base = (y0 + (hdr_h - bold_lh) / 2.0 + bold_a).round();

            let label_max_w = if stats_w > 0.0 && stats_w + 8.0 * s <= content_w {
                let mut cursor = x1;
                if let Some(ref text) = removed_text {
                    cursor = (cursor - removed_w).round();
                    l.text(
                        ts,
                        text,
                        cursor,
                        hdr_small_base,
                        FontStyle::UiSmall,
                        c(t.ansi[1]),
                        removed_w + 1.0,
                    );
                    if added_text.is_some() {
                        cursor -= stat_gap;
                    }
                }
                if let Some(ref text) = added_text {
                    cursor = (cursor - added_w).round();
                    l.text(
                        ts,
                        text,
                        cursor,
                        hdr_small_base,
                        FontStyle::UiSmall,
                        c(t.done),
                        added_w + 1.0,
                    );
                }
                (cursor - 8.0 * s - x0).max(0.0)
            } else {
                content_w
            };

            if label_max_w > 0.0 {
                l.text(
                    ts,
                    &label,
                    x0,
                    hdr_bold_base,
                    FontStyle::UiBold,
                    c(t.text_bright),
                    label_max_w,
                );
            }
        }

        let sep_y = (y0 + hdr_h + 8.0 * s).round();
        let sep_h = (1.0 * s).max(1.0);
        if review.loaded && content_w > 0.0 {
            l.rect(x0, sep_y, content_w, sep_h, c(t.border));
        }
        let list_y = sep_y + 8.0 * s;
        let row_h = (ui_lh + 10.0 * s).round();
        let total_avail_h = (area.bottom() - pad - list_y).max(0.0);

        let summary = review
            .target
            .task()
            .and_then(|id| self.session.task(id))
            .and_then(|task| task.summary.clone());
        let summary_top_gap = 8.0 * s;
        let summary_sep_gap = 8.0 * s;
        let summary_label_gap = 4.0 * s;
        let summary_line_gap = 2.0 * s;
        let summary_step = small_lh + summary_line_gap;
        let summary_chrome =
            summary_top_gap + sep_h + summary_sep_gap + small_bold_lh + summary_label_gap;
        let summary_lines = if content_w > 0.0
            && let Some(ref text) = summary
        {
            let max_block_h = (area.h * SUMMARY_MAX_RATIO).min(total_avail_h);
            let avail_lines_h = (max_block_h - summary_chrome).max(0.0);
            let max_lines = if summary_step > 0.0 {
                ((avail_lines_h + summary_line_gap) / summary_step)
                    .floor()
                    .max(0.0) as usize
            } else {
                0
            }
            .min(SUMMARY_MAX_LINES);
            if max_lines > 0 {
                let ts = self.ts();
                let wrapped = super::task_list::wrap_words(text, content_w, |line| {
                    ts.measure(line, FontStyle::UiSmall)
                });
                clip_lines(wrapped, max_lines, content_w, |line| {
                    ts.measure(line, FontStyle::UiSmall)
                })
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let summary_reserve = if summary_lines.is_empty() {
            0.0
        } else {
            summary_chrome + summary_lines.len() as f32 * summary_step - summary_line_gap
        };
        let avail_h = (total_avail_h - summary_reserve).max(0.0);
        let capacity = if row_h > 0.0 {
            (avail_h / row_h).floor().max(0.0) as usize
        } else {
            0
        };
        let range = review.list_window(capacity);
        let allow_hover = self.settings.is_none()
            && self.task_modal.is_none()
            && self.shortcuts.is_none()
            && self.picker.is_none();
        let row_pad = 8.0 * s;
        let kind_slot = 16.0 * s;

        for (vis_i, i) in range.enumerate() {
            let file = &review.files[i];
            let ry = (list_y + vis_i as f32 * row_h).round();
            let rect = Rect::new(x0, ry, content_w, row_h);
            let selected = i == review.selected;
            let seen = review.is_seen(&file.path);
            let hover = allow_hover && self.hovered(rect);

            if selected {
                l.rounded(rect.x, rect.y, rect.w, rect.h, 6.0 * s, c(t.active_bg));
            } else if hover {
                l.rounded(rect.x, rect.y, rect.w, rect.h, 6.0 * s, c(t.hover_bg));
            }
            hits.push(HitBox {
                rect,
                hit: Hit::ReviewFile(i),
                tooltip: Some(file.path.clone()),
            });

            let left = rect.x + row_pad;
            let right = rect.right() - row_pad;
            if right <= left {
                continue;
            }

            let kind_base = (rect.y + (rect.h - small_bold_lh) / 2.0 + small_bold_a).round();
            let ui_base = (rect.y + (rect.h - ui_lh) / 2.0 + ui_a).round();
            let small_base = (rect.y + (rect.h - small_lh) / 2.0 + small_a).round();
            let name_x = left + kind_slot;
            let ts = self.ts();

            let kind_fg = if seen {
                t.text_dim
            } else {
                kind_color(file.kind, &t)
            };
            l.text(
                ts,
                kind_letter(file.kind),
                left,
                kind_base,
                FontStyle::UiSmallBold,
                c(kind_fg),
                (right - left).max(0.0),
            );

            let mut right_limit = right;
            if file.binary {
                let bin_w = ts.measure("bin", FontStyle::UiSmall);
                let bin_x = (right - bin_w).round();
                if bin_x > name_x + 8.0 * s {
                    l.text(
                        ts,
                        "bin",
                        bin_x,
                        small_base,
                        FontStyle::UiSmall,
                        c(t.text_dim),
                        bin_w + 1.0,
                    );
                    right_limit = bin_x - 8.0 * s;
                }
            } else {
                let removed_text = file.removed.and_then(|r| count_label("−", u64::from(r)));
                let added_text = file.added.and_then(|a| count_label("+", u64::from(a)));
                let removed_w = removed_text
                    .as_deref()
                    .map_or(0.0, |text| ts.measure(text, FontStyle::UiSmall));
                let added_w = added_text
                    .as_deref()
                    .map_or(0.0, |text| ts.measure(text, FontStyle::UiSmall));
                let stats_w = match (added_text.is_some(), removed_text.is_some()) {
                    (true, true) => added_w + stat_gap + removed_w,
                    (true, false) => added_w,
                    (false, true) => removed_w,
                    (false, false) => 0.0,
                };
                if stats_w > 0.0 && right - stats_w > name_x + 8.0 * s {
                    let mut cursor = right;
                    if let Some(ref text) = removed_text {
                        cursor = (cursor - removed_w).round();
                        l.text(
                            ts,
                            text,
                            cursor,
                            small_base,
                            FontStyle::UiSmall,
                            c(t.ansi[1]),
                            removed_w + 1.0,
                        );
                        if added_text.is_some() {
                            cursor -= stat_gap;
                        }
                    }
                    if let Some(ref text) = added_text {
                        cursor = (cursor - added_w).round();
                        l.text(
                            ts,
                            text,
                            cursor,
                            small_base,
                            FontStyle::UiSmall,
                            c(t.done),
                            added_w + 1.0,
                        );
                    }
                    right_limit = cursor - 8.0 * s;
                }
            }

            if seen {
                let check_w = ts.measure("✓", FontStyle::UiSmall);
                let check_x = (right_limit - check_w).round();
                if check_x > name_x + 8.0 * s {
                    l.text(
                        ts,
                        "✓",
                        check_x,
                        small_base,
                        FontStyle::UiSmall,
                        c(t.done),
                        check_w + 1.0,
                    );
                    right_limit = check_x - 8.0 * s;
                }
            }

            let pending = review.pending_count(&file.path);
            if pending > 0 {
                let pending_text = pending.to_string();
                let pending_w = ts.measure(&pending_text, FontStyle::UiSmall);
                let dot_d = 6.0 * s;
                let dot_gap = 4.0 * s;
                let badge_w = dot_d + dot_gap + pending_w;
                let badge_x = (right_limit - badge_w).round();
                if badge_x > name_x + 8.0 * s {
                    let dot_y = (rect.y + (rect.h - dot_d) / 2.0).round();
                    l.rounded(badge_x, dot_y, dot_d, dot_d, dot_d / 2.0, c(t.blocked));
                    l.text(
                        ts,
                        &pending_text,
                        (badge_x + dot_d + dot_gap).round(),
                        small_base,
                        FontStyle::UiSmall,
                        c(t.blocked),
                        pending_w + 1.0,
                    );
                    right_limit = badge_x - 8.0 * s;
                }
            }

            let name_avail = (right_limit - name_x).max(0.0);
            if name_avail > 0.0 {
                let (dir, name) = split_path(&file.path);
                let name_color = c(if selected {
                    t.text_bright
                } else if seen {
                    t.text_dim
                } else if hover {
                    t.text_bright
                } else {
                    t.text
                });
                let drawn_name_w = l.text(
                    ts,
                    name,
                    name_x,
                    ui_base,
                    FontStyle::Ui,
                    name_color,
                    name_avail,
                );
                if !dir.is_empty() {
                    let dir_x = name_x + drawn_name_w + 6.0 * s;
                    let dir_avail = (right_limit - dir_x).max(0.0);
                    if dir_avail > 8.0 * s {
                        l.text(
                            ts,
                            dir,
                            dir_x,
                            small_base,
                            FontStyle::UiSmall,
                            c(t.text_dim),
                            dir_avail,
                        );
                    }
                }
            }
        }

        if !summary_lines.is_empty() {
            let summary_sep_y = (area.bottom() - pad - summary_reserve + summary_top_gap).round();
            l.rect(x0, summary_sep_y, content_w, sep_h, c(t.border));
            let mut sy = summary_sep_y + sep_h + summary_sep_gap;
            let ts = self.ts();
            l.text(
                ts,
                SUMMARY_LABEL,
                x0,
                (sy + small_bold_a).round(),
                FontStyle::UiSmallBold,
                c(t.text_dim),
                content_w,
            );
            sy += small_bold_lh + summary_label_gap;
            for line in &summary_lines {
                if !line.is_empty() {
                    l.text(
                        ts,
                        line,
                        x0,
                        (sy + small_a).round(),
                        FontStyle::UiSmall,
                        c(t.text),
                        content_w,
                    );
                }
                sy += summary_step;
            }
        }
    }

    fn draw_review_diff(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        area: Rect,
        review: &mut ReviewState,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        l.rounded(area.x, area.y, area.w, area.h, RADIUS * s, c(t.term_bg));
        hits.push(HitBox {
            rect: area,
            hit: Hit::ReviewDiff,
            tooltip: None,
        });

        let pad = 12.0 * s;
        let x0 = (area.x + pad).round();
        let x1 = (area.right() - pad).round();
        let content_w = (x1 - x0).max(0.0);
        let y0 = (area.y + pad).round();

        let (
            bold_a,
            bold_lh,
            ui_a,
            ui_lh,
            small_a,
            small_lh,
            small_bold_a,
            small_bold_lh,
            close_text_w,
            ellipsis_bold_w,
            ellipsis_ui_w,
            ellipsis_small_w,
        ) = {
            let ts = self.ts();
            let (ba, blh) = ts.ui_line(FontStyle::UiBold);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let (sba, sblh) = ts.ui_line(FontStyle::UiSmallBold);
            let close_w = ts.measure("Cerrar", FontStyle::UiSmall);
            let eb = ts.measure("…", FontStyle::UiBold);
            let eu = ts.measure("…", FontStyle::Ui);
            let es = ts.measure("…", FontStyle::UiSmall);
            (ba, blh, ua, ulh, sa, slh, sba, sblh, close_w, eb, eu, es)
        };

        let hdr_h = bold_lh.max(small_lh);
        let allow_hover = self.settings.is_none()
            && self.task_modal.is_none()
            && self.shortcuts.is_none()
            && self.picker.is_none();

        if content_w > 0.0 && y0 + hdr_h <= area.bottom() {
            let close_pad_x = 8.0 * s;
            let close_w = (close_text_w + close_pad_x * 2.0).ceil().min(content_w);
            let close_x = (x1 - close_w).round().max(x0);
            let close_h = (small_lh + 6.0 * s).round().min(hdr_h + 4.0 * s);
            let close_y = (y0 + (hdr_h - close_h) / 2.0).round().max(area.y);
            let close_h = close_h.min((area.bottom() - close_y).max(0.0));
            let close_rect = Rect::new(close_x, close_y, close_w, close_h);
            let close_hover = allow_hover && self.hovered(close_rect);

            if close_hover {
                l.rounded(
                    close_rect.x,
                    close_rect.y,
                    close_rect.w,
                    close_rect.h,
                    6.0 * s,
                    c(t.hover_bg),
                );
            }
            hits.push(HitBox {
                rect: close_rect,
                hit: Hit::ReviewClose,
                tooltip: Some("Volver (Esc)".to_string()),
            });

            let close_text_avail = (close_rect.w - close_pad_x * 2.0).max(0.0);
            if close_text_avail >= ellipsis_small_w {
                let close_base = (close_rect.y + (close_rect.h - small_lh) / 2.0 + small_a).round();
                let ts = self.ts();
                l.text(
                    ts,
                    "Cerrar",
                    (close_rect.x + close_pad_x).round(),
                    close_base,
                    FontStyle::UiSmall,
                    c(if close_hover {
                        t.text_bright
                    } else {
                        t.text_dim
                    }),
                    close_text_avail,
                );
            }

            let mut right_edge = close_x;
            let mut title_limit = (close_x - 8.0 * s).max(x0);
            let can_edit = review
                .current()
                .is_some_and(|file| file.kind != ChangeKind::Deleted);
            if can_edit && close_h > 0.0 {
                let edit_text_w = self.ts().measure("Editor", FontStyle::UiSmall);
                let edit_w = (edit_text_w + close_pad_x * 2.0).ceil();
                let edit_x = (right_edge - 8.0 * s - edit_w).round();
                if edit_x >= x0 {
                    let edit_rect = Rect::new(edit_x, close_y, edit_w, close_h);
                    let edit_hover = allow_hover && self.hovered(edit_rect);
                    if edit_hover {
                        l.rounded(
                            edit_rect.x,
                            edit_rect.y,
                            edit_rect.w,
                            edit_rect.h,
                            6.0 * s,
                            c(t.hover_bg),
                        );
                    }
                    hits.push(HitBox {
                        rect: edit_rect,
                        hit: Hit::ReviewEdit,
                        tooltip: Some("Abrir en el editor, en la línea actual (e)".to_string()),
                    });
                    let edit_base =
                        (edit_rect.y + (edit_rect.h - small_lh) / 2.0 + small_a).round();
                    let ts = self.ts();
                    l.text(
                        ts,
                        "Editor",
                        (edit_rect.x + close_pad_x).round(),
                        edit_base,
                        FontStyle::UiSmall,
                        c(if edit_hover {
                            t.text_bright
                        } else {
                            t.text_dim
                        }),
                        edit_text_w + 2.0,
                    );
                    right_edge = edit_x;
                    title_limit = (edit_x - 8.0 * s).max(x0);
                }
            }
            let merge_task = review.target.task().filter(|&task_id| {
                self.session.task(task_id).is_some_and(|task| {
                    offers_merge(
                        task,
                        self.pr_states.get(task_id),
                        self.merge_ops.is_merging(task_id),
                    )
                })
            });
            if let Some(task_id) = merge_task
                && close_h > 0.0
            {
                let merge_text_w = self.ts().measure(MERGE_LABEL, FontStyle::UiSmall);
                let merge_pad_x = 10.0 * s;
                let merge_w = (merge_text_w + merge_pad_x * 2.0).ceil();
                let merge_x = (right_edge - 8.0 * s - merge_w).round();
                if merge_x >= x0 {
                    let merge_rect = Rect::new(merge_x, close_y, merge_w, close_h);
                    let merge_hover = allow_hover && self.hovered(merge_rect);
                    let bg = ca(t.done, if merge_hover { 0.24 } else { 0.14 });
                    let border = ca(t.done, if merge_hover { 0.85 } else { 0.55 });
                    let fg = c(if merge_hover { t.text_bright } else { t.done });
                    l.bordered(
                        merge_rect.x,
                        merge_rect.y,
                        merge_rect.w,
                        merge_rect.h,
                        6.0 * s,
                        bg,
                        1.0 * s,
                        border,
                    );
                    let merge_base =
                        (merge_rect.y + (merge_rect.h - small_lh) / 2.0 + small_a).round();
                    let ts = self.ts();
                    l.text(
                        ts,
                        MERGE_LABEL,
                        (merge_rect.x + merge_pad_x).round(),
                        merge_base,
                        FontStyle::UiSmall,
                        fg,
                        merge_text_w + 2.0,
                    );
                    hits.push(HitBox {
                        rect: merge_rect,
                        hit: Hit::TaskMerge(task_id),
                        tooltip: Some(MERGE_TIP.to_string()),
                    });
                    right_edge = merge_x;
                    title_limit = (merge_x - 8.0 * s).max(x0);
                }
            }
            let pending = review.pending_total();
            if pending > 0 && close_h > 0.0 {
                let send_text = send_label(pending);
                let send_text_w = self.ts().measure(&send_text, FontStyle::UiSmall);
                let send_pad_x = 10.0 * s;
                let send_w = (send_text_w + send_pad_x * 2.0).ceil();
                let send_x = (right_edge - 8.0 * s - send_w).round();
                if send_x >= x0 {
                    let send_rect = Rect::new(send_x, close_y, send_w, close_h);
                    let send_hover = allow_hover && self.hovered(send_rect);
                    let bg = ca(t.accent, if send_hover { 0.24 } else { 0.14 });
                    let border = ca(t.accent, if send_hover { 0.85 } else { 0.55 });
                    let fg = c(if send_hover { t.text_bright } else { t.accent });
                    l.bordered(
                        send_rect.x,
                        send_rect.y,
                        send_rect.w,
                        send_rect.h,
                        6.0 * s,
                        bg,
                        1.0 * s,
                        border,
                    );
                    let send_base =
                        (send_rect.y + (send_rect.h - small_lh) / 2.0 + small_a).round();
                    let ts = self.ts();
                    l.text(
                        ts,
                        &send_text,
                        (send_rect.x + send_pad_x).round(),
                        send_base,
                        FontStyle::UiSmall,
                        fg,
                        send_text_w + 2.0,
                    );
                    hits.push(HitBox {
                        rect: send_rect,
                        hit: Hit::ReviewSend,
                        tooltip: Some("Enviar al agente de la tarea (s)".to_string()),
                    });
                    title_limit = (send_x - 8.0 * s).max(x0);
                }
            }
            let title_avail = (title_limit - x0).max(0.0);
            if title_avail >= ellipsis_bold_w
                && let Some(file) = review.current()
            {
                let hdr_bold_base = (y0 + (hdr_h - bold_lh) / 2.0 + bold_a).round();
                let hdr_small_base = (y0 + (hdr_h - small_lh) / 2.0 + small_a).round();
                let ts = self.ts();
                let drawn_w = l.text(
                    ts,
                    &file.path,
                    x0,
                    hdr_bold_base,
                    FontStyle::UiBold,
                    c(t.text_bright),
                    title_avail,
                );
                if let Some(ref old_path) = file.old_path {
                    let old_x = x0 + drawn_w;
                    let old_avail = (title_limit - old_x).max(0.0);
                    if old_avail > 8.0 * s && old_avail >= ellipsis_small_w {
                        let old_text = format!(" ← {old_path}");
                        l.text(
                            ts,
                            &old_text,
                            old_x,
                            hdr_small_base,
                            FontStyle::UiSmall,
                            c(t.text_dim),
                            old_avail,
                        );
                    }
                }
            }
        }

        let sep_y = (y0 + hdr_h + 8.0 * s).round();
        let sep_h = (1.0 * s).max(1.0);
        if content_w > 0.0 && sep_y + sep_h <= area.bottom() {
            l.rect(x0, sep_y, content_w, sep_h, c(t.border));
        }

        let mut body_y = sep_y + 8.0 * s;
        if let Some(ref error) = review.error {
            if content_w >= ellipsis_ui_w && body_y + ui_lh <= area.bottom() - pad {
                let err_base = (body_y + ui_a).round();
                let ts = self.ts();
                l.text(
                    ts,
                    error,
                    x0,
                    err_base,
                    FontStyle::Ui,
                    c(t.blocked),
                    content_w,
                );
            }
            body_y += ui_lh + 8.0 * s;
        }

        let (cw, ch) = self.cell_metrics();
        let baseline = self
            .renderer
            .as_ref()
            .map_or(12.0, |r| r.text.metrics.baseline);
        let total_cells = if cw > 0.0 {
            (content_w / cw).floor().max(0.0) as usize
        } else {
            0
        };

        let d0 = review.digits();
        let cols0 = total_cells.saturating_sub(2 * d0 + 4);
        review.prepare_rows(cols0);
        let d = review.digits();
        if d != d0 {
            let cols = total_cells.saturating_sub(2 * d + 4);
            review.prepare_rows(cols);
        }

        let avail_h = (area.bottom() - pad - body_y).max(0.0);
        if review.rows().is_empty() {
            if let Some(msg) = empty_message(review)
                && content_w >= ellipsis_ui_w
                && avail_h >= ui_lh
            {
                let ts = self.ts();
                let msg_w = ts.measure(&msg, FontStyle::Ui);
                let msg_x = if msg_w <= content_w {
                    (x0 + (content_w - msg_w) / 2.0).round()
                } else {
                    x0
                };
                let msg_base = (body_y + (avail_h - ui_lh) / 2.0 + ui_a).round();
                l.text(
                    ts,
                    &msg,
                    msg_x,
                    msg_base,
                    FontStyle::Ui,
                    c(t.text_dim),
                    content_w,
                );
            }
            return;
        }

        let capacity = if ch > 0.0 {
            (avail_h / ch).floor().max(0.0) as usize
        } else {
            0
        };
        let range = review.diff_window(capacity);
        let cursor = review.cursor();
        let diff = review.current_diff();
        let rows = review.rows();
        let mut marks = LineMarks::new();
        let old_x = x0;
        let new_x = x0 + (d + 1) as f32 * cw;
        let sign_x = x0 + (2 * d + 2) as f32 * cw;
        let text_x = x0 + (2 * d + 4) as f32 * cw;
        let old_avail = (x1 - old_x).max(0.0);
        let new_avail = (x1 - new_x).max(0.0);
        let text_avail = (x1 - text_x).max(0.0);
        let ts = self.ts();

        for (vis_i, row_idx) in range.enumerate() {
            let row = &rows[row_idx];
            let ry = (body_y + vis_i as f32 * ch).round();
            let row_base = ry + baseline;

            let bg = match row.kind {
                RowKind::Added => Some(ca(t.done, 0.12)),
                RowKind::Removed => Some(ca(t.ansi[1], 0.12)),
                RowKind::Hunk => Some(ca(t.accent, 0.08)),
                RowKind::Comment => Some(ca(t.blocked, 0.10)),
                RowKind::CommentMinor => Some(ca(t.accent, 0.10)),
                RowKind::CommentSent => Some(ca(t.text_dim, 0.10)),
                RowKind::Context | RowKind::Note => None,
            };
            if let Some(bg) = bg {
                l.rect(area.x, ry, area.w, ch, bg);
            }
            let bar = match row.kind {
                RowKind::Comment => Some(c(t.blocked)),
                RowKind::CommentMinor => Some(c(t.accent)),
                RowKind::CommentSent => Some(c(t.text_dim)),
                _ => None,
            };
            if let Some(bar) = bar {
                l.rect(area.x, ry, 3.0 * s, ch, bar);
            }
            if let Some(pos) = row_line(row) {
                hits.push(HitBox {
                    rect: Rect::new(area.x, ry, area.w, ch),
                    hit: Hit::ReviewRow(row_idx),
                    tooltip: None,
                });
                if cursor == Some(pos) {
                    l.rect(area.x, ry, area.w, ch, ca(t.text_bright, 0.07));
                    l.rect(area.x, ry, 3.0 * s, ch, c(t.accent));
                }
            }

            if cw <= 0.0 {
                continue;
            }

            if let Some(n) = row.old
                && old_avail >= cw
            {
                let num = format!("{n:>d$}");
                l.text(
                    ts,
                    &num,
                    old_x,
                    row_base,
                    FontStyle::Regular,
                    c(t.text_dim),
                    old_avail,
                );
            }
            if let Some(n) = row.new
                && new_avail >= cw
            {
                let num = format!("{n:>d$}");
                l.text(
                    ts,
                    &num,
                    new_x,
                    row_base,
                    FontStyle::Regular,
                    c(t.text_dim),
                    new_avail,
                );
            }

            let has_number = row.old.is_some() || row.new.is_some();
            if has_number && x1 - sign_x >= cw {
                let sign = match row.kind {
                    RowKind::Added => Some(("+", c(t.done))),
                    RowKind::Removed => Some(("-", c(t.ansi[1]))),
                    RowKind::Hunk
                    | RowKind::Context
                    | RowKind::Note
                    | RowKind::Comment
                    | RowKind::CommentMinor
                    | RowKind::CommentSent => None,
                };
                if let Some((sym, color)) = sign {
                    l.text(
                        ts,
                        sym,
                        sign_x,
                        row_base,
                        FontStyle::Regular,
                        color,
                        cw + 1.0,
                    );
                }
            }

            if !row.text.is_empty() && text_avail >= cw {
                if let Some(diff) = diff {
                    let mark_color = match row.kind {
                        RowKind::Added => Some(ca(t.done, 0.28)),
                        RowKind::Removed => Some(ca(t.ansi[1], 0.28)),
                        _ => None,
                    };
                    if let Some(color) = mark_color {
                        for (col, width) in marks.spans(diff, row) {
                            let mx = text_x + col as f32 * cw;
                            if mx >= x1 {
                                continue;
                            }
                            let mw = (width as f32 * cw).min(x1 - mx);
                            if mw > 0.0 {
                                l.rect(mx, ry, mw, ch, color);
                            }
                        }
                    }
                }
                let (style, text_base, text_color) = if row.header {
                    let color = match row.kind {
                        RowKind::Comment => c(t.blocked),
                        RowKind::CommentMinor => c(t.accent),
                        _ => c(t.text_dim),
                    };
                    (
                        FontStyle::UiSmallBold,
                        (ry + (ch - small_bold_lh) / 2.0 + small_bold_a).round(),
                        color,
                    )
                } else {
                    let color = match row.kind {
                        RowKind::Comment | RowKind::CommentMinor => c(t.text_bright),
                        RowKind::Hunk | RowKind::Note | RowKind::CommentSent => c(t.text_dim),
                        RowKind::Context | RowKind::Added | RowKind::Removed => c(t.term_fg),
                    };
                    (FontStyle::Regular, row_base, color)
                };
                l.text(
                    ts, &row.text, text_x, text_base, style, text_color, text_avail,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn etiqueta_de_cantidad_de_archivos() {
        assert_eq!(files_label(0), "0 archivos");
        assert_eq!(files_label(1), "1 archivo");
        assert_eq!(files_label(3), "3 archivos");
    }

    #[test]
    fn etiqueta_de_archivos_vistos() {
        assert_eq!(seen_label(0, 0), "0 archivos");
        assert_eq!(seen_label(0, 1), "1 archivo");
        assert_eq!(seen_label(0, 14), "14 archivos");
        assert_eq!(seen_label(1, 14), "1 de 14 vistos");
        assert_eq!(seen_label(2, 14), "2 de 14 vistos");
        assert_eq!(seen_label(14, 14), "14 de 14 vistos");
    }

    #[test]
    fn etiqueta_de_envio_de_comentarios() {
        assert_eq!(send_label(1), "Enviar 1 comentario");
        assert_eq!(send_label(3), "Enviar 3 comentarios");
    }

    #[test]
    fn etiqueta_de_conteo_omite_cero() {
        assert_eq!(count_label("+", 0), None);
        assert_eq!(count_label("−", 0), None);
        assert_eq!(count_label("+", 7), Some("+7".to_string()));
        assert_eq!(count_label("−", 12), Some("−12".to_string()));
    }

    #[test]
    fn divide_carpeta_y_nombre() {
        assert_eq!(split_path("a/b/c.rs"), ("a/b", "c.rs"));
        assert_eq!(split_path("c.rs"), ("", "c.rs"));
        assert_eq!(split_path("src/main.rs"), ("src", "main.rs"));
    }

    #[test]
    fn letra_por_tipo_de_cambio() {
        assert_eq!(kind_letter(ChangeKind::Added), "A");
        assert_eq!(kind_letter(ChangeKind::Modified), "M");
        assert_eq!(kind_letter(ChangeKind::Deleted), "D");
        assert_eq!(kind_letter(ChangeKind::Renamed), "R");
        assert_eq!(kind_letter(ChangeKind::Copied), "C");
        assert_eq!(kind_letter(ChangeKind::TypeChanged), "T");
        assert_eq!(kind_letter(ChangeKind::Unmerged), "U");
        assert_eq!(kind_letter(ChangeKind::Untracked), "N");
    }

    #[test]
    fn color_por_tipo_de_cambio() {
        let t = Theme::one_dark();
        assert_eq!(kind_color(ChangeKind::Added, &t), t.done);
        assert_eq!(kind_color(ChangeKind::Untracked, &t), t.done);
        assert_eq!(kind_color(ChangeKind::Modified, &t), t.accent);
        assert_eq!(kind_color(ChangeKind::TypeChanged, &t), t.accent);
        assert_eq!(kind_color(ChangeKind::Deleted, &t), t.ansi[1]);
        assert_eq!(kind_color(ChangeKind::Renamed, &t), t.ansi[5]);
        assert_eq!(kind_color(ChangeKind::Copied, &t), t.ansi[5]);
        assert_eq!(kind_color(ChangeKind::Unmerged, &t), t.blocked);
    }

    fn review_con_archivo(kind: ChangeKind) -> ReviewState {
        let mut review = ReviewState::new(
            ReviewTarget::Task(hw_core::TaskId(1)),
            std::path::PathBuf::from("/tmp/repo"),
            None,
        );
        review.loaded = true;
        review.files.push(hw_core::git::ChangedFile {
            path: "src/lib.rs".to_string(),
            old_path: None,
            kind,
            added: None,
            removed: None,
            binary: false,
        });
        review
    }

    #[test]
    fn mensaje_vacio_mientras_lee_cambios() {
        let review = ReviewState::new(
            ReviewTarget::Task(hw_core::TaskId(1)),
            std::path::PathBuf::from("/tmp/repo"),
            None,
        );
        assert_eq!(
            empty_message(&review).as_deref(),
            Some("Leyendo los cambios…")
        );
    }

    #[test]
    fn mensaje_vacio_sin_cambios() {
        let mut review = ReviewState::new(
            ReviewTarget::Task(hw_core::TaskId(1)),
            std::path::PathBuf::from("/tmp/repo"),
            None,
        );
        review.loaded = true;
        assert_eq!(
            empty_message(&review).as_deref(),
            Some("La tarea no tiene cambios")
        );
    }

    #[test]
    fn mensaje_vacio_proyecto_sin_cambios() {
        let mut review = ReviewState::new(
            ReviewTarget::Project(hw_core::WorkspaceId(1)),
            std::path::PathBuf::from("/tmp/repo"),
            None,
        );
        review.loaded = true;
        assert_eq!(
            empty_message(&review).as_deref(),
            Some("No hay cambios sin commitear")
        );
    }

    #[test]
    fn mensaje_vacio_proyecto_con_commits() {
        let mut review = ReviewState::new(
            ReviewTarget::Project(hw_core::WorkspaceId(1)),
            std::path::PathBuf::from("/tmp/repo"),
            None,
        );
        review.loaded = true;
        review.base = Some("origin/main".to_string());
        assert_eq!(
            empty_message(&review).as_deref(),
            Some("No hay cambios respecto a origin/main")
        );
    }

    #[test]
    fn mensaje_vacio_mientras_lee_archivo() {
        let review = review_con_archivo(ChangeKind::Modified);
        assert_eq!(
            empty_message(&review).as_deref(),
            Some("Leyendo el archivo…")
        );
    }

    #[test]
    fn mensaje_vacio_archivo_binario() {
        let mut review = review_con_archivo(ChangeKind::Modified);
        review.diff = Some((
            "src/lib.rs".to_string(),
            hw_core::diff::FileDiff {
                hunks: Vec::new(),
                binary: true,
                truncated: false,
            },
        ));
        assert_eq!(empty_message(&review).as_deref(), Some("Archivo binario"));
    }

    #[test]
    fn mensaje_vacio_renombrado_o_copiado_sin_fragmentos() {
        for kind in [ChangeKind::Renamed, ChangeKind::Copied] {
            let mut review = review_con_archivo(kind);
            review.diff = Some(("src/lib.rs".to_string(), hw_core::diff::FileDiff::default()));
            assert_eq!(
                empty_message(&review).as_deref(),
                Some("Solo cambió el nombre")
            );
        }
    }

    #[test]
    fn mensaje_vacio_sin_cambios_de_contenido() {
        let mut review = review_con_archivo(ChangeKind::Modified);
        review.diff = Some(("src/lib.rs".to_string(), hw_core::diff::FileDiff::default()));
        assert_eq!(
            empty_message(&review).as_deref(),
            Some("Sin cambios de contenido")
        );
    }

    #[test]
    fn mensaje_vacio_ninguno_en_otros_casos() {
        let mut con_error_inicial = ReviewState::new(
            ReviewTarget::Task(hw_core::TaskId(1)),
            std::path::PathBuf::from("/tmp/repo"),
            None,
        );
        con_error_inicial.error = Some("falló git".to_string());
        assert_eq!(empty_message(&con_error_inicial), None);

        let mut con_error_de_archivo = review_con_archivo(ChangeKind::Modified);
        con_error_de_archivo.error = Some("falló el diff".to_string());
        assert_eq!(empty_message(&con_error_de_archivo), None);

        let mut con_fragmentos = review_con_archivo(ChangeKind::Modified);
        con_fragmentos.diff = Some((
            "src/lib.rs".to_string(),
            hw_core::diff::FileDiff {
                hunks: vec![hw_core::diff::Hunk {
                    old_start: 1,
                    old_count: 1,
                    new_start: 1,
                    new_count: 1,
                    section: String::new(),
                    lines: Vec::new(),
                }],
                binary: false,
                truncated: false,
            },
        ));
        assert_eq!(empty_message(&con_fragmentos), None);
    }

    #[test]
    fn recorte_de_lineas_con_puntos_suspensivos() {
        let mono = |s: &str| s.chars().count() as f32 * 10.0;
        let lines = |xs: &[&str]| xs.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        assert_eq!(
            clip_lines(lines(&["uno", "dos"]), 2, 100.0, mono),
            lines(&["uno", "dos"])
        );
        assert_eq!(
            clip_lines(lines(&["uno", "dos"]), 4, 100.0, mono),
            lines(&["uno", "dos"])
        );
        assert_eq!(
            clip_lines(lines(&["uno", "dos", "tres"]), 2, 100.0, mono),
            lines(&["uno", "dos…"])
        );
        assert!(clip_lines(lines(&["uno", "dos"]), 0, 100.0, mono).is_empty());
        assert_eq!(
            clip_lines(lines(&["uno", "abcdef", "tres"]), 2, 60.0, mono),
            lines(&["uno", "abcde…"])
        );
        assert_eq!(
            clip_lines(lines(&["uno", "ab cd", "tres"]), 2, 40.0, mono),
            lines(&["uno", "ab…"])
        );
        assert_eq!(
            clip_lines(lines(&["uno", "a", "tres"]), 2, 5.0, mono),
            lines(&["uno", "…"])
        );
    }
}
