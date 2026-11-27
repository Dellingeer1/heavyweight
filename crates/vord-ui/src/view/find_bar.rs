//! Dibujo de la barra de búsqueda (⌘F) y del resaltado de coincidencias.
//!
//! La barra es un overlay arriba a la derecha del pane: no reserva filas (eso
//! cambiaría el tamaño del PTY). El caret es fijo, sin parpadeo ni timers.

use vord_core::{PaneId, Rect};
use vord_render::{FontStyle, Layer};

use super::overlays::slice_around_cursor;
use super::{HitBox, c, ca};
use crate::App;
use crate::find::Span;
use crate::find_bar::{FindState, status_text};
use crate::view::Hit;

/// Ancho de la barra en puntos (menos si el pane es angosto).
const BAR_W: f32 = 320.0;
/// Separación de la barra con los bordes de la isla, en puntos.
const BAR_MARGIN_X: f32 = 10.0;
const BAR_MARGIN_Y: f32 = 8.0;

/// Rect de la barra dentro de la isla de un pane, para una línea de texto de
/// la UI de alto `line_h` (px).
pub(crate) fn bar_rect(island: Rect, scale: f32, line_h: f32) -> Rect {
    let w = (BAR_W * scale)
        .min(island.w - 2.0 * BAR_MARGIN_X * scale)
        .max(1.0);
    let h = line_h + 12.0 * scale;
    Rect::new(
        (island.right() - w - BAR_MARGIN_X * scale).round(),
        (island.y + BAR_MARGIN_Y * scale).round(),
        w.round(),
        h.round(),
    )
}

/// Celdas que tapa la barra: las primeras `rows` filas de la pantalla, desde
/// la columna `col` (para `find::reveal_offset`).
pub(crate) fn covered_cells(bar: Rect, content: Rect, cw: f32, ch: f32) -> (usize, usize) {
    let rows = ((bar.bottom() - content.y) / ch).ceil().max(0.0) as usize;
    let col = ((bar.x - content.x) / cw).floor().max(0.0) as usize;
    (rows, col)
}

/// Rects (x, y, w, h) de un tramo resaltado, en px.
fn span_rect(sp: &Span, ox: f32, oy: f32, cw: f32, ch: f32) -> (f32, f32, f32, f32) {
    (
        ox + sp.c0 as f32 * cw,
        oy + sp.row as f32 * ch,
        (sp.c1 + 1 - sp.c0) as f32 * cw,
        ch,
    )
}

impl App {
    fn find_line_h(&self) -> f32 {
        self.renderer
            .as_ref()
            .map_or(16.0 * self.scale, |r| r.text.ui_line(FontStyle::Ui).1)
    }

    /// Filas y columna que tapa la barra en el pane, si está visible.
    pub(crate) fn find_bar_cells(&self, pane: PaneId) -> Option<(usize, usize)> {
        let (_, island) = self.visible_panes().into_iter().find(|(p, _)| *p == pane)?;
        let content = self.content_rect(island);
        let bar = bar_rect(island, self.scale, self.find_line_h());
        let (cw, ch) = self.cell_metrics();
        Some(covered_cells(bar, content, cw, ch))
    }

    /// Resaltado de las coincidencias visibles del pane, encima del fondo de
    /// las celdas y debajo del texto (los rects de una capa van antes que sus
    /// glifos). No toca el caché por fila.
    pub(super) fn draw_find_spans(&self, l: &mut Layer, pane: PaneId, ox: f32, oy: f32) {
        let Some(bar) = self.find.as_ref().filter(|b| b.pane == pane) else {
            return;
        };
        let (cw, ch) = self.cell_metrics();
        let t = &self.theme;
        let s = self.scale;
        for sp in &bar.spans {
            let (x, y, w, h) = span_rect(sp, ox, oy, cw, ch);
            if sp.current {
                l.bordered(
                    x,
                    y,
                    w,
                    h,
                    2.0 * s,
                    c(t.search_focus),
                    (1.0 * s).max(1.0),
                    c(t.search_focus_border),
                );
            } else {
                l.rect(x, y, w, h, c(t.search_match));
            }
        }
    }

    /// Barra de búsqueda sobre la isla `island` del pane enfocado.
    pub(super) fn draw_find_bar(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, island: Rect) {
        let Some(bar) = &self.find else {
            return;
        };
        let text = bar.line.text().to_string();
        let cursor = bar.line.cursor();
        let all_selected = bar.line.is_all_selected();
        let regex = bar.regex;
        let state = bar.state;
        let status = status_text(bar.state, bar.index, bar.total, bar.exact);
        // El preedit es de la barra salvo que haya un renombre de tab abierto.
        let preedit = self.preedit.clone().filter(|_| self.tab_edit.is_none());

        let s = self.scale;
        let t = self.theme.clone();
        let r = bar_rect(island, s, self.find_line_h());
        l.bordered(
            r.x,
            r.y,
            r.w,
            r.h,
            7.0 * s,
            c(t.sidebar_bg),
            1.0 * s,
            ca(t.accent, 0.55),
        );
        hits.push(HitBox {
            rect: r,
            hit: Hit::FindBar,
            tooltip: None,
        });

        // Botón ".*" a la derecha.
        let bw = 26.0 * s;
        let btn = Rect::new(r.right() - bw - 4.0 * s, r.y + 4.0 * s, bw, r.h - 8.0 * s);
        if regex {
            l.rounded(btn.x, btn.y, btn.w, btn.h, 4.0 * s, ca(t.accent, 0.3));
        } else if self.hovered(btn) {
            l.rounded(btn.x, btn.y, btn.w, btn.h, 4.0 * s, c(t.hover_bg));
        }
        let ts = self.ts();
        let (a, lh) = ts.ui_line(FontStyle::Ui);
        let baseline = (r.y + (r.h - lh) / 2.0 + a).round();
        let dw = ts.measure(".*", FontStyle::Ui);
        l.text(
            ts,
            ".*",
            btn.x + (btn.w - dw) / 2.0,
            baseline,
            FontStyle::Ui,
            c(if regex { t.accent } else { t.text_dim }),
            btn.w,
        );
        hits.push(HitBox {
            rect: btn,
            hit: Hit::FindRegex,
            tooltip: Some(if regex {
                "Expresión regular: sí (⌥⌘R)".into()
            } else {
                "Expresión regular: no (⌥⌘R)".into()
            }),
        });

        // Estado ("3/17", "Sin resultados"…) a la izquierda del botón.
        let ts = self.ts();
        let sw = ts.measure(&status, FontStyle::Ui);
        let status_x = btn.x - 8.0 * s - sw;
        if !status.is_empty() {
            let color = match state {
                FindState::Invalid | FindState::TooComplex => t.ansi[1],
                FindState::Ok => t.text,
                _ => t.text_dim,
            };
            l.text(
                ts,
                &status,
                status_x,
                baseline,
                FontStyle::Ui,
                c(color),
                sw + 1.0,
            );
        }

        // Campo de texto.
        let fx = r.x + 10.0 * s;
        let field_w = (status_x - 8.0 * s - fx).max(20.0 * s);
        let mut composed = text.clone();
        let mut caret = cursor.min(composed.len());
        if let Some(pre) = &preedit {
            composed.insert_str(caret, pre);
            caret += pre.len();
        }
        let ts = self.ts();
        if composed.is_empty() {
            l.text(
                ts,
                "Buscar",
                fx,
                baseline,
                FontStyle::Ui,
                c(t.text_dim),
                field_w,
            );
        }
        let (vis, caret_x) = slice_around_cursor(ts, &composed, caret, field_w - 2.0 * s);
        if all_selected && !vis.is_empty() && preedit.is_none() {
            let selw = ts.measure(vis, FontStyle::Ui).min(field_w);
            l.rounded(
                fx - 1.0 * s,
                r.y + 5.0 * s,
                selw + 2.0 * s,
                r.h - 10.0 * s,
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
            l.glyph(&g, pen, baseline, c(t.text_bright));
            pen += g.advance;
        }
        let cx = (fx + caret_x.min(field_w - 1.0 * s)).round();
        let caret_rect = Rect::new(cx, r.y + 5.0 * s, (1.5 * s).max(1.0), r.h - 10.0 * s);
        l.rect(
            caret_rect.x,
            caret_rect.y,
            caret_rect.w,
            caret_rect.h,
            c(t.accent),
        );
        if let Some(bar) = &mut self.find {
            bar.caret = Some(caret_rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_sits_top_right_and_shrinks() {
        let island = Rect::new(100.0, 50.0, 1000.0, 600.0);
        let r = bar_rect(island, 2.0, 32.0);
        assert_eq!(r.w, 640.0);
        assert_eq!(r.right(), island.right() - 20.0);
        assert_eq!(r.y, 66.0);
        assert_eq!(r.h, 56.0);
        let narrow = Rect::new(0.0, 0.0, 300.0, 400.0);
        let r = bar_rect(narrow, 2.0, 32.0);
        assert_eq!(r.w, 260.0);
        assert_eq!(r.x, 20.0);
    }

    #[test]
    fn covered_cells_counts_rows_and_column() {
        let content = Rect::new(120.0, 62.0, 960.0, 576.0);
        // Barra de 66 a 122 px con celdas de 16 × 32: tapa las filas 0 y 1
        // (hasta 126 px) desde la columna 25 (x = 520).
        let bar = Rect::new(520.0, 66.0, 640.0, 56.0);
        assert_eq!(covered_cells(bar, content, 16.0, 32.0), (2, 25));
        // Una barra por encima del contenido no tapa nada.
        let above = Rect::new(520.0, 0.0, 640.0, 40.0);
        assert_eq!(covered_cells(above, content, 16.0, 32.0).0, 0);
    }

    #[test]
    fn span_rect_covers_inclusive_columns() {
        let sp = Span {
            row: 3,
            c0: 2,
            c1: 7,
            current: false,
        };
        assert_eq!(
            span_rect(&sp, 10.0, 20.0, 8.0, 16.0),
            (26.0, 68.0, 48.0, 16.0)
        );
    }
}
