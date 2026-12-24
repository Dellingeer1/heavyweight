//! Elementos sobre la escena: toast, tooltips y texto en composición (IME).

use hw_core::theme::Color;
use hw_core::{PaneId, Rect};
use hw_render::{FontStyle, Layer};

use super::{TITLE_H, c, ca};
use crate::App;

fn toast_height(line_h: f32, scale: f32) -> f32 {
    line_h + 16.0 * scale
}

pub(super) fn toast_reserve(line_h: f32, scale: f32) -> f32 {
    toast_height(line_h, scale) + 18.0 * scale
}

impl App {
    pub(super) fn draw_toast(
        &mut self,
        l: &mut Layer,
        main: Rect,
        msg: &str,
        accent: Option<Color>,
    ) {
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
        let h = toast_height(lh, s);
        let x = main.x + (main.w - w) / 2.0;
        let y = main.bottom() - toast_reserve(lh, s);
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
    pub(super) fn draw_tooltip(&mut self, l: &mut Layer, anchor: Rect, tip: &str, below: bool) {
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

    pub(super) fn draw_preedit(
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
pub(super) fn slice_around_cursor<'a>(
    ts: &mut hw_render::TextSystem,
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
