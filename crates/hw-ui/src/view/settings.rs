//! Dibujo del modal de configuración (⌘,): fondo traslúcido, tarjeta centrada,
//! interruptores booleanos y botón para abrir `config.toml`.

use hw_core::Rect;
use hw_core::config::Config;
use hw_core::theme::Color;
use hw_render::{FontStyle, Layer};

use super::overlays::slice_around_cursor;
use super::{Hit, HitBox, c, ca};
use crate::App;
use crate::settings::{Control, SETTINGS, Section, Setting, format_number, section_items};

const CARD_MAX_W: f32 = 760.0;
const CARD_MAX_H: f32 = 520.0;
const CARD_MARGIN_X: f32 = 24.0;
const CARD_MARGIN_Y: f32 = 16.0;
const PAD: f32 = 20.0;
const LEFT_COL_W: f32 = 168.0;
const LEFT_COL_W_NARROW: f32 = 140.0;
const LEFT_COL_BREAKPOINT: f32 = 640.0;
const SECTION_PAD_X: f32 = 10.0;
const SECTION_PAD_Y: f32 = 10.0;
const SECTION_ROW_H: f32 = 30.0;
const RIGHT_PAD_Y: f32 = 14.0;
const SECTION_TITLE_GAP: f32 = 10.0;
const ROW_INNER_PAD: f32 = 8.0;
const ROW_H: f32 = 46.0;
const TEXT_ROW_H: f32 = 82.0;
const FIELD_ERROR_H: f32 = 18.0;
const ROW_GAP: f32 = 2.0;
const ROW_VISIBILITY_EPS: f32 = 0.5;
const SCROLLBAR_W: f32 = 3.0;
const SCROLLBAR_MARGIN_RIGHT: f32 = 6.0;
const SCROLLBAR_MIN_H: f32 = 24.0;
const ERROR_BANNER_H: f32 = 34.0;
const HEADER_GAP: f32 = 12.0;
const BTN_H: f32 = 26.0;
const SW_W: f32 = 36.0;
const SW_H: f32 = 20.0;
const KNOB_D: f32 = 16.0;
const KNOB_MARGIN: f32 = 2.0;
const NUM_BTN_W: f32 = 24.0;
const NUM_FIELD_W: f32 = 64.0;
const NUM_GAP: f32 = 4.0;
const NUM_H: f32 = 26.0;

const CARD_BG: Color = Color::hex(0x111318);
const BACKDROP_BG: Color = Color::hex(0x000000);
const OPEN_CONFIG_LABEL: &str = "Abrir config.toml";
const ERROR_OPEN_LABEL: &str = "Abrir";

struct FieldView {
    text: String,
    placeholder: &'static str,
    cursor: Option<usize>,
    all_selected: bool,
    has_error: bool,
    centered: bool,
    dimmed: bool,
}

impl App {
    pub(super) fn draw_settings(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>) {
        let Some((section, focus, scroll, modal_reveal, error, edit_error)) =
            self.settings.as_ref().map(|m| {
                let edit_error = m
                    .edit
                    .as_ref()
                    .and_then(|e| e.error.as_deref().map(|msg| (e.setting, msg.to_string())));
                (
                    m.section,
                    m.focus,
                    m.scroll,
                    m.reveal,
                    m.error.clone(),
                    edit_error,
                )
            })
        else {
            return;
        };
        let items = section_items(section);
        let s = self.scale;
        let u = s * ui_factor(self.config.ui_font_size);
        let (win_w, win_h) = (self.size.0 as f32, self.size.1 as f32);
        let t = self.theme.clone();

        // Fondo traslúcido sobre toda la ventana.
        l.rect(0.0, 0.0, win_w, win_h, ca(BACKDROP_BG, 0.45));
        hits.push(HitBox {
            rect: Rect::new(0.0, 0.0, win_w, win_h),
            hit: Hit::SettingsBackdrop,
            tooltip: None,
        });

        let (hdr_a, hdr_lh, ui_a, ui_lh, small_a, small_lh, esc_w) = {
            let ts = self.ts();
            let (ha, hlh) = ts.ui_line(FontStyle::UiBold);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let ew = ts.measure("esc", FontStyle::UiSmall);
            (ha, hlh, ua, ulh, sa, slh, ew)
        };

        let pad = PAD * s;
        let sep = (1.0 * s).max(1.0);
        let header_h = pad + hdr_lh + HEADER_GAP * s;
        let win_w_pt = win_w / s;
        let win_h_pt = win_h / s;
        let card_w_pt = CARD_MAX_W.min(win_w_pt - 2.0 * CARD_MARGIN_X).max(1.0);
        let card_h_pt = CARD_MAX_H.min(win_h_pt - 2.0 * CARD_MARGIN_Y).max(1.0);
        let card_w = (card_w_pt * s).round();
        let card_h = (card_h_pt * s).round();
        let card_x = ((win_w - card_w) / 2.0).round();
        let card_y = ((win_h - card_h) / 2.0).round();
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

        let sep_y = (card.y + header_h).round();
        l.rect(
            card.x + 1.0 * s,
            sep_y,
            (card.w - 2.0 * s).max(0.0),
            sep,
            c(t.border),
        );

        let body_y = sep_y + sep;
        let body_h = (card.bottom() - body_y).max(0.0);
        let left_w_pt = if card_w_pt < LEFT_COL_BREAKPOINT {
            LEFT_COL_W_NARROW
        } else {
            LEFT_COL_W
        };
        let left_col = Rect::new(card.x, body_y, (left_w_pt * s).round(), body_h);
        self.draw_settings_sections(l, hits, left_col, section, focus == items.len());

        let right_x = left_col.right() + sep;
        let right_w = (card.right() - right_x).max(0.0);
        let right_col = Rect::new(right_x, body_y, right_w, body_h);
        let content_x = right_col.x + pad;
        let content_w = (right_col.w - 2.0 * pad).max(0.0);
        let sec_title_y = right_col.y + RIGHT_PAD_Y * s;
        {
            let ts = self.ts();
            l.text(
                ts,
                section.title(),
                content_x,
                (sec_title_y + hdr_a).round(),
                FontStyle::UiBold,
                c(t.text_bright),
                content_w,
            );
        }

        let mut rows_top = (sec_title_y + hdr_lh + SECTION_TITLE_GAP * s).round();
        if let Some(err) = error.as_deref() {
            let banner_h = (ERROR_BANNER_H * u).round();
            let banner = Rect::new(content_x, rows_top, content_w, banner_h);
            l.bordered(
                banner.x,
                banner.y,
                banner.w,
                banner.h,
                8.0 * s,
                ca(t.blocked, 0.12),
                1.0 * s,
                c(t.blocked),
            );
            let msg = format!("config.toml: {err}");
            let banner_pad = 10.0 * s;
            let text_y = (banner.y + (banner.h - small_lh) / 2.0 + small_a).round();
            {
                let ts = self.ts();
                let open_w = ts.measure(ERROR_OPEN_LABEL, FontStyle::UiSmall);
                let open_x = (banner.right() - banner_pad - open_w).round();
                let msg_x = banner.x + banner_pad;
                let msg_max_w = (open_x - banner_pad - msg_x).max(0.0);
                l.text(
                    ts,
                    &msg,
                    msg_x,
                    text_y,
                    FontStyle::UiSmall,
                    c(t.text_bright),
                    msg_max_w,
                );
                l.text(
                    ts,
                    ERROR_OPEN_LABEL,
                    open_x,
                    text_y,
                    FontStyle::UiSmall,
                    c(t.accent),
                    open_w + 1.0,
                );
            }
            hits.push(HitBox {
                rect: banner,
                hit: Hit::SettingsOpenConfig,
                tooltip: None,
            });
            rows_top = (banner.bottom() + SECTION_TITLE_GAP * s).round();
        }

        // Filas de interruptores.
        let row_gap = ROW_GAP * s;
        let row_inner = ROW_INNER_PAD * s;
        let rows_bottom = right_col.bottom() - RIGHT_PAD_Y * s;
        let view_h = (rows_bottom - rows_top).max(0.0);
        let heights: Vec<f32> = items
            .iter()
            .map(|&i| {
                let has_field_error = edit_error.as_ref().is_some_and(|(idx, _)| *idx == i);
                row_height(&SETTINGS[i], has_field_error) * u
            })
            .collect();
        let reveal = (modal_reveal && focus < items.len()).then_some(focus);
        let layout = layout_rows(&heights, row_gap, view_h, scroll, reveal);
        if let Some(m) = &mut self.settings {
            m.scroll = layout.scroll;
            m.max_scroll = layout.max_scroll;
            m.reveal = false;
        }

        let saved = self.saved_config();
        let has_error = error.is_some();
        for (row_idx, &setting_idx) in items.iter().enumerate() {
            let offset = layout.offsets[row_idx];
            let row_h = heights[row_idx];
            if offset < -ROW_VISIBILITY_EPS || offset + row_h > view_h + ROW_VISIBILITY_EPS {
                continue;
            }
            let setting = &SETTINGS[setting_idx];
            let field_error = edit_error
                .as_ref()
                .filter(|(idx, _)| *idx == setting_idx)
                .map(|(_, msg)| msg.as_str());
            let row = Rect::new(content_x, (rows_top + offset).round(), content_w, row_h);
            let content_row = Rect::new(row.x, row.y, row.w, row_height(setting, false) * u);
            let is_focused = focus == row_idx;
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
            } else if is_hover && !has_error {
                l.rounded(row.x, row.y, row.w, row.h, 8.0 * s, c(t.hover_bg));
            }

            hits.push(HitBox {
                rect: row,
                hit: Hit::SettingsRow(setting_idx),
                tooltip: None,
            });

            let control_x = self.draw_setting_control(
                l,
                hits,
                &saved,
                setting,
                setting_idx,
                content_row,
                has_error,
            );

            let text_x = content_row.x + row_inner;
            let text_max_w = match control_x {
                Some(cx) => (cx - 12.0 * s - text_x).max(0.0),
                None => (content_row.w - 2.0 * row_inner).max(0.0),
            };
            let ts = self.ts();
            let text_gap = 2.0 * s;
            let block_h = ui_lh + text_gap + small_lh;
            let top_y = content_row.y + (ROW_H * u - block_h) / 2.0;
            let label_color = if has_error {
                c(t.text_dim)
            } else {
                c(t.text_bright)
            };
            l.text(
                ts,
                setting.label,
                text_x,
                (top_y + ui_a).round(),
                FontStyle::Ui,
                label_color,
                text_max_w,
            );
            l.text(
                ts,
                setting.help,
                text_x,
                (top_y + ui_lh + text_gap + small_a).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                text_max_w,
            );
            if let Some(msg) = field_error {
                let err_h = (row.bottom() - content_row.bottom()).max(0.0);
                let err_y = (content_row.bottom() + (err_h - small_lh) / 2.0 + small_a).round();
                let err_max_w = (row.w - 2.0 * row_inner).max(0.0);
                l.text(
                    ts,
                    msg,
                    text_x,
                    err_y,
                    FontStyle::UiSmall,
                    c(t.blocked),
                    err_max_w,
                );
            }
        }

        if let Some((thumb_offset, thumb_h)) = scrollbar_thumb(
            view_h,
            layout.scroll,
            layout.max_scroll,
            SCROLLBAR_MIN_H * s,
        ) {
            let bar_w = SCROLLBAR_W * s;
            let bar_x = (card.right() - SCROLLBAR_MARGIN_RIGHT * s - bar_w).round();
            l.rounded(
                bar_x,
                (rows_top + thumb_offset).round(),
                bar_w,
                thumb_h.round(),
                bar_w / 2.0,
                ca(t.text_dim, 0.6),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_setting_control(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        cfg: &Config,
        setting: &Setting,
        setting_idx: usize,
        row: Rect,
        dimmed: bool,
    ) -> Option<f32> {
        let s = self.scale;
        let t = self.theme.clone();
        let row_inner = ROW_INNER_PAD * s;
        match setting.control {
            Control::Toggle { get } => {
                // Interruptor (píldora + perilla) a la derecha de la fila.
                let sw_w = SW_W * s;
                let sw_h = SW_H * s;
                let knob_d = KNOB_D * s;
                let knob_m = KNOB_MARGIN * s;
                let sw_x = (row.right() - row_inner - sw_w).round();
                let sw_y = (row.y + (row.h - sw_h) / 2.0).round();
                let on = get(cfg);
                let track_color = match (on, dimmed) {
                    (true, false) => c(t.accent),
                    (true, true) => ca(t.accent, 0.35),
                    (false, false) => ca(t.text_dim, 0.4),
                    (false, true) => ca(t.text_dim, 0.4 * 0.35),
                };
                l.rounded(sw_x, sw_y, sw_w, sw_h, 10.0 * s, track_color);
                let knob_x = if on {
                    sw_x + sw_w - knob_m - knob_d
                } else {
                    sw_x + knob_m
                };
                let knob_color = if dimmed {
                    ca(t.text_bright, 0.35)
                } else {
                    c(t.text_bright)
                };
                l.rounded(knob_x, sw_y + knob_m, knob_d, knob_d, 8.0 * s, knob_color);
                Some(sw_x)
            }
            Control::Number(spec) => {
                let u = s * ui_factor(self.config.ui_font_size);
                let value = (spec.get)(cfg);
                let h = (NUM_H * u).round();
                let btn_w = (NUM_BTN_W * u).round();
                let field_w = (NUM_FIELD_W * u).round();
                let gap = (NUM_GAP * s).round();
                let y = (row.y + (row.h - h) / 2.0).round();
                let plus_x = (row.right() - row_inner - btn_w).round();
                let field_x = plus_x - gap - field_w;
                let minus_x = field_x - gap - btn_w;
                let plus_rect = Rect::new(plus_x, y, btn_w, h);
                let field_rect = Rect::new(field_x, y, field_w, h);
                let minus_rect = Rect::new(minus_x, y, btn_w, h);

                let view = match self
                    .settings
                    .as_ref()
                    .and_then(|m| m.edit.as_ref())
                    .filter(|e| e.setting == setting_idx)
                {
                    Some(edit) => FieldView {
                        text: edit.line.text().to_string(),
                        placeholder: "",
                        cursor: Some(edit.line.cursor()),
                        all_selected: edit.line.is_all_selected(),
                        has_error: edit.error.is_some(),
                        centered: false,
                        dimmed,
                    },
                    None => FieldView {
                        text: format_number(value, spec.integer),
                        placeholder: "",
                        cursor: None,
                        all_selected: false,
                        has_error: false,
                        centered: true,
                        dimmed,
                    },
                };
                self.draw_field(l, field_rect, &view);

                let can_dec = !dimmed && value > spec.min;
                let can_inc = !dimmed && value < spec.max;
                for (rect, sign, enabled) in [(minus_rect, "−", can_dec), (plus_rect, "+", can_inc)]
                {
                    if enabled && self.hovered(rect) {
                        l.rounded(rect.x, rect.y, rect.w, rect.h, 6.0 * s, c(t.hover_bg));
                    }
                    let color = if enabled {
                        c(t.text_bright)
                    } else {
                        ca(t.text_bright, 0.35)
                    };
                    let ts = self.ts();
                    let (ui_a, ui_lh) = ts.ui_line(FontStyle::Ui);
                    let sign_w = ts.measure(sign, FontStyle::Ui);
                    let sign_x = rect.x + (rect.w - sign_w) / 2.0;
                    let sign_y = (rect.y + (rect.h - ui_lh) / 2.0 + ui_a).round();
                    l.text(ts, sign, sign_x, sign_y, FontStyle::Ui, color, rect.w);
                }

                hits.push(HitBox {
                    rect: minus_rect,
                    hit: Hit::SettingsStep {
                        setting: setting_idx,
                        delta: -1,
                    },
                    tooltip: None,
                });
                hits.push(HitBox {
                    rect: field_rect,
                    hit: Hit::SettingsField(setting_idx),
                    tooltip: None,
                });
                hits.push(HitBox {
                    rect: plus_rect,
                    hit: Hit::SettingsStep {
                        setting: setting_idx,
                        delta: 1,
                    },
                    tooltip: None,
                });

                Some(minus_x)
            }
            Control::Text(spec) => {
                let u = s * ui_factor(self.config.ui_font_size);
                let h = (NUM_H * u).round();
                let field_x = row.x + row_inner;
                let field_w = (row.w - 2.0 * row_inner).max(0.0);
                let y = (row.bottom() - row_inner - h).round();
                let field_rect = Rect::new(field_x, y, field_w, h);

                let view = match self
                    .settings
                    .as_ref()
                    .and_then(|m| m.edit.as_ref())
                    .filter(|e| e.setting == setting_idx)
                {
                    Some(edit) => FieldView {
                        text: edit.line.text().to_string(),
                        placeholder: spec.placeholder,
                        cursor: Some(edit.line.cursor()),
                        all_selected: edit.line.is_all_selected(),
                        has_error: edit.error.is_some(),
                        centered: false,
                        dimmed,
                    },
                    None => FieldView {
                        text: (spec.get)(cfg),
                        placeholder: spec.placeholder,
                        cursor: None,
                        all_selected: false,
                        has_error: false,
                        centered: false,
                        dimmed,
                    },
                };
                self.draw_field(l, field_rect, &view);
                hits.push(HitBox {
                    rect: field_rect,
                    hit: Hit::SettingsField(setting_idx),
                    tooltip: None,
                });
                None
            }
        }
    }

    fn draw_settings_sections(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        col: Rect,
        section: Section,
        button_focused: bool,
    ) {
        let s = self.scale;
        let u = s * ui_factor(self.config.ui_font_size);
        let t = self.theme.clone();
        let sep = (1.0 * s).max(1.0);
        l.rect(
            col.right(),
            col.y,
            sep,
            (col.h - 1.0 * s).max(0.0),
            c(t.border),
        );

        let (ui_a, ui_lh, small_a, small_lh, btn_text_w) = {
            let ts = self.ts();
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let bw = ts.measure(OPEN_CONFIG_LABEL, FontStyle::UiSmall);
            (ua, ulh, sa, slh, bw)
        };

        let pad_x = SECTION_PAD_X * s;
        let row_w = (col.w - 2.0 * pad_x).max(0.0);
        let row_h = (SECTION_ROW_H * u).round();
        let row_gap = ROW_GAP * s;
        let mut y = (col.y + SECTION_PAD_Y * s).round();

        for sec in Section::ALL {
            let row = Rect::new(col.x + pad_x, y, row_w, row_h);
            let is_selected = sec == section;
            if is_selected {
                l.rounded(row.x, row.y, row.w, row.h, 6.0 * s, c(t.active_bg));
                let bar_inset = 5.0 * s;
                l.rounded(
                    row.x,
                    row.y + bar_inset,
                    3.0 * s,
                    (row.h - 2.0 * bar_inset).max(0.0),
                    1.5 * s,
                    c(t.accent),
                );
            } else if self.hovered(row) {
                l.rounded(row.x, row.y, row.w, row.h, 6.0 * s, c(t.hover_bg));
            }

            let text_x = row.x + 10.0 * s;
            let text_max_w = (row.right() - 8.0 * s - text_x).max(0.0);
            let text_color = if is_selected {
                c(t.text_bright)
            } else {
                c(t.text)
            };
            {
                let ts = self.ts();
                l.text(
                    ts,
                    sec.title(),
                    text_x,
                    (row.y + (row.h - ui_lh) / 2.0 + ui_a).round(),
                    FontStyle::Ui,
                    text_color,
                    text_max_w,
                );
            }

            hits.push(HitBox {
                rect: row,
                hit: Hit::SettingsSection(sec),
                tooltip: None,
            });
            y += row_h + row_gap;
        }

        let btn_h = (BTN_H * u).round();
        let btn_w = (col.w - 2.0 * pad_x).max(0.0);
        let btn_x = col.x + pad_x;
        let btn_y = (col.bottom() - SECTION_PAD_Y * s - btn_h).round();
        let btn = Rect::new(btn_x, btn_y, btn_w, btn_h);
        let btn_hover = self.hovered(btn);
        let btn_fill = if btn_hover || button_focused {
            c(t.hover_bg)
        } else {
            0
        };
        let btn_border = if button_focused {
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

        let btn_base = (btn.y + (btn.h - small_lh) / 2.0 + small_a).round();
        let btn_text_x = btn.x + ((btn.w - btn_text_w) / 2.0).max(0.0);
        {
            let ts = self.ts();
            l.text(
                ts,
                OPEN_CONFIG_LABEL,
                btn_text_x,
                btn_base,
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

    fn draw_field(&mut self, l: &mut Layer, rect: Rect, view: &FieldView) {
        let s = self.scale;
        let u = s * ui_factor(self.config.ui_font_size);
        let t = self.theme.clone();
        let border = if view.has_error {
            c(t.blocked)
        } else if view.cursor.is_some() {
            c(t.accent)
        } else {
            ca(t.text_dim, 0.5)
        };
        l.bordered(
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            6.0 * s,
            c(CARD_BG),
            1.0 * s,
            border,
        );

        let pad_x = 8.0 * s;
        let fx = rect.x + pad_x;
        let field_w = (rect.w - 2.0 * pad_x).max(0.0);
        let ts = self.ts();
        let (ui_a, ui_lh) = ts.ui_line(FontStyle::Ui);
        let baseline = (rect.y + (rect.h - ui_lh) / 2.0 + ui_a).round();

        let Some(cursor) = view.cursor else {
            let (content, color) = if view.text.is_empty() {
                (view.placeholder, c(t.text_dim))
            } else if view.dimmed {
                (view.text.as_str(), c(t.text_dim))
            } else {
                (view.text.as_str(), c(t.text_bright))
            };
            let text_x = if view.centered {
                let text_w = ts.measure(content, FontStyle::Ui);
                if text_w <= field_w {
                    fx + (field_w - text_w) / 2.0
                } else {
                    fx
                }
            } else {
                fx
            };
            l.text(ts, content, text_x, baseline, FontStyle::Ui, color, field_w);
            return;
        };

        if view.text.is_empty() {
            l.text(
                ts,
                view.placeholder,
                fx,
                baseline,
                FontStyle::Ui,
                c(t.text_dim),
                field_w,
            );
        }
        let (vis, caret_x) =
            slice_around_cursor(ts, &view.text, cursor, (field_w - 2.0 * s).max(0.0));
        let inset_y = 5.0 * u;
        let caret_h = (rect.h - 2.0 * inset_y).max(0.0);
        if view.all_selected && !vis.is_empty() {
            let sel_w = ts.measure(vis, FontStyle::Ui).min(field_w);
            l.rounded(
                fx - 1.0 * s,
                rect.y + inset_y,
                sel_w + 2.0 * s,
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
            l.glyph(&g, pen, baseline, c(t.text_bright));
            pen += g.advance;
        }
        let cx = (fx + caret_x.min((field_w - 1.0 * s).max(0.0))).round();
        l.rect(
            cx,
            rect.y + inset_y,
            (1.5 * s).max(1.0),
            caret_h,
            c(t.accent),
        );
    }
}

fn ui_factor(ui_font_size: f32) -> f32 {
    (ui_font_size / 13.0).max(1.0)
}

fn row_height(setting: &Setting, with_error: bool) -> f32 {
    let base = match setting.control {
        Control::Toggle { .. } | Control::Number(_) => ROW_H,
        Control::Text(_) => TEXT_ROW_H,
    };
    if with_error {
        base + FIELD_ERROR_H
    } else {
        base
    }
}

fn scrollbar_thumb(view_h: f32, scroll: f32, max_scroll: f32, min_h: f32) -> Option<(f32, f32)> {
    if max_scroll <= 0.0 || view_h <= 0.0 {
        return None;
    }
    let thumb_h = (view_h * view_h / (view_h + max_scroll))
        .max(min_h)
        .min(view_h);
    let travel = (view_h - thumb_h).max(0.0);
    let thumb_y = travel * (scroll / max_scroll).clamp(0.0, 1.0);
    Some((thumb_y, thumb_h))
}

#[derive(Debug, Clone, PartialEq)]
struct RowsLayout {
    offsets: Vec<f32>,
    scroll: f32,
    max_scroll: f32,
}

fn layout_rows(
    heights: &[f32],
    gap: f32,
    view_h: f32,
    scroll: f32,
    reveal: Option<usize>,
) -> RowsLayout {
    let mut starts = Vec::with_capacity(heights.len());
    let mut y = 0.0;
    for (i, &h) in heights.iter().enumerate() {
        if i > 0 {
            y += gap;
        }
        starts.push(y);
        y += h;
    }
    let max_scroll = (y - view_h).max(0.0);

    let mut scroll = scroll;
    if let Some(i) = reveal
        && let Some(&start) = starts.get(i)
    {
        let end = start + heights[i];
        if start < scroll {
            scroll = start;
        } else if end > scroll + view_h {
            scroll = end - view_h;
        }
    }
    scroll = scroll.clamp(0.0, max_scroll);

    let offsets = starts.into_iter().map(|start| start - scroll).collect();
    RowsLayout {
        offsets,
        scroll,
        max_scroll,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FIELD_ERROR_H, ROW_H, RowsLayout, TEXT_ROW_H, layout_rows, row_height, scrollbar_thumb,
        ui_factor,
    };
    use crate::settings::{Control, SETTINGS};

    #[test]
    fn layout_rows_todo_cabe() {
        let got = layout_rows(&[20.0, 30.0, 25.0], 5.0, 100.0, 15.0, None);
        assert_eq!(
            got,
            RowsLayout {
                offsets: vec![0.0, 25.0, 60.0],
                scroll: 0.0,
                max_scroll: 0.0,
            }
        );
    }

    #[test]
    fn layout_rows_contenido_mas_alto_que_la_vista() {
        let got = layout_rows(&[40.0, 40.0, 40.0], 10.0, 100.0, 15.0, None);
        assert_eq!(
            got,
            RowsLayout {
                offsets: vec![-15.0, 35.0, 85.0],
                scroll: 15.0,
                max_scroll: 40.0,
            }
        );
    }

    #[test]
    fn layout_rows_scroll_pasado_de_largo() {
        let over = layout_rows(&[40.0, 40.0, 40.0], 10.0, 100.0, 200.0, None);
        assert_eq!(
            over,
            RowsLayout {
                offsets: vec![-40.0, 10.0, 60.0],
                scroll: 40.0,
                max_scroll: 40.0,
            }
        );

        let under = layout_rows(&[40.0, 40.0, 40.0], 10.0, 100.0, -20.0, None);
        assert_eq!(
            under,
            RowsLayout {
                offsets: vec![0.0, 50.0, 100.0],
                scroll: 0.0,
                max_scroll: 40.0,
            }
        );
    }

    #[test]
    fn layout_rows_reveal_hacia_abajo() {
        let got = layout_rows(&[40.0, 40.0, 40.0, 40.0], 10.0, 100.0, 0.0, Some(2));
        assert_eq!(
            got,
            RowsLayout {
                offsets: vec![-40.0, 10.0, 60.0, 110.0],
                scroll: 40.0,
                max_scroll: 90.0,
            }
        );
    }

    #[test]
    fn layout_rows_reveal_hacia_arriba() {
        let got = layout_rows(&[40.0, 40.0, 40.0, 40.0], 10.0, 100.0, 80.0, Some(1));
        assert_eq!(
            got,
            RowsLayout {
                offsets: vec![-50.0, 0.0, 50.0, 100.0],
                scroll: 50.0,
                max_scroll: 90.0,
            }
        );
    }

    #[test]
    fn layout_rows_reveal_fuera_de_rango() {
        let got = layout_rows(&[40.0, 40.0, 40.0, 40.0], 10.0, 100.0, 25.0, Some(10));
        assert_eq!(
            got,
            RowsLayout {
                offsets: vec![-25.0, 25.0, 75.0, 125.0],
                scroll: 25.0,
                max_scroll: 90.0,
            }
        );
    }

    #[test]
    fn layout_rows_lista_vacia() {
        let got = layout_rows(&[], 10.0, 100.0, 30.0, Some(0));
        assert_eq!(
            got,
            RowsLayout {
                offsets: vec![],
                scroll: 0.0,
                max_scroll: 0.0,
            }
        );
    }

    #[test]
    fn ui_factor_escala_desde_13_y_no_baja_de_uno() {
        assert_eq!(ui_factor(10.0), 1.0);
        assert_eq!(ui_factor(13.0), 1.0);
        assert_eq!(ui_factor(26.0), 2.0);
        assert!((ui_factor(32.0) - 32.0 / 13.0).abs() < 1e-6);
    }

    #[test]
    fn row_height_segun_control() {
        let mut saw_text = false;
        let mut saw_other = false;
        for setting in &SETTINGS {
            let expected = match setting.control {
                Control::Text(_) => {
                    saw_text = true;
                    TEXT_ROW_H
                }
                Control::Toggle { .. } | Control::Number(_) => {
                    saw_other = true;
                    ROW_H
                }
            };
            assert_eq!(row_height(setting, false), expected);
        }
        assert!(saw_text && saw_other);
    }

    #[test]
    fn row_height_con_error_suma_franja() {
        for setting in &SETTINGS {
            assert_eq!(
                row_height(setting, true),
                row_height(setting, false) + FIELD_ERROR_H
            );
        }
    }

    #[test]
    fn scrollbar_thumb_sin_overflow_es_none() {
        assert_eq!(scrollbar_thumb(200.0, 0.0, 0.0, 24.0), None);
        assert_eq!(scrollbar_thumb(0.0, 0.0, 50.0, 24.0), None);
    }

    #[test]
    fn scrollbar_thumb_proporcional_y_extremos() {
        assert_eq!(scrollbar_thumb(100.0, 0.0, 100.0, 24.0), Some((0.0, 50.0)));
        assert_eq!(
            scrollbar_thumb(100.0, 50.0, 100.0, 24.0),
            Some((25.0, 50.0))
        );
        assert_eq!(
            scrollbar_thumb(100.0, 100.0, 100.0, 24.0),
            Some((50.0, 50.0))
        );
    }

    #[test]
    fn scrollbar_thumb_respeta_alto_minimo() {
        assert_eq!(scrollbar_thumb(100.0, 0.0, 900.0, 24.0), Some((0.0, 24.0)));
        assert_eq!(
            scrollbar_thumb(100.0, 900.0, 900.0, 24.0),
            Some((76.0, 24.0))
        );
    }
}
