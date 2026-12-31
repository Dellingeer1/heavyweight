use hw_core::Rect;
use hw_core::theme::Color;
use hw_render::{FontStyle, Layer, Rgba, TextSystem};

use super::overlays::slice_around_cursor;
use super::{Hit, HitBox, c, ca};
use crate::App;
use crate::palette::entry_highlights;
use crate::picker::{MAX_ROWS, Picker, PickerContent, VISIBLE_ROWS};

const CARD_MAX_W: f32 = 640.0;
const CARD_MARGIN_X: f32 = 24.0;
const CARD_TOP_RATIO: f32 = 0.12;
const CARD_MIN_TOP: f32 = 40.0;
const CARD_BOTTOM_MARGIN: f32 = 16.0;
const CARD_PAD_X: f32 = 16.0;
const ROW_INSET_X: f32 = 8.0;
const FIELD_PAD_Y: f32 = 22.0;
const ROW_PAD_Y: f32 = 12.0;
const LIST_PAD_Y: f32 = 6.0;
const FOOTER_PAD_Y: f32 = 16.0;
const DETAIL_GAP: f32 = 10.0;
const DETAIL_MIN_W: f32 = 24.0;
const KEYS_GAP: f32 = 10.0;
const FOOTER_GAP: f32 = 12.0;

const CARD_BG: Color = Color::hex(0x111318);
const BACKDROP_BG: Color = Color::hex(0x000000);

const PLACEHOLDER: &str = "Buscar una acción, una tarea o un proyecto";
const EMPTY_TEXT: &str = "Sin resultados";
const FOOTER_HINT: &str = "↑↓ elegir · ↩ ejecutar · esc cerrar";

pub(super) struct CardLayout {
    pub card: Rect,
    pub field: Rect,
    pub list_top: f32,
    pub row_h: f32,
    pub visible: usize,
    pub footer_top: f32,
}

fn card_layout(
    win_w: f32,
    win_h: f32,
    scale: f32,
    ui_lh: f32,
    small_lh: f32,
    rows: usize,
) -> CardLayout {
    let safe_w = win_w.max(0.0);
    let safe_h = win_h.max(0.0);
    let card_w = (CARD_MAX_W * scale)
        .min((safe_w - 2.0 * CARD_MARGIN_X * scale).max(0.0))
        .round();
    let card_x = ((safe_w - card_w) / 2.0).round();
    let card_y = (safe_h * CARD_TOP_RATIO).max(CARD_MIN_TOP * scale).round();

    let field_h = (ui_lh + FIELD_PAD_Y * scale).round().max(0.0);
    let row_h = (ui_lh + ROW_PAD_Y * scale).round().max(0.0);
    let list_pad = (LIST_PAD_Y * scale).round().max(0.0);
    let footer_h = (small_lh + FOOTER_PAD_Y * scale).round().max(0.0);
    let bottom_margin = (CARD_BOTTOM_MARGIN * scale).round().max(0.0);

    let desired = rows.clamp(1, VISIBLE_ROWS);
    let chrome_h = field_h + 2.0 * list_pad + footer_h;
    let avail_rows_h = (safe_h - card_y - bottom_margin - chrome_h).max(0.0);
    let max_fit = if row_h > 0.0 {
        (avail_rows_h / row_h).floor() as usize
    } else {
        VISIBLE_ROWS
    };
    let visible = desired.min(max_fit).max(1);

    let field = Rect::new(card_x, card_y, card_w, field_h);
    let list_top = card_y + field_h + list_pad;
    let footer_top = list_top + visible as f32 * row_h + list_pad;
    let card_h = (footer_top + footer_h - card_y).max(0.0);
    let card = Rect::new(card_x, card_y, card_w, card_h);

    CardLayout {
        card,
        field,
        list_top,
        row_h,
        visible,
        footer_top,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_marked(
    l: &mut Layer,
    ts: &mut TextSystem,
    text: &str,
    marks: &[usize],
    x: f32,
    baseline: f32,
    style: FontStyle,
    normal: Rgba,
    marked: Rgba,
    max_w: f32,
) -> f32 {
    let ellipsis_w = ts.measure("…", style);
    if max_w < ellipsis_w || text.is_empty() {
        return 0.0;
    }

    let total = ts.measure(text, style);
    let mut pen = x;
    let mut mark_idx = 0;

    if total > max_w {
        let budget = (max_w - ellipsis_w).max(0.0);
        let mut used = 0.0;
        let mut cut = 0;
        for (byte_idx, ch) in text.char_indices() {
            let Some(g) = ts.glyph(ch, style) else {
                continue;
            };
            if used + g.advance > budget {
                break;
            }
            used += g.advance;
            cut = byte_idx + ch.len_utf8();
        }
        for (idx, ch) in text[..cut].trim_end().chars().enumerate() {
            while marks.get(mark_idx).is_some_and(|&m| m < idx) {
                mark_idx += 1;
            }
            let color = if marks.get(mark_idx) == Some(&idx) {
                mark_idx += 1;
                marked
            } else {
                normal
            };
            if let Some(g) = ts.glyph(ch, style) {
                l.glyph(&g, pen, baseline, color);
                pen += g.advance;
            }
        }
        if let Some(e) = ts.glyph('…', style) {
            l.glyph(&e, pen, baseline, normal);
            pen += e.advance;
        }
        return pen - x;
    }

    for (idx, ch) in text.chars().enumerate() {
        while marks.get(mark_idx).is_some_and(|&m| m < idx) {
            mark_idx += 1;
        }
        let color = if marks.get(mark_idx) == Some(&idx) {
            mark_idx += 1;
            marked
        } else {
            normal
        };
        if let Some(g) = ts.glyph(ch, style) {
            l.glyph(&g, pen, baseline, color);
            pen += g.advance;
        }
    }
    pen - x
}

fn count_text(total: usize, one: &str, many: &str) -> String {
    if total == 1 {
        format!("1 {one}")
    } else if total > MAX_ROWS {
        format!("{MAX_ROWS} de {total} {many}")
    } else {
        format!("{total} {many}")
    }
}

impl App {
    pub(super) fn draw_picker(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>) {
        let Some(mut picker) = self.picker.take() else {
            return;
        };
        self.draw_picker_card(l, hits, &mut picker);
        self.picker = Some(picker);
    }

    fn draw_picker_card(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, picker: &mut Picker) {
        let s = self.scale;
        let (win_w, win_h) = (self.size.0 as f32, self.size.1 as f32);
        let t = self.theme.clone();

        l.rect(0.0, 0.0, win_w, win_h, ca(BACKDROP_BG, 0.45));
        hits.push(HitBox {
            rect: Rect::new(0.0, 0.0, win_w, win_h),
            hit: Hit::PickerBackdrop,
            tooltip: None,
        });

        let (ui_a, ui_lh, sm_a, sm_lh) = {
            let ts = self.ts();
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            (ua, ulh, sa, slh)
        };

        let layout = card_layout(win_w, win_h, s, ui_lh, sm_lh, picker.list.rows.len());
        picker.list.set_visible(layout.visible);

        l.bordered(
            layout.card.x,
            layout.card.y,
            layout.card.w,
            layout.card.h,
            12.0 * s,
            c(CARD_BG),
            1.0 * s,
            c(t.border),
        );
        hits.push(HitBox {
            rect: layout.card,
            hit: Hit::PickerCard,
            tooltip: None,
        });

        let pad_x = CARD_PAD_X * s;
        let fx = layout.field.x + pad_x;
        let field_w = (layout.field.w - 2.0 * pad_x).max(0.0);
        let field_base = (layout.field.y + (layout.field.h - ui_lh) / 2.0 + ui_a).round();

        let preedit = self.preedit.clone();
        let mut composed = picker.list.line.text().to_string();
        let mut caret = picker.list.line.cursor().min(composed.len());
        if let Some(pre) = &preedit {
            composed.insert_str(caret, pre);
            caret += pre.len();
        }
        if field_w > 0.0 {
            let ts = self.ts();
            if composed.is_empty() {
                l.text(
                    ts,
                    PLACEHOLDER,
                    fx,
                    field_base,
                    FontStyle::Ui,
                    c(t.text_dim),
                    field_w,
                );
            }
            let (vis, caret_x) =
                slice_around_cursor(ts, &composed, caret, (field_w - 2.0 * s).max(0.0));
            let caret_h = (ui_lh + 4.0 * s).min((layout.field.h - 4.0 * s).max(1.0));
            let caret_y = (layout.field.y + (layout.field.h - caret_h) / 2.0).round();
            if picker.list.line.is_all_selected() && !vis.is_empty() && preedit.is_none() {
                let selw = ts.measure(vis, FontStyle::Ui).min(field_w);
                l.rounded(
                    fx - 1.0 * s,
                    caret_y,
                    selw + 2.0 * s,
                    caret_h,
                    3.0 * s,
                    ca(t.accent, 0.28),
                );
            }
            let mut pen = fx;
            for ch in vis.chars() {
                let Some(g) = ts.glyph(ch, FontStyle::Ui) else {
                    continue;
                };
                if pen + g.advance > fx + field_w {
                    break;
                }
                l.glyph(&g, pen, field_base, c(t.text_bright));
                pen += g.advance;
            }
            let cx = (fx + caret_x.min((field_w - 1.0 * s).max(0.0))).round();
            let caret_rect = Rect::new(cx, caret_y, (1.5 * s).max(1.0), caret_h);
            l.rect(
                caret_rect.x,
                caret_rect.y,
                caret_rect.w,
                caret_rect.h,
                c(t.accent),
            );
            picker.caret = Some(caret_rect);
        } else {
            picker.caret = None;
        }

        let sep_h = (1.0 * s).max(1.0);
        l.rect(
            layout.card.x + 1.0 * s,
            layout.field.bottom().round(),
            (layout.card.w - 2.0 * s).max(0.0),
            sep_h,
            c(t.border),
        );

        let left = layout.card.x + pad_x;
        let right = layout.card.right() - pad_x;
        let window = picker.list.window();
        if window.is_empty() {
            if right > left {
                let base = (layout.list_top + (layout.row_h - ui_lh) / 2.0 + ui_a).round();
                let ts = self.ts();
                l.text(
                    ts,
                    EMPTY_TEXT,
                    left,
                    base,
                    FontStyle::Ui,
                    c(t.text_dim),
                    right - left,
                );
            }
        } else {
            let row_inset = ROW_INSET_X * s;
            let row_w = (layout.card.w - 2.0 * row_inset).max(0.0);
            for (vis_idx, row_idx) in window.enumerate() {
                let ry = (layout.list_top + vis_idx as f32 * layout.row_h).round();
                let row_rect = Rect::new(layout.card.x + row_inset, ry, row_w, layout.row_h);
                let selected = row_idx == picker.list.selected;
                let hovered = self.hovered(row_rect);
                if selected {
                    l.rounded(
                        row_rect.x,
                        row_rect.y,
                        row_rect.w,
                        row_rect.h,
                        6.0 * s,
                        c(t.active_bg),
                    );
                } else if hovered {
                    l.rounded(
                        row_rect.x,
                        row_rect.y,
                        row_rect.w,
                        row_rect.h,
                        6.0 * s,
                        c(t.hover_bg),
                    );
                }
                hits.push(HitBox {
                    rect: row_rect,
                    hit: Hit::PickerRow(row_idx),
                    tooltip: None,
                });

                if right <= left {
                    continue;
                }
                let item_idx = picker.list.rows[row_idx] as usize;
                let PickerContent::Palette(entries) = &picker.content;
                let Some(entry) = entries.get(item_idx) else {
                    continue;
                };
                let (label_marks, detail_marks) = entry_highlights(&picker.list.query, entry);
                let ui_base = (row_rect.y + (row_rect.h - ui_lh) / 2.0 + ui_a).round();
                let sm_base = (row_rect.y + (row_rect.h - sm_lh) / 2.0 + sm_a).round();
                let ts = self.ts();

                let right_limit = if !entry.keys.is_empty() {
                    let keys_w = ts.measure(&entry.keys, FontStyle::UiSmall);
                    let keys_avail = (right - left).max(0.0);
                    let keys_x = (right - keys_w).max(left).round();
                    l.text(
                        ts,
                        &entry.keys,
                        keys_x,
                        sm_base,
                        FontStyle::UiSmall,
                        c(t.text_dim),
                        keys_avail.min(keys_w + 1.0),
                    );
                    (keys_x - KEYS_GAP * s).max(left)
                } else {
                    right
                };

                let label_color = c(if selected { t.text_bright } else { t.text });
                let label_max_w = (right_limit - left).max(0.0);
                let drawn_label_w = draw_marked(
                    l,
                    ts,
                    &entry.label,
                    &label_marks,
                    left,
                    ui_base,
                    FontStyle::Ui,
                    label_color,
                    c(t.accent),
                    label_max_w,
                );

                if !entry.detail.is_empty() {
                    let detail_x = left + drawn_label_w + DETAIL_GAP * s;
                    let detail_max_w = right_limit - detail_x;
                    if detail_max_w >= DETAIL_MIN_W * s {
                        draw_marked(
                            l,
                            ts,
                            &entry.detail,
                            &detail_marks,
                            detail_x,
                            sm_base,
                            FontStyle::UiSmall,
                            c(t.text_dim),
                            c(t.accent),
                            detail_max_w,
                        );
                    }
                }
            }
        }

        let total_rows = picker.list.rows.len();
        if total_rows > layout.visible {
            let track_top = layout.list_top;
            let track_h = layout.visible as f32 * layout.row_h;
            let max_top = (total_rows - layout.visible) as f32;
            let thumb_h = (track_h * layout.visible as f32 / total_rows as f32)
                .clamp((24.0 * s).min(track_h), track_h);
            let thumb_y = track_top + (track_h - thumb_h) * (picker.list.top as f32 / max_top);
            let bar_w = 3.0 * s;
            l.rounded(
                layout.card.right() - 4.0 * s - bar_w,
                thumb_y.round(),
                bar_w,
                thumb_h.round(),
                bar_w / 2.0,
                ca(t.text_dim, 0.6),
            );
        }

        if right > left {
            let footer_h = (layout.card.bottom() - layout.footer_top).max(0.0);
            let footer_base = (layout.footer_top + (footer_h - sm_lh) / 2.0 + sm_a).round();
            let count = count_text(picker.list.total, "resultado", "resultados");
            let avail = right - left;
            let ts = self.ts();
            let count_w = ts.measure(&count, FontStyle::UiSmall);
            let hint_w = ts.measure(FOOTER_HINT, FontStyle::UiSmall);
            let count_x = (right - count_w).max(left).round();
            l.text(
                ts,
                &count,
                count_x,
                footer_base,
                FontStyle::UiSmall,
                c(t.text_dim),
                avail.min(count_w + 1.0),
            );
            if hint_w + FOOTER_GAP * s + count_w <= avail {
                l.text(
                    ts,
                    FOOTER_HINT,
                    left,
                    footer_base,
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    hint_w + 1.0,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_en_ventana_normal() {
        let l = card_layout(2000.0, 1400.0, 2.0, 32.0, 26.0, 20);
        assert_eq!(l.card.w, 1280.0);
        assert_eq!(l.card.x, 360.0);
        assert_eq!(l.card.y, 168.0);
        assert_eq!(l.field, Rect::new(360.0, 168.0, 1280.0, 76.0));
        assert_eq!(l.row_h, 56.0);
        assert_eq!(l.visible, VISIBLE_ROWS);
        assert_eq!(l.list_top, 168.0 + 76.0 + 12.0);
        assert_eq!(l.footer_top, l.list_top + 12.0 * 56.0 + 12.0);
        assert_eq!(l.card.bottom(), l.footer_top + 26.0 + 32.0);

        let pocas = card_layout(2000.0, 1400.0, 2.0, 32.0, 26.0, 5);
        assert_eq!(pocas.visible, 5);

        let vacia = card_layout(2000.0, 1400.0, 2.0, 32.0, 26.0, 0);
        assert_eq!(vacia.visible, 1);
    }

    #[test]
    fn layout_en_ventana_angosta() {
        let angosta = card_layout(800.0, 1200.0, 2.0, 32.0, 26.0, 6);
        assert_eq!(angosta.card.w, 704.0);
        assert_eq!(angosta.card.x, 48.0);
        assert_eq!(angosta.field.w, 704.0);

        let diminuta = card_layout(40.0, 1200.0, 2.0, 32.0, 26.0, 6);
        assert_eq!(diminuta.card.w, 0.0);
        assert_eq!(diminuta.field.w, 0.0);
        assert!(diminuta.card.h >= 0.0);
        assert!(diminuta.field.h >= 0.0);
    }

    #[test]
    fn layout_en_ventana_baja() {
        let baja = card_layout(1200.0, 300.0, 1.0, 16.0, 13.0, 12);
        assert_eq!(baja.card.y, 40.0);
        assert!(baja.visible < VISIBLE_ROWS);
        assert!(baja.visible >= 1);
        assert!(baja.card.bottom() <= 300.0 - 16.0);

        let minima = card_layout(1200.0, 80.0, 1.0, 16.0, 13.0, 12);
        assert_eq!(minima.card.y, 40.0);
        assert_eq!(minima.visible, 1);
        assert!(minima.card.w >= 0.0);
        assert!(minima.card.h >= 0.0);
        assert!(minima.field.w >= 0.0);
        assert!(minima.field.h >= 0.0);
    }

    #[test]
    fn borde_superior_igual_con_una_y_doce_filas() {
        let una = card_layout(1400.0, 1400.0, 2.0, 32.0, 26.0, 1);
        let doce = card_layout(1400.0, 1400.0, 2.0, 32.0, 26.0, 12);
        assert_eq!(una.card.y, doce.card.y);
        assert_eq!(una.field.y, doce.field.y);
        assert_eq!(una.visible, 1);
        assert_eq!(doce.visible, 12);
    }

    #[test]
    fn texto_de_conteo() {
        assert_eq!(count_text(0, "resultado", "resultados"), "0 resultados");
        assert_eq!(count_text(1, "resultado", "resultados"), "1 resultado");
        assert_eq!(count_text(48, "resultado", "resultados"), "48 resultados");
        assert_eq!(
            count_text(MAX_ROWS, "resultado", "resultados"),
            format!("{MAX_ROWS} resultados")
        );
        assert_eq!(
            count_text(1240, "resultado", "resultados"),
            "200 de 1240 resultados"
        );
    }
}
