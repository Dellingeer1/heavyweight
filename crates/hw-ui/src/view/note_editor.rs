use std::cell::RefCell;

use hw_core::theme::Color;
use hw_core::{NoteSide, Rect};
use hw_render::{FontStyle, Layer};

use super::task_modal::{rows_that_fit, scroll_top};
use super::{Hit, HitBox, c, ca};
use crate::App;

const CARD_MAX_W: f32 = 560.0;
const CARD_MARGIN_X: f32 = 24.0;
const CARD_MARGIN_Y: f32 = 16.0;
const CARD_MIN_TOP: f32 = 8.0;
const PAD: f32 = 20.0;
const FIELD_PAD_X: f32 = 10.0;
const FIELD_PAD_Y: f32 = 8.0;
const QUOTE_PAD_X: f32 = 10.0;
const QUOTE_PAD_Y: f32 = 6.0;
const AREA_MIN_ROWS: usize = 4;
const AREA_MAX_ROWS: usize = 10;
const HEADER_GAP: f32 = 14.0;
const SECTION_GAP: f32 = 12.0;
const FOOTER_GAP: f32 = 10.0;

const CARD_BG: Color = Color::hex(0x111318);
const BACKDROP_BG: Color = Color::hex(0x000000);

const TITLE: &str = "Comentar";
const PLACEHOLDER: &str = "Escribe el comentario para el agente";
const FOOTER_HINT: &str = "↩ guardar · ⇧↩ salto de línea · esc cancelar";

fn anchor_label(path: &str, side: NoteSide, line: u32) -> String {
    match side {
        NoteSide::New => format!("{path}, línea {line}"),
        NoteSide::Old => format!("{path}, línea {line} (versión anterior)"),
    }
}

fn format_quote(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\t' => out.push_str("    "),
            '\n' | '\r' => out.push(' '),
            ch if ch.is_control() => {}
            ch => out.push(ch),
        }
    }
    out
}

impl App {
    pub(super) fn draw_note_editor(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>) {
        let Some(editor) = self.note_editor.as_ref() else {
            return;
        };
        let anchor = anchor_label(&editor.path, editor.side, editor.line);
        let quote_text = format_quote(&editor.quote);
        let has_quote = !quote_text.trim().is_empty();
        let mut area = editor.area.clone();
        let prev_scroll = editor.scroll;

        if let Some(pre) = self.preedit.as_deref() {
            area.insert(pre);
        }

        let s = self.scale.max(1.0);
        let (win_w, win_h) = (self.size.0 as f32, self.size.1 as f32);
        let t = self.theme.clone();

        l.rect(0.0, 0.0, win_w, win_h, ca(BACKDROP_BG, 0.45));
        hits.push(HitBox {
            rect: Rect::new(0.0, 0.0, win_w, win_h),
            hit: Hit::NoteBackdrop,
            tooltip: None,
        });

        let (hdr_a, hdr_lh, ui_a, ui_lh, small_a, small_lh, esc_w, mono_baseline, mono_h) = {
            let ts = self.ts();
            let (ha, hlh) = ts.ui_line(FontStyle::UiBold);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let ew = ts.measure("esc", FontStyle::UiSmall);
            let m = ts.metrics;
            (ha, hlh, ua, ulh, sa, slh, ew, m.baseline, m.height)
        };

        let pad = PAD * s;
        let field_pad_x = FIELD_PAD_X * s;
        let field_pad_y = FIELD_PAD_Y * s;
        let quote_pad_x = QUOTE_PAD_X * s;
        let quote_pad_y = QUOTE_PAD_Y * s;
        let section_gap = SECTION_GAP * s;
        let footer_gap = FOOTER_GAP * s;

        let win_w_pt = win_w / s;
        let card_w = (CARD_MAX_W.min(win_w_pt - 2.0 * CARD_MARGIN_X).max(1.0) * s).round();
        let content_w = (card_w - 2.0 * pad).max(1.0);
        let area_inner_w = (content_w - 2.0 * field_pad_x).max(1.0);

        let (area_rows, cursor_row, cursor_x) = {
            let ts = RefCell::new(self.ts());
            let measure = |text: &str| ts.borrow_mut().measure(text, FontStyle::Ui);
            let rows = area.layout(area_inner_w, measure);
            let (crow, cx) = area.cursor_position(&rows, measure);
            (rows, crow, cx)
        };

        let header_h = pad + hdr_lh + 2.0 * s + small_lh + HEADER_GAP * s;
        let quote_h = (mono_h + 2.0 * quote_pad_y).round();
        let quote_block_h = if has_quote {
            quote_h + section_gap
        } else {
            0.0
        };
        let fixed_h = header_h + quote_block_h + 2.0 * field_pad_y + footer_gap + small_lh + pad;
        let max_h = win_h - 2.0 * CARD_MARGIN_Y * s;
        let visible_rows = area_rows
            .len()
            .clamp(AREA_MIN_ROWS, AREA_MAX_ROWS)
            .min(rows_that_fit(max_h - fixed_h, ui_lh));
        let scroll = scroll_top(area_rows.len(), visible_rows, cursor_row, prev_scroll);
        if let Some(editor) = self.note_editor.as_mut() {
            editor.width = area_inner_w;
            editor.scroll = scroll;
        }
        let area_h = (visible_rows as f32 * ui_lh + 2.0 * field_pad_y).round();
        let card_h = (fixed_h + visible_rows as f32 * ui_lh).round();
        let card_x = ((win_w - card_w) / 2.0).round();
        let card_y = if card_h <= max_h {
            ((win_h - card_h) / 2.0).round()
        } else {
            (CARD_MIN_TOP * s).round()
        };
        let card = Rect::new(card_x, card_y, card_w, card_h);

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
            hit: Hit::NoteCard,
            tooltip: None,
        });

        let hdr_y = card.y + pad;
        let title_max_w = (content_w - esc_w - 12.0 * s).max(0.0);
        {
            let ts = self.ts();
            l.text(
                ts,
                TITLE,
                card.x + pad,
                (hdr_y + hdr_a).round(),
                FontStyle::UiBold,
                c(t.text_bright),
                title_max_w,
            );
            l.text(
                ts,
                "esc",
                (card.right() - pad - esc_w).max(card.x + pad),
                (hdr_y + (hdr_lh - small_lh) / 2.0 + small_a).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                (esc_w + 1.0).min(content_w),
            );
            l.text(
                ts,
                &anchor,
                card.x + pad,
                (hdr_y + hdr_lh + 2.0 * s + small_a).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                content_w,
            );
        }

        let mut y = (card.y + header_h).round();

        if has_quote {
            let quote_r = Rect::new(card.x + pad, y, content_w, quote_h);
            l.rounded(
                quote_r.x,
                quote_r.y,
                quote_r.w,
                quote_r.h,
                7.0 * s,
                c(t.term_bg),
            );
            let quote_inner_w = (quote_r.w - 2.0 * quote_pad_x).max(0.0);
            if quote_inner_w > 0.0 {
                let ts = self.ts();
                l.text(
                    ts,
                    &quote_text,
                    quote_r.x + quote_pad_x,
                    (quote_r.y + (quote_r.h - mono_h) / 2.0 + mono_baseline).round(),
                    FontStyle::Regular,
                    c(t.term_fg),
                    quote_inner_w,
                );
            }
            y = (quote_r.bottom() + section_gap).round();
        }

        let area_r = Rect::new(card.x + pad, y, content_w, area_h);
        l.bordered(
            area_r.x,
            area_r.y,
            area_r.w,
            area_r.h,
            7.0 * s,
            c(t.term_bg),
            1.0 * s,
            c(t.accent),
        );
        {
            let text_x = area_r.x + field_pad_x;
            let text_y = area_r.y + field_pad_y;
            let row_h = ui_lh.round().max(1.0);
            let ts = self.ts();
            if area.text().is_empty() {
                l.text(
                    ts,
                    PLACEHOLDER,
                    text_x,
                    (text_y + ui_a).round(),
                    FontStyle::Ui,
                    c(t.text_dim),
                    area_inner_w,
                );
            } else {
                for (vis_idx, row) in area_rows.iter().skip(scroll).take(visible_rows).enumerate() {
                    let slice = row.slice(area.text());
                    if slice.is_empty() {
                        continue;
                    }
                    let row_y = text_y + vis_idx as f32 * ui_lh;
                    if area.is_all_selected() {
                        let sw = ts.measure(slice, FontStyle::Ui).min(area_inner_w);
                        l.rounded(
                            text_x - 1.0 * s,
                            row_y.round(),
                            sw + 2.0 * s,
                            row_h,
                            3.0 * s,
                            ca(t.accent, 0.28),
                        );
                    }
                    l.text(
                        ts,
                        slice,
                        text_x,
                        (row_y + ui_a).round(),
                        FontStyle::Ui,
                        c(t.text_bright),
                        area_inner_w + 1.0,
                    );
                }
            }
            if cursor_row >= scroll && cursor_row < scroll + visible_rows {
                let caret_y = (text_y + (cursor_row - scroll) as f32 * ui_lh).round();
                let cx = (text_x + cursor_x.min((area_inner_w - 1.0 * s).max(0.0))).round();
                l.rect(cx, caret_y, (1.5 * s).max(1.0), row_h, c(t.accent));
            }
        }

        let footer_y = (area_r.bottom() + footer_gap).round();
        let ts = self.ts();
        l.text(
            ts,
            FOOTER_HINT,
            card.x + pad,
            (footer_y + small_a).round(),
            FontStyle::UiSmall,
            c(t.text_dim),
            content_w,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn etiqueta_de_ancla_distingue_version_nueva_y_anterior() {
        assert_eq!(
            anchor_label("src/main.rs", NoteSide::New, 42),
            "src/main.rs, línea 42"
        );
        assert_eq!(
            anchor_label("crates/hw-ui/src/app.rs", NoteSide::Old, 7),
            "crates/hw-ui/src/app.rs, línea 7 (versión anterior)"
        );
    }

    #[test]
    fn cita_reemplaza_tabs_por_espacios() {
        assert_eq!(format_quote("\tlet x = 1;\t"), "    let x = 1;    ");
        assert_eq!(format_quote("a\nb\rc\x07d"), "a b cd");
    }
}
