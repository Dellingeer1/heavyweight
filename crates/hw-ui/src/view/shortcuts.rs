use hw_core::Rect;
use hw_core::theme::Color;
use hw_render::{FontStyle, Layer};

use super::{Hit, HitBox, c, ca};
use crate::App;
use crate::shortcuts::{ShortcutSection, sections};

const CARD_MAX_W: f32 = 1180.0;
const CARD_MARGIN_X: f32 = 24.0;
const CARD_MARGIN_Y: f32 = 16.0;
const PAD: f32 = 20.0;
const COL_MIN_W: f32 = 250.0;
const KEYS_LABEL_GAP: f32 = 14.0;
const COL_GAP: f32 = 28.0;
const MAX_COLS: usize = 3;
const SECTION_GAP: f32 = 14.0;
const HEADER_GAP: f32 = 14.0;

const CARD_BG: Color = Color::hex(0x111318);
const BACKDROP_BG: Color = Color::hex(0x000000);

pub(crate) fn columns_for(inner_w_pt: f32, needed_col_w_pt: f32) -> usize {
    let col_w = needed_col_w_pt.max(COL_MIN_W);
    (((inner_w_pt + COL_GAP) / (col_w + COL_GAP)).floor() as usize).clamp(1, MAX_COLS)
}

pub(crate) fn distribute(heights: &[f32], cols: usize) -> Vec<Vec<usize>> {
    let cols = cols.max(1);
    let total: f32 = heights.iter().sum();
    let target = total / cols as f32;
    let mut out: Vec<Vec<usize>> = vec![Vec::new()];
    let mut acc = 0.0;
    for (i, h) in heights.iter().enumerate() {
        let last = out.len() == cols;
        let col_empty = out.last().is_none_or(|c| c.is_empty());
        if !last && !col_empty && acc + h / 2.0 > target {
            out.push(Vec::new());
            acc = 0.0;
        }
        if let Some(col) = out.last_mut() {
            col.push(i);
        }
        acc += h;
    }
    out
}

impl App {
    pub(super) fn draw_shortcuts(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>) {
        let Some(scroll) = self.shortcuts.as_ref().map(|p| p.scroll) else {
            return;
        };
        let s = self.scale;
        let (win_w, win_h) = (self.size.0 as f32, self.size.1 as f32);
        let t = self.theme.clone();
        let secs: Vec<ShortcutSection> = sections(&self.keymap);

        l.rect(0.0, 0.0, win_w, win_h, ca(BACKDROP_BG, 0.45));
        hits.push(HitBox {
            rect: Rect::new(0.0, 0.0, win_w, win_h),
            hit: Hit::ShortcutsBackdrop,
            tooltip: None,
        });

        let (hdr_a, hdr_lh, ui_a, ui_lh, sm_a, sm_lh, hint_w) = {
            let ts = self.ts();
            let (ha, hlh) = ts.ui_line(FontStyle::UiBold);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmallBold);
            let hw = ts.measure("esc", FontStyle::UiSmall);
            (ha, hlh, ua, ulh, sa, slh, hw)
        };
        let pad = PAD * s;
        let card_w = ((CARD_MAX_W.min(win_w / s - 2.0 * CARD_MARGIN_X)).max(1.0) * s).round();
        let inner_w = card_w - 2.0 * pad;
        let (max_keys_w, max_label_w) = {
            let ts = self.ts();
            let rows = || secs.iter().flat_map(|x| &x.rows);
            (
                rows()
                    .map(|r| ts.measure(&r.keys, FontStyle::UiBold))
                    .fold(0.0, f32::max),
                rows()
                    .map(|r| ts.measure(&r.label, FontStyle::Ui))
                    .fold(0.0, f32::max),
            )
        };
        let needed_col_w = max_keys_w + KEYS_LABEL_GAP * s + max_label_w;
        let cols = columns_for(inner_w / s, needed_col_w / s);
        let col_gap = COL_GAP * s;
        let col_w = ((inner_w - col_gap * (cols - 1) as f32) / cols as f32).floor();
        let row_h = (ui_lh + 6.0 * s).round();
        let title_h = (sm_lh + 8.0 * s).round();
        let sec_gap = SECTION_GAP * s;
        let heights: Vec<f32> = secs
            .iter()
            .map(|sec| title_h + sec.rows.len() as f32 * row_h + sec_gap)
            .collect();
        let layout = distribute(&heights, cols);
        let content_h = layout
            .iter()
            .map(|col| col.iter().map(|&i| heights[i]).sum::<f32>())
            .fold(0.0, f32::max)
            - sec_gap;
        let header_h = pad + hdr_lh + HEADER_GAP * s;
        let max_card_h = win_h - 2.0 * CARD_MARGIN_Y * s;
        let card_h = (header_h + content_h + pad).min(max_card_h).round();
        let card = Rect::new(
            ((win_w - card_w) / 2.0).round(),
            ((win_h - card_h) / 2.0).round(),
            card_w,
            card_h,
        );
        let view_top = card.y + header_h;
        let view_bottom = card.bottom() - pad;
        let max_scroll = (content_h - (view_bottom - view_top)).max(0.0);
        let scroll = scroll.clamp(0.0, max_scroll);
        if let Some(p) = &mut self.shortcuts {
            p.max_scroll = max_scroll;
            p.scroll = scroll;
        }

        l.bordered(
            card.x,
            card.y,
            card.w,
            card.h,
            12.0 * s,
            c(CARD_BG),
            1.0 * s,
            c(t.border),
        );
        hits.push(HitBox {
            rect: card,
            hit: Hit::ShortcutsCard,
            tooltip: None,
        });

        let hdr_y = card.y + pad;
        let right_hint = if max_scroll > 0.0 {
            "j/k desplazar · esc"
        } else {
            "esc"
        };
        let right_w = if max_scroll > 0.0 {
            self.ts().measure(right_hint, FontStyle::UiSmall)
        } else {
            hint_w
        };
        {
            let ts = self.ts();
            l.text(
                ts,
                "Atajos de teclado",
                card.x + pad,
                (hdr_y + hdr_a).round(),
                FontStyle::UiBold,
                c(t.text_bright),
                (card.w - 2.0 * pad - right_w - 12.0 * s).max(0.0),
            );
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            l.text(
                ts,
                right_hint,
                card.right() - pad - right_w,
                (hdr_y + (hdr_lh - slh) / 2.0 + sa).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                right_w + 1.0,
            );
        }
        let sep = (1.0 * s).max(1.0);
        l.rect(
            card.x + 1.0 * s,
            (view_top - HEADER_GAP * s / 2.0).round(),
            card.w - 2.0 * s,
            sep,
            c(t.border),
        );

        let visible = |y: f32, h: f32| y >= view_top - 0.5 && y + h <= view_bottom + 0.5;
        for (ci, col) in layout.iter().enumerate() {
            let x = card.x + pad + ci as f32 * (col_w + col_gap);
            let keys_w = {
                let ts = self.ts();
                col.iter()
                    .flat_map(|&i| &secs[i].rows)
                    .map(|r| ts.measure(&r.keys, FontStyle::UiBold))
                    .fold(0.0, f32::max)
                    .min(col_w * 0.45)
            };
            let label_x = x + keys_w + KEYS_LABEL_GAP * s;
            let label_w = (x + col_w - label_x).max(0.0);
            let mut y = view_top - scroll;
            for &i in col {
                let sec = &secs[i];
                if visible(y, title_h) {
                    let ts = self.ts();
                    l.text(
                        ts,
                        &sec.title.to_uppercase(),
                        x,
                        (y + sm_a).round(),
                        FontStyle::UiSmallBold,
                        c(t.accent),
                        col_w,
                    );
                }
                y += title_h;
                for row in &sec.rows {
                    if visible(y, row_h) {
                        let base = (y + (row_h - ui_lh) / 2.0 + ui_a).round();
                        let ts = self.ts();
                        l.text(
                            ts,
                            &row.keys,
                            x,
                            base,
                            FontStyle::UiBold,
                            c(t.text_bright),
                            keys_w + 1.0,
                        );
                        let ts = self.ts();
                        l.text(
                            ts,
                            &row.label,
                            label_x,
                            base,
                            FontStyle::Ui,
                            c(t.text),
                            label_w,
                        );
                    }
                    y += row_h;
                }
                y += sec_gap;
            }
        }

        if max_scroll > 0.0 {
            let track_h = view_bottom - view_top;
            let thumb_h = (track_h * track_h / (track_h + max_scroll)).max(24.0 * s);
            let thumb_y = view_top + (track_h - thumb_h) * (scroll / max_scroll);
            let bar_w = 3.0 * s;
            l.rounded(
                card.right() - 8.0 * s - bar_w,
                thumb_y.round(),
                bar_w,
                thumb_h.round(),
                bar_w / 2.0,
                ca(t.text_dim, 0.6),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columnas_segun_el_ancho() {
        assert_eq!(columns_for(200.0, 0.0), 1);
        assert_eq!(columns_for(552.0, 0.0), 2);
        assert_eq!(columns_for(900.0, 0.0), 3);
        assert_eq!(columns_for(5000.0, 0.0), 3);
        assert_eq!(columns_for(900.0, 340.0), 2);
        assert_eq!(columns_for(1140.0, 340.0), 3);
        assert_eq!(columns_for(300.0, 340.0), 1);
    }

    #[test]
    fn reparte_las_secciones_en_orden_y_sin_columnas_vacias() {
        let h = [100.0, 50.0, 50.0, 100.0, 40.0, 60.0];
        for cols in 1..=3 {
            let d = distribute(&h, cols);
            assert!(d.len() <= cols);
            assert!(d.iter().all(|c| !c.is_empty()));
            let flat: Vec<usize> = d.into_iter().flatten().collect();
            assert_eq!(flat, (0..h.len()).collect::<Vec<_>>());
        }
        assert_eq!(distribute(&h, 1).len(), 1);
        assert_eq!(distribute(&h, 2).len(), 2);
    }
}
