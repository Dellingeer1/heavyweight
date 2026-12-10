use hw_core::Rect;
use hw_core::theme::Color;
use hw_render::{FontStyle, Layer, Rgba};

use super::{Hit, HitBox, TITLE_H, c, ca};
use crate::App;

const PILL_BG: Color = Color::hex(0x111318);
const HINT_BG: Color = Color::hex(0xf5d06f);
const HINT_FG: Color = Color::hex(0x1b1d23);
const TITLE_FREE_W: f32 = 214.0;

impl App {
    pub(super) fn draw_nav_pill(&mut self, l: &mut Layer) {
        let Some(nav) = self.nav.clone() else {
            return;
        };
        let s = self.scale;
        let t = self.theme.clone();
        let mut parts: Vec<(String, FontStyle, Rgba)> = Vec::new();
        if let Some(h) = &nav.hints {
            parts.push(("HINTS".into(), FontStyle::UiSmallBold, c(t.accent)));
            if h.typed.is_empty() {
                parts.push((
                    "  escribe la etiqueta · Esc volver".into(),
                    FontStyle::UiSmall,
                    c(t.text_dim),
                ));
            } else {
                parts.push(("  ".into(), FontStyle::UiSmall, c(t.text_dim)));
                parts.push((h.typed.clone(), FontStyle::UiSmallBold, c(t.text_bright)));
                parts.push(("  · ⌫ borrar".into(), FontStyle::UiSmall, c(t.text_dim)));
            }
        } else {
            parts.push(("NAVEGACIÓN".into(), FontStyle::UiSmallBold, c(t.accent)));
            if nav.pending_g {
                parts.push(("  g…".into(), FontStyle::UiSmallBold, c(t.text_bright)));
            } else {
                parts.push((
                    "  ? atajos · Esc salir".into(),
                    FontStyle::UiSmall,
                    c(t.text_dim),
                ));
            }
        }
        let pad = 10.0 * s;
        let avail = TITLE_FREE_W * s - 2.0 * pad;
        let (widths, ascent, line_h) = {
            let ts = self.ts();
            let widths: Vec<f32> = parts.iter().map(|(p, st, _)| ts.measure(p, *st)).collect();
            let (a, lh) = ts.ui_line(FontStyle::UiSmallBold);
            (widths, a, lh)
        };
        let mut total: f32 = widths.iter().sum();
        if total > avail {
            parts.truncate(1);
            total = widths[0];
        }
        let h = (line_h + 8.0 * s).round();
        let w = (total + 2.0 * pad).round();
        let x = (self.size.0 as f32 - GAP_RIGHT * s - w).round();
        let y = ((TITLE_H * s - h) / 2.0).round();
        l.bordered(x, y, w, h, h / 2.0, c(PILL_BG), 1.0 * s, ca(t.accent, 0.7));
        let baseline = (y + (h - line_h) / 2.0 + ascent).round();
        let mut px = x + pad;
        for (text, style, color) in &parts {
            let ts = self.ts();
            px += l.text(ts, text, px, baseline, *style, *color, w);
        }
    }

    pub(super) fn draw_hints(&mut self, l: &mut Layer, hits: &[HitBox]) {
        let Some(hints) = self.nav.as_ref().and_then(|n| n.hints.clone()) else {
            return;
        };
        let s = self.scale;
        let rail = self.sidebar_is_rail();
        let (ascent, line_h) = self.ts().ui_line(FontStyle::UiSmallBold);
        let h = (line_h + 4.0 * s).round();
        for (label, hit) in &hints.targets {
            if !label.starts_with(&hints.typed) {
                continue;
            }
            let Some(r) = hits
                .iter()
                .rev()
                .find(|hb| &hb.hit == hit)
                .map(|hb| hb.rect)
            else {
                continue;
            };
            let (typed, rest) = label.split_at(hints.typed.len());
            let (tw, rw) = {
                let ts = self.ts();
                (
                    ts.measure(typed, FontStyle::UiSmallBold),
                    ts.measure(rest, FontStyle::UiSmallBold),
                )
            };
            let w = (tw + rw + 10.0 * s).round().max(h);
            let (x, y) = hint_origin(hit, r, w, h, s, rail);
            l.bordered(x, y, w, h, 4.0 * s, c(HINT_BG), 1.0 * s, ca(HINT_FG, 0.55));
            let baseline = (y + (h - line_h) / 2.0 + ascent).round();
            let tx = x + (w - tw - rw) / 2.0;
            let ts = self.ts();
            l.text(
                ts,
                typed,
                tx,
                baseline,
                FontStyle::UiSmallBold,
                ca(HINT_FG, 0.4),
                w,
            );
            let ts = self.ts();
            l.text(
                ts,
                rest,
                tx + tw,
                baseline,
                FontStyle::UiSmallBold,
                c(HINT_FG),
                w,
            );
        }
    }
}

const GAP_RIGHT: f32 = 10.0;

fn hint_origin(hit: &Hit, r: Rect, w: f32, h: f32, s: f32, rail: bool) -> (f32, f32) {
    let centered_y = (r.y + (r.h - h) / 2.0).round();
    match hit {
        Hit::Pane(_) => (
            (r.x + (r.w - w) / 2.0).round(),
            (r.y + (r.h - h) / 2.0).round(),
        ),
        Hit::Workspace(_) | Hit::Agent(_) if rail => {
            ((r.x - 4.0 * s).round(), (r.y - 4.0 * s).round())
        }
        _ => ((r.x + 4.0 * s).round(), centered_y),
    }
}
