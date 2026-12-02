//! Dibujo del modal de configuración (⌘,): fondo traslúcido, tarjeta centrada,
//! interruptores booleanos y botón para abrir `config.toml`.

use hw_core::Rect;
use hw_core::theme::Color;
use hw_render::{FontStyle, Layer};

use super::{Hit, HitBox, c, ca};
use crate::App;
use crate::settings::{FOCUS_OPEN_CONFIG, TOGGLES};

const CARD_MAX_W: f32 = 460.0;
const CARD_MARGIN_X: f32 = 24.0;
const CARD_MARGIN_Y: f32 = 16.0;
const CARD_MIN_TOP: f32 = 8.0;
const PAD: f32 = 20.0;
const ROW_INSET: f32 = 12.0;
const ROW_INNER_PAD: f32 = 8.0;
const ROW_H_NORMAL: f32 = 46.0;
const ROW_H_COMPACT: f32 = 30.0;
const ROW_GAP: f32 = 2.0;
const HEADER_GAP: f32 = 12.0;
const FOOTER_GAP_TOP: f32 = 10.0;
const FOOTER_PAD_TOP: f32 = 12.0;
const FOOTER_PAD_BOTTOM: f32 = 14.0;
const BTN_H: f32 = 26.0;
const SW_W: f32 = 36.0;
const SW_H: f32 = 20.0;
const KNOB_D: f32 = 16.0;
const KNOB_MARGIN: f32 = 2.0;

const CARD_BG: Color = Color::hex(0x111318);
const BACKDROP_BG: Color = Color::hex(0x000000);
const FOOTER_HINT: &str = "Fuente, colores y atajos: en config.toml";
const OPEN_CONFIG_LABEL: &str = "Abrir config.toml";

impl App {
    pub(super) fn draw_settings(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>) {
        let Some(focus) = self.settings.as_ref().map(|m| m.focus) else {
            return;
        };
        let s = self.scale;
        let (win_w, win_h) = (self.size.0 as f32, self.size.1 as f32);
        let t = self.theme.clone();
        let states: [bool; TOGGLES.len()] = std::array::from_fn(|i| (TOGGLES[i].get)(&self.config));

        // Fondo traslúcido sobre toda la ventana.
        l.rect(0.0, 0.0, win_w, win_h, ca(BACKDROP_BG, 0.45));
        hits.push(HitBox {
            rect: Rect::new(0.0, 0.0, win_w, win_h),
            hit: Hit::SettingsBackdrop,
            tooltip: None,
        });

        let (hdr_a, hdr_lh, ui_a, ui_lh, small_a, small_lh, esc_w, btn_text_w) = {
            let ts = self.ts();
            let (ha, hlh) = ts.ui_line(FontStyle::UiBold);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let ew = ts.measure("esc", FontStyle::UiSmall);
            let bw = ts.measure(OPEN_CONFIG_LABEL, FontStyle::UiSmall);
            (ha, hlh, ua, ulh, sa, slh, ew, bw)
        };

        let pad = PAD * s;
        let sep_h = (1.0 * s).max(1.0);
        let header_h = pad + hdr_lh + HEADER_GAP * s;
        let row_gap = ROW_GAP * s;
        let rows_h = |row_h: f32| {
            TOGGLES.len() as f32 * row_h + (TOGGLES.len().saturating_sub(1)) as f32 * row_gap
        };
        let footer_h =
            FOOTER_GAP_TOP * s + sep_h + FOOTER_PAD_TOP * s + BTN_H * s + FOOTER_PAD_BOTTOM * s;

        let full_h = header_h + rows_h(ROW_H_NORMAL * s) + footer_h;
        let compact_h = header_h + rows_h(ROW_H_COMPACT * s) + footer_h;
        let max_h = win_h - 2.0 * CARD_MARGIN_Y * s;
        let compact = full_h > max_h;
        let row_h = if compact {
            ROW_H_COMPACT * s
        } else {
            ROW_H_NORMAL * s
        };

        let win_w_pt = win_w / s;
        let card_w = (CARD_MAX_W.min(win_w_pt - 2.0 * CARD_MARGIN_X).max(1.0) * s).round();
        let card_h = (if compact { compact_h } else { full_h }).round();
        let card_x = ((win_w - card_w) / 2.0).round();
        let card_y = if card_h <= max_h {
            ((win_h - card_h) / 2.0).round()
        } else {
            (CARD_MIN_TOP * s).round()
        };
        let card = Rect::new(card_x, card_y, card_w, card_h);

        // Tarjeta del modal.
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
            hit: Hit::SettingsCard,
            tooltip: None,
        });

        // Encabezado: título a la izquierda, "esc" a la derecha.
        let hdr_y = card.y + pad;
        let title_max_w = (card.w - 2.0 * pad - esc_w - 12.0 * s).max(0.0);
        {
            let ts = self.ts();
            l.text(
                ts,
                "Configuración",
                card.x + pad,
                (hdr_y + hdr_a).round(),
                FontStyle::UiBold,
                c(t.text_bright),
                title_max_w,
            );
            l.text(
                ts,
                "esc",
                card.right() - pad - esc_w,
                (hdr_y + (hdr_lh - small_lh) / 2.0 + small_a).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                esc_w + 1.0,
            );
        }

        // Filas de interruptores.
        let row_inset = ROW_INSET * s;
        let row_inner = ROW_INNER_PAD * s;
        let sw_w = SW_W * s;
        let sw_h = SW_H * s;
        let knob_d = KNOB_D * s;
        let knob_m = KNOB_MARGIN * s;
        let mut y = (card.y + header_h).round();

        for (i, toggle) in TOGGLES.iter().enumerate() {
            let row = Rect::new(card.x + row_inset, y, card.w - 2.0 * row_inset, row_h);
            let is_focused = focus == i;
            let is_hover = self.hovered(row);
            if is_focused {
                l.bordered(
                    row.x,
                    row.y,
                    row.w,
                    row.h,
                    8.0 * s,
                    c(t.hover_bg),
                    1.0 * s,
                    ca(t.accent, 0.6),
                );
            } else if is_hover {
                l.rounded(row.x, row.y, row.w, row.h, 8.0 * s, c(t.hover_bg));
            }

            // Interruptor (píldora + perilla) a la derecha de la fila.
            let sw_x = (row.right() - row_inner - sw_w).round();
            let sw_y = (row.y + (row.h - sw_h) / 2.0).round();
            let on = states[i];
            l.rounded(
                sw_x,
                sw_y,
                sw_w,
                sw_h,
                10.0 * s,
                if on { c(t.accent) } else { ca(t.text_dim, 0.4) },
            );
            let knob_x = if on {
                sw_x + sw_w - knob_m - knob_d
            } else {
                sw_x + knob_m
            };
            l.rounded(
                knob_x,
                sw_y + knob_m,
                knob_d,
                knob_d,
                8.0 * s,
                c(t.text_bright),
            );

            // Etiqueta y texto de ayuda (omitido en modo compacto).
            let text_x = row.x + row_inner;
            let text_max_w = (sw_x - 12.0 * s - text_x).max(0.0);
            let ts = self.ts();
            if compact {
                let base_y = (row.y + (row.h - ui_lh) / 2.0 + ui_a).round();
                l.text(
                    ts,
                    toggle.label,
                    text_x,
                    base_y,
                    FontStyle::Ui,
                    c(t.text_bright),
                    text_max_w,
                );
            } else {
                let text_gap = 2.0 * s;
                let block_h = ui_lh + text_gap + small_lh;
                let top_y = row.y + (row.h - block_h) / 2.0;
                l.text(
                    ts,
                    toggle.label,
                    text_x,
                    (top_y + ui_a).round(),
                    FontStyle::Ui,
                    c(t.text_bright),
                    text_max_w,
                );
                l.text(
                    ts,
                    toggle.help,
                    text_x,
                    (top_y + ui_lh + text_gap + small_a).round(),
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    text_max_w,
                );
            }

            hits.push(HitBox {
                rect: row,
                hit: Hit::SettingsToggle(i),
                tooltip: None,
            });
            y += row_h + row_gap;
        }

        // Pie: separador, nota sobre config.toml y botón "Abrir config.toml".
        let sep_y = (y - row_gap + FOOTER_GAP_TOP * s).round();
        l.rect(
            card.x + 1.0 * s,
            sep_y,
            card.w - 2.0 * s,
            sep_h,
            c(t.border),
        );

        let btn_w = (btn_text_w + 20.0 * s).round();
        let btn_h = (BTN_H * s).round();
        let btn_x = (card.right() - pad - btn_w).round();
        let btn_y = (sep_y + sep_h + FOOTER_PAD_TOP * s).round();
        let btn = Rect::new(btn_x, btn_y, btn_w, btn_h);
        let btn_focused = focus == FOCUS_OPEN_CONFIG;
        let btn_hover = self.hovered(btn);
        let btn_fill = if btn_hover || btn_focused {
            c(t.hover_bg)
        } else {
            0
        };
        let btn_border = if btn_focused {
            ca(t.accent, 0.6)
        } else {
            c(t.border)
        };
        l.bordered(
            btn.x,
            btn.y,
            btn.w,
            btn.h,
            6.0 * s,
            btn_fill,
            1.0 * s,
            btn_border,
        );

        let footer_base = (btn.y + (btn.h - small_lh) / 2.0 + small_a).round();
        let hint_max_w = (btn.x - 12.0 * s - (card.x + pad)).max(0.0);
        {
            let ts = self.ts();
            l.text(
                ts,
                FOOTER_HINT,
                card.x + pad,
                footer_base,
                FontStyle::UiSmall,
                c(t.text_dim),
                hint_max_w,
            );
            l.text(
                ts,
                OPEN_CONFIG_LABEL,
                btn.x + (btn.w - btn_text_w) / 2.0,
                footer_base,
                FontStyle::UiSmall,
                c(t.text_bright),
                btn.w,
            );
        }
        hits.push(HitBox {
            rect: btn,
            hit: Hit::SettingsOpenConfig,
            tooltip: None,
        });
    }
}
