use hw_core::Rect;
use hw_render::{FontStyle, Layer};

use super::overlays::slice_around_cursor;
use super::{c, ca};
use crate::App;
use crate::line_edit::LineEdit;

pub(super) struct FieldText<'a> {
    pub line: &'a LineEdit,
    pub preedit: Option<&'a str>,
    pub placeholder: &'a str,
}

impl App {
    pub(super) fn draw_line_field(
        &mut self,
        l: &mut Layer,
        area: Rect,
        field: FieldText<'_>,
    ) -> Option<Rect> {
        if area.w <= 0.0 {
            return None;
        }
        let s = self.scale;
        let t = self.theme.clone();
        let mut composed = field.line.text().to_string();
        let mut caret = field.line.cursor().min(composed.len());
        if let Some(pre) = field.preedit {
            composed.insert_str(caret, pre);
            caret += pre.len();
        }

        let ts = self.ts();
        let (ui_a, ui_lh) = ts.ui_line(FontStyle::Ui);
        let base = (area.y + (area.h - ui_lh) / 2.0 + ui_a).round();
        if composed.is_empty() {
            l.text(
                ts,
                field.placeholder,
                area.x,
                base,
                FontStyle::Ui,
                c(t.text_dim),
                area.w,
            );
        }
        let (vis, caret_x) = slice_around_cursor(ts, &composed, caret, (area.w - 2.0 * s).max(0.0));
        let caret_h = (ui_lh + 4.0 * s).min((area.h - 4.0 * s).max(1.0));
        let caret_y = (area.y + (area.h - caret_h) / 2.0).round();
        if field.line.is_all_selected() && !vis.is_empty() && field.preedit.is_none() {
            let selw = ts.measure(vis, FontStyle::Ui).min(area.w);
            l.rounded(
                area.x - 1.0 * s,
                caret_y,
                selw + 2.0 * s,
                caret_h,
                3.0 * s,
                ca(t.accent, 0.28),
            );
        }
        let mut pen = area.x;
        for ch in vis.chars() {
            let Some(g) = ts.glyph(ch, FontStyle::Ui) else {
                continue;
            };
            if pen + g.advance > area.x + area.w {
                break;
            }
            l.glyph(&g, pen, base, c(t.text_bright));
            pen += g.advance;
        }
        let cx = (area.x + caret_x.min((area.w - 1.0 * s).max(0.0))).round();
        let caret_rect = Rect::new(cx, caret_y, (1.5 * s).max(1.0), caret_h);
        l.rect(
            caret_rect.x,
            caret_rect.y,
            caret_rect.w,
            caret_rect.h,
            c(t.accent),
        );
        Some(caret_rect)
    }
}
