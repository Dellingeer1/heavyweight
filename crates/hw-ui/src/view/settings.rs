//! Dibujo del modal de configuración (⌘,): fondo traslúcido, tarjeta centrada,
//! interruptores booleanos y botón para abrir `config.toml`.

use std::borrow::Cow;
use std::ops::Range;

use hw_core::Rect;
use hw_core::theme::{Color, Theme};
use hw_render::{FontStyle, Layer};

use super::overlays::slice_around_cursor;
use super::task_list::wrap_words;
use super::{Hit, HitBox, c, ca};
use crate::App;
use crate::projects::{InfoLine, InfoTone};
use crate::settings::{
    Control, MENU_ROWS, SETTINGS, Section, Setting, SettingsView, choice_label, color_value,
    format_number, section_items, setting_blocked_by_config_error,
};
use crate::shortcuts;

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
const INFO_LABEL_W: f32 = 110.0;
const INFO_LINE_H: f32 = 20.0;
const INFO_PAD_BOTTOM: f32 = 6.0;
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
const CHOICE_W: f32 = 210.0;
const COLOR_FIELD_W: f32 = 96.0;
const COLOR_SWATCH_GAP: f32 = 8.0;
const CHOICE_CHEVRON: &str = "⌄";
const MENU_CHECK: &str = "✓";
const MENU_GAP: f32 = 4.0;
const MENU_PAD_Y: f32 = 4.0;
const MENU_INSET_X: f32 = 4.0;
const SHORTCUT_TITLE_H: f32 = 28.0;
const SHORTCUT_ROW_H: f32 = 24.0;
const SHORTCUT_GROUP_GAP: f32 = 10.0;
const SHORTCUT_KEYS_W: f32 = 150.0;

const CARD_BG: Color = Color::hex(0x111318);
const BACKDROP_BG: Color = Color::hex(0x000000);
const OPEN_CONFIG_LABEL: &str = "Abrir config.toml";
const ERROR_OPEN_LABEL: &str = "Abrir";
const SHORTCUTS_HINT: &str = "Se cambian en config.toml, en [keys] y [agent_keys]";

struct FieldView {
    text: String,
    placeholder: Cow<'static, str>,
    cursor: Option<usize>,
    all_selected: bool,
    has_error: bool,
    centered: bool,
    dimmed: bool,
}

impl App {
    pub(super) fn draw_settings(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>) {
        if let Some(m) = &mut self.settings {
            m.menu_anchor = None;
        }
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
        let view = self.settings_view();
        let items = section_items(section, &view);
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
        let card = settings_card_rect(win_w, win_h, s);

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
        let left_w_pt = if card.w / s < LEFT_COL_BREAKPOINT {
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

        let rows_bottom = right_col.bottom() - RIGHT_PAD_Y * s;
        let (scroll_top, view_h, layout) = if section == Section::Shortcuts {
            let area = Rect::new(
                content_x,
                rows_top,
                content_w,
                (rows_bottom - rows_top).max(0.0),
            );
            self.draw_settings_shortcuts(l, area, scroll)
        } else {
            // Filas de interruptores.
            let row_gap = ROW_GAP * s;
            let row_inner = ROW_INNER_PAD * s;
            let view_h = (rows_bottom - rows_top).max(0.0);
            let inner_w = (content_w - 2.0 * row_inner).max(0.0);
            let info_label_col_w = (INFO_LABEL_W * u).round().min(inner_w);
            let info_label_max_w = (info_label_col_w - 8.0 * s).max(0.0);
            let info_value_w = (inner_w - info_label_col_w).max(0.0);
            let info_header_h = ROW_H * u;
            let info_line_h = INFO_LINE_H * u;
            let mut prepared_infos: Vec<Option<PreparedInfo>> = Vec::with_capacity(items.len());
            let mut heights: Vec<f32> = Vec::with_capacity(items.len());
            for &i in &items {
                let setting = &SETTINGS[i];
                if let Control::Info(spec) = setting.control {
                    let status = (spec.status)(&view);
                    let raw_lines = (spec.lines)(&view);
                    let rows = {
                        let ts = self.ts();
                        wrap_info_lines(&raw_lines, info_value_w, |text| {
                            ts.measure(text, FontStyle::UiSmall)
                        })
                    };
                    heights.push(info_row_height(rows.len()) * u);
                    prepared_infos.push(Some(PreparedInfo { status, rows }));
                } else {
                    let has_field_error = edit_error.as_ref().is_some_and(|(idx, _)| *idx == i);
                    heights.push(row_height(setting, has_field_error) * u);
                    prepared_infos.push(None);
                }
            }
            let reveal = (modal_reveal && focus < items.len()).then_some(focus);
            let layout = layout_rows(&heights, row_gap, view_h, scroll, reveal);
            if let Some(m) = &mut self.settings {
                m.scroll = layout.scroll;
                m.max_scroll = layout.max_scroll;
                m.reveal = false;
            }

            let has_error = error.is_some();
            for (row_idx, &setting_idx) in items.iter().enumerate() {
                let offset = layout.offsets[row_idx];
                let row_h = heights[row_idx];
                let setting = &SETTINGS[setting_idx];
                let dimmed = setting_blocked_by_config_error(setting, has_error);
                if let Some(info) = prepared_infos[row_idx].as_ref() {
                    let Some(vis) = visible_info(
                        offset,
                        row_h,
                        info_header_h,
                        info_line_h,
                        info.rows.len(),
                        view_h,
                    ) else {
                        continue;
                    };
                    let vis_top = (rows_top + vis.clip_top).round();
                    let vis_bottom = (rows_top + vis.clip_bottom).round();
                    let visible_row = Rect::new(
                        content_x,
                        vis_top,
                        content_w,
                        (vis_bottom - vis_top).max(0.0),
                    );
                    let is_focused = focus == row_idx;
                    let is_hover = self.hovered(visible_row);
                    if is_focused {
                        l.bordered(
                            visible_row.x,
                            visible_row.y,
                            visible_row.w,
                            visible_row.h,
                            8.0 * s,
                            c(t.hover_bg),
                            1.0 * s,
                            ca(t.accent, 0.6),
                        );
                    } else if is_hover && !dimmed {
                        l.rounded(
                            visible_row.x,
                            visible_row.y,
                            visible_row.w,
                            visible_row.h,
                            8.0 * s,
                            c(t.hover_bg),
                        );
                    }
                    hits.push(HitBox {
                        rect: visible_row,
                        hit: Hit::SettingsRow(setting_idx),
                        tooltip: None,
                    });

                    let text_x = content_x + row_inner;
                    let ts = self.ts();
                    if vis.show_header {
                        let header_y = (rows_top + offset).round();
                        let text_gap = 2.0 * s;
                        let block_h = ui_lh + text_gap + small_lh;
                        let top_y = header_y + (info_header_h - block_h) / 2.0;
                        let label_color = if dimmed {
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
                            inner_w,
                        );
                        l.text(
                            ts,
                            &info.status,
                            text_x,
                            (top_y + ui_lh + text_gap + small_a).round(),
                            FontStyle::UiSmall,
                            c(t.text_dim),
                            inner_w,
                        );
                    }

                    let value_x = text_x + info_label_col_w;
                    for line_idx in vis.lines {
                        let line = &info.rows[line_idx];
                        let line_y =
                            rows_top + offset + info_header_h + line_idx as f32 * info_line_h;
                        let baseline = (line_y + (info_line_h - small_lh) / 2.0 + small_a).round();
                        if let Some(label) = line.label.as_deref() {
                            l.text(
                                ts,
                                label,
                                text_x,
                                baseline,
                                FontStyle::UiSmall,
                                c(t.text_dim),
                                info_label_max_w,
                            );
                        }
                        if !line.text.is_empty() && info_value_w > 0.0 {
                            let color = match line.tone {
                                InfoTone::Normal => c(t.text_bright),
                                InfoTone::Dim => c(t.text_dim),
                                InfoTone::Alert => c(t.blocked),
                            };
                            l.text(
                                ts,
                                &line.text,
                                value_x,
                                baseline,
                                FontStyle::UiSmall,
                                color,
                                info_value_w + 1.0,
                            );
                        }
                    }
                    continue;
                }
                if offset < -ROW_VISIBILITY_EPS || offset + row_h > view_h + ROW_VISIBILITY_EPS {
                    continue;
                }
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
                } else if is_hover && !dimmed {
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
                    &view,
                    setting,
                    setting_idx,
                    content_row,
                    dimmed,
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
                let label_color = if dimmed {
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
                let (help, help_color) = match view.warning_for(setting) {
                    Some(warning) if !dimmed => (warning, c(t.blocked)),
                    _ => (setting.help, c(t.text_dim)),
                };
                l.text(
                    ts,
                    help,
                    text_x,
                    (top_y + ui_lh + text_gap + small_a).round(),
                    FontStyle::UiSmall,
                    help_color,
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
            (rows_top, view_h, layout)
        };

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
                (scroll_top + thumb_offset).round(),
                bar_w,
                thumb_h.round(),
                bar_w / 2.0,
                ca(t.text_dim, 0.6),
            );
        }
    }

    fn draw_settings_shortcuts(
        &mut self,
        l: &mut Layer,
        area: Rect,
        scroll: f32,
    ) -> (f32, f32, RowsLayout) {
        let s = self.scale;
        let u = s * ui_factor(self.config.ui_font_size);
        let t = self.theme.clone();
        let (ui_a, ui_lh, sm_a, sm_lh, small_a, small_lh) = {
            let ts = self.ts();
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sma, smlh) = ts.ui_line(FontStyle::UiSmallBold);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            (ua, ulh, sma, smlh, sa, slh)
        };

        {
            let ts = self.ts();
            l.text(
                ts,
                SHORTCUTS_HINT,
                area.x,
                (area.y + small_a).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                area.w,
            );
        }

        let list_top = (area.y + small_lh + SECTION_TITLE_GAP * s).round();
        let view_h = (area.bottom() - list_top).max(0.0);

        let mut groups = shortcuts::sections(&self.keymap);
        groups.extend(shortcuts::agent_key_sections(&self.agent_keys));

        let title_h = SHORTCUT_TITLE_H * u;
        let row_h = SHORTCUT_ROW_H * u;
        let group_gap = SHORTCUT_GROUP_GAP * s;

        enum ShortcutItem<'a> {
            Spacer,
            Title(&'a str),
            Row(&'a str, &'a str),
        }

        let mut items = Vec::new();
        let mut heights = Vec::new();
        for (gi, group) in groups.iter().enumerate() {
            if gi > 0 {
                items.push(ShortcutItem::Spacer);
                heights.push(group_gap);
            }
            items.push(ShortcutItem::Title(&group.title));
            heights.push(title_h);
            for row in &group.rows {
                items.push(ShortcutItem::Row(&row.keys, &row.label));
                heights.push(row_h);
            }
        }

        let layout = layout_rows(&heights, 0.0, view_h, scroll, None);
        if let Some(m) = &mut self.settings {
            m.scroll = layout.scroll;
            m.max_scroll = layout.max_scroll;
            m.reveal = false;
        }

        let keys_col_w = (SHORTCUT_KEYS_W * u).round().min(area.w);
        let keys_max_w = (keys_col_w - 8.0 * s).max(0.0);
        let label_x = area.x + keys_col_w;
        let label_max_w = (area.w - keys_col_w).max(0.0);

        for (idx, item) in items.iter().enumerate() {
            let offset = layout.offsets[idx];
            let h = heights[idx];
            if offset < -ROW_VISIBILITY_EPS || offset + h > view_h + ROW_VISIBILITY_EPS {
                continue;
            }
            let y = list_top + offset;
            match item {
                ShortcutItem::Spacer => {}
                ShortcutItem::Title(title) => {
                    let ts = self.ts();
                    l.text(
                        ts,
                        &title.to_uppercase(),
                        area.x,
                        (y + (h - sm_lh) / 2.0 + sm_a).round(),
                        FontStyle::UiSmallBold,
                        c(t.accent),
                        area.w,
                    );
                }
                ShortcutItem::Row(keys, label) => {
                    let base = (y + (h - ui_lh) / 2.0 + ui_a).round();
                    let ts = self.ts();
                    l.text(
                        ts,
                        keys,
                        area.x,
                        base,
                        FontStyle::UiBold,
                        c(t.text_bright),
                        keys_max_w,
                    );
                    l.text(
                        ts,
                        label,
                        label_x,
                        base,
                        FontStyle::Ui,
                        c(t.text),
                        label_max_w,
                    );
                }
            }
        }

        (list_top, view_h, layout)
    }

    pub(super) fn draw_settings_menu(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>) {
        let Some((anchor, options, current, selected, scroll)) =
            self.settings.as_ref().and_then(|m| {
                let anchor = m.menu_anchor?;
                let menu = m.menu.as_ref()?;
                Some((
                    anchor,
                    menu.options.clone(),
                    menu.current,
                    menu.selected,
                    menu.scroll,
                ))
            })
        else {
            return;
        };
        if options.is_empty() {
            return;
        }

        let s = self.scale;
        let u = s * ui_factor(self.config.ui_font_size);
        let (win_w, win_h) = (self.size.0 as f32, self.size.1 as f32);
        let t = self.theme.clone();
        let card = settings_card_rect(win_w, win_h, s);

        let row_h = (NUM_H * u).round();
        let pad_y = (MENU_PAD_Y * s).round();
        let visible = options.len().min(MENU_ROWS);
        let height = visible as f32 * row_h + 2.0 * pad_y;
        let rect = menu_rect(anchor, card, height, MENU_GAP * s);

        l.bordered(
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            8.0 * s,
            c(t.active_bg),
            1.0 * s,
            c(t.border),
        );
        hits.push(HitBox {
            rect,
            hit: Hit::SettingsMenu,
            tooltip: None,
        });

        let max_scroll = options.len().saturating_sub(MENU_ROWS);
        let scroll = scroll.min(max_scroll);
        let visible_end = (scroll + visible).min(options.len());
        let rows_top = rect.y + pad_y;
        let rows_bottom = rect.bottom() - pad_y;
        let inner_h = (rows_bottom - rows_top).max(0.0);

        let bar_w = SCROLLBAR_W * s;
        let bar_x = (rect.right() - MENU_INSET_X * s - bar_w).round();
        let has_scrollbar = options.len() > visible;
        let inset_x = (MENU_INSET_X * s).round();
        let row_x = rect.x + inset_x;
        let row_right = if has_scrollbar {
            bar_x - 3.0 * s
        } else {
            rect.right() - inset_x
        };
        let row_w = (row_right - row_x).max(0.0);
        let text_pad_x = 6.0 * s;

        let (ui_a, ui_lh, check_w) = {
            let ts = self.ts();
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let cw = ts.measure(MENU_CHECK, FontStyle::Ui);
            (ua, ulh, cw)
        };

        for (vis_idx, opt_idx) in (scroll..visible_end).enumerate() {
            let row_y = (rows_top + vis_idx as f32 * row_h).round();
            if row_y + row_h > rows_bottom + ROW_VISIBILITY_EPS {
                break;
            }
            let row = Rect::new(row_x, row_y, row_w, row_h);
            if opt_idx == selected {
                l.rounded(row.x, row.y, row.w, row.h, 6.0 * s, ca(t.accent, 0.25));
            } else if self.hovered(row) {
                l.rounded(row.x, row.y, row.w, row.h, 6.0 * s, c(t.hover_bg));
            }

            hits.push(HitBox {
                rect: row,
                hit: Hit::SettingsMenuItem(opt_idx),
                tooltip: None,
            });

            let baseline = (row.y + (row.h - ui_lh) / 2.0 + ui_a).round();
            let label_x = row.x + text_pad_x;
            let is_current = opt_idx == current;
            let check_x = (row.right() - text_pad_x - check_w).round();
            let label_max_w = if is_current {
                (check_x - 6.0 * s - label_x).max(0.0)
            } else {
                (row.right() - text_pad_x - label_x).max(0.0)
            };
            let ts = self.ts();
            l.text(
                ts,
                &options[opt_idx].1,
                label_x,
                baseline,
                FontStyle::Ui,
                c(t.text_bright),
                label_max_w,
            );
            if is_current {
                l.text(
                    ts,
                    MENU_CHECK,
                    check_x,
                    baseline,
                    FontStyle::Ui,
                    c(t.accent),
                    check_w + 1.0,
                );
            }
        }

        if let Some((thumb_offset, thumb_h)) = scrollbar_thumb(
            inner_h,
            scroll as f32 * row_h,
            max_scroll as f32 * row_h,
            SCROLLBAR_MIN_H * s,
        ) {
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
        settings_view: &SettingsView,
        setting: &Setting,
        setting_idx: usize,
        row: Rect,
        dimmed: bool,
    ) -> Option<f32> {
        let s = self.scale;
        let t = self.theme.clone();
        let row_inner = ROW_INNER_PAD * s;
        let right_x = row.right() - row_inner;
        match setting.control {
            Control::Toggle { get } => {
                Some(self.draw_switch(l, right_x, row, get(settings_view), dimmed))
            }
            Control::Limit(spec) => {
                let value = (spec.get)(settings_view);
                let sw_x = self.draw_switch(l, right_x, row, value.is_some(), dimmed);
                let left_x = match value {
                    Some(v) => self.draw_stepper(
                        l,
                        hits,
                        sw_x - 12.0 * s,
                        row,
                        setting_idx,
                        spec.min as f32,
                        spec.max as f32,
                        v as f32,
                        true,
                        dimmed,
                    ),
                    None => sw_x,
                };
                Some(left_x)
            }
            Control::Number(spec) => Some(self.draw_stepper(
                l,
                hits,
                right_x,
                row,
                setting_idx,
                spec.min,
                spec.max,
                (spec.get)(settings_view),
                spec.integer,
                dimmed,
            )),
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
                        placeholder: Cow::Borrowed(spec.placeholder),
                        cursor: Some(edit.line.cursor()),
                        all_selected: edit.line.is_all_selected(),
                        has_error: edit.error.is_some(),
                        centered: false,
                        dimmed,
                    },
                    None => FieldView {
                        text: (spec.get)(settings_view),
                        placeholder: Cow::Borrowed(spec.placeholder),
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
            Control::Choice(spec) => {
                let u = s * ui_factor(self.config.ui_font_size);
                let h = (NUM_H * u).round();
                let w = (CHOICE_W * s)
                    .round()
                    .min((row.w - 2.0 * row_inner).max(0.0));
                let x = (row.right() - row_inner - w).round();
                let y = (row.y + (row.h - h) / 2.0).round();
                let rect = Rect::new(x, y, w, h);

                l.bordered(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    6.0 * s,
                    c(CARD_BG),
                    1.0 * s,
                    ca(t.text_dim, 0.5),
                );

                let value = (spec.get)(settings_view);
                let label = choice_label(&spec, &value, settings_view);
                let pad_x = 8.0 * s;
                let chevron_gap = 6.0 * s;
                let label_color = if dimmed {
                    c(t.text_dim)
                } else {
                    c(t.text_bright)
                };
                let chevron_color = if dimmed {
                    ca(t.text_dim, 0.5)
                } else {
                    c(t.text_dim)
                };
                {
                    let ts = self.ts();
                    let (ui_a, ui_lh) = ts.ui_line(FontStyle::Ui);
                    let baseline = (rect.y + (rect.h - ui_lh) / 2.0 + ui_a).round();
                    let chevron_w = ts.measure(CHOICE_CHEVRON, FontStyle::Ui);
                    let chevron_x = (rect.right() - pad_x - chevron_w).round();
                    let label_x = rect.x + pad_x;
                    let label_max_w = (chevron_x - chevron_gap - label_x).max(0.0);
                    l.text(
                        ts,
                        &label,
                        label_x,
                        baseline,
                        FontStyle::Ui,
                        label_color,
                        label_max_w,
                    );
                    l.text(
                        ts,
                        CHOICE_CHEVRON,
                        chevron_x,
                        baseline,
                        FontStyle::Ui,
                        chevron_color,
                        chevron_w + 1.0,
                    );
                }

                hits.push(HitBox {
                    rect,
                    hit: Hit::SettingsChoice(setting_idx),
                    tooltip: None,
                });

                if let Some(m) = self.settings.as_mut()
                    && m.menu
                        .as_ref()
                        .is_some_and(|menu| menu.setting == setting_idx)
                {
                    m.menu_anchor = Some(rect);
                }

                Some(x)
            }
            Control::Color(spec) => {
                let u = s * ui_factor(self.config.ui_font_size);
                let h = (NUM_H * u).round();
                let gap = (COLOR_SWATCH_GAP * s).round();
                let field_w = (COLOR_FIELD_W * u)
                    .round()
                    .min((row.w - 2.0 * row_inner).max(0.0));
                let field_x = (right_x - field_w).round();
                let swatch_x = field_x - gap - h;
                let y = (row.y + (row.h - h) / 2.0).round();
                let swatch_rect = Rect::new(swatch_x, y, h, h);
                let field_rect = Rect::new(field_x, y, field_w, h);
                let fallback = (spec.default)(&Theme::one_dark());
                let placeholder = Cow::Owned(format_hex(fallback));

                let view = match self
                    .settings
                    .as_ref()
                    .and_then(|m| m.edit.as_ref())
                    .filter(|e| e.setting == setting_idx)
                {
                    Some(edit) => FieldView {
                        text: edit.line.text().to_string(),
                        placeholder,
                        cursor: Some(edit.line.cursor()),
                        all_selected: edit.line.is_all_selected(),
                        has_error: edit.error.is_some(),
                        centered: false,
                        dimmed,
                    },
                    None => FieldView {
                        text: (spec.get)(settings_view).unwrap_or_default(),
                        placeholder,
                        cursor: None,
                        all_selected: false,
                        has_error: false,
                        centered: false,
                        dimmed,
                    },
                };
                let swatch = swatch_color(&view.text, fallback);
                let swatch_fill = if dimmed { ca(swatch, 0.35) } else { c(swatch) };
                l.bordered(
                    swatch_rect.x,
                    swatch_rect.y,
                    swatch_rect.w,
                    swatch_rect.h,
                    6.0 * s,
                    swatch_fill,
                    1.0 * s,
                    c(t.border),
                );
                self.draw_field(l, field_rect, &view);
                hits.push(HitBox {
                    rect: swatch_rect,
                    hit: Hit::SettingsField(setting_idx),
                    tooltip: None,
                });
                hits.push(HitBox {
                    rect: field_rect,
                    hit: Hit::SettingsField(setting_idx),
                    tooltip: None,
                });
                Some(swatch_x)
            }
            Control::Button { label, armed } => {
                let u = s * ui_factor(self.config.ui_font_size);
                let h = (NUM_H * u).round();
                let armed_label = armed.filter(|_| {
                    !dimmed
                        && self
                            .settings
                            .as_ref()
                            .is_some_and(|m| m.armed == Some(setting_idx))
                });
                let is_armed = armed_label.is_some();
                let text = armed_label.unwrap_or(label);
                let pad_x = 12.0 * s;
                let (ui_a, ui_lh, text_w) = {
                    let ts = self.ts();
                    let (ua, ulh) = ts.ui_line(FontStyle::Ui);
                    let tw = ts.measure(text, FontStyle::Ui);
                    (ua, ulh, tw)
                };
                let max_w = (row.w - 2.0 * row_inner).max(0.0);
                let w = button_width(text_w, pad_x, max_w);
                let x = (right_x - w).round();
                let y = (row.y + (row.h - h) / 2.0).round();
                let rect = Rect::new(x, y, w, h);
                let hover = !dimmed && self.hovered(rect);
                let (bg, border, fg) = if dimmed {
                    (c(t.active_bg), ca(t.text_dim, 0.25), c(t.text_dim))
                } else if is_armed {
                    (
                        ca(t.blocked, if hover { 0.24 } else { 0.14 }),
                        ca(t.blocked, if hover { 0.85 } else { 0.55 }),
                        c(t.blocked),
                    )
                } else {
                    (
                        c(if hover { t.hover_bg } else { t.active_bg }),
                        ca(t.text_dim, if hover { 0.45 } else { 0.25 }),
                        c(if hover { t.text_bright } else { t.text }),
                    )
                };
                l.bordered(rect.x, rect.y, rect.w, rect.h, 7.0 * s, bg, 1.0 * s, border);
                let label_max = (rect.w - 2.0 * pad_x).max(1.0);
                let label_x = rect.x + (rect.w - text_w.min(label_max)) / 2.0;
                let ts = self.ts();
                l.text(
                    ts,
                    text,
                    label_x,
                    (rect.y + (rect.h - ui_lh) / 2.0 + ui_a).round(),
                    FontStyle::Ui,
                    fg,
                    label_max,
                );
                hits.push(HitBox {
                    rect,
                    hit: Hit::SettingsButton(setting_idx),
                    tooltip: None,
                });
                Some(x)
            }
            Control::Info(_) => None,
        }
    }

    fn draw_switch(&self, l: &mut Layer, right_x: f32, row: Rect, on: bool, dimmed: bool) -> f32 {
        let s = self.scale;
        let t = &self.theme;
        let sw_w = SW_W * s;
        let sw_h = SW_H * s;
        let knob_d = KNOB_D * s;
        let knob_m = KNOB_MARGIN * s;
        let sw_x = (right_x - sw_w).round();
        let sw_y = (row.y + (row.h - sw_h) / 2.0).round();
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
        sw_x
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_stepper(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        right_x: f32,
        row: Rect,
        setting_idx: usize,
        min: f32,
        max: f32,
        value: f32,
        integer: bool,
        dimmed: bool,
    ) -> f32 {
        let s = self.scale;
        let t = self.theme.clone();
        let u = s * ui_factor(self.config.ui_font_size);
        let h = (NUM_H * u).round();
        let btn_w = (NUM_BTN_W * u).round();
        let field_w = (NUM_FIELD_W * u).round();
        let gap = (NUM_GAP * s).round();
        let y = (row.y + (row.h - h) / 2.0).round();
        let plus_x = (right_x - btn_w).round();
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
                placeholder: Cow::Borrowed(""),
                cursor: Some(edit.line.cursor()),
                all_selected: edit.line.is_all_selected(),
                has_error: edit.error.is_some(),
                centered: false,
                dimmed,
            },
            None => FieldView {
                text: format_number(value, integer),
                placeholder: Cow::Borrowed(""),
                cursor: None,
                all_selected: false,
                has_error: false,
                centered: true,
                dimmed,
            },
        };
        self.draw_field(l, field_rect, &view);

        let can_dec = !dimmed && value > min;
        let can_inc = !dimmed && value < max;
        for (rect, sign, enabled) in [(minus_rect, "−", can_dec), (plus_rect, "+", can_inc)] {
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

        minus_x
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
        let row_gap = ROW_GAP * s;
        let btn_h = (BTN_H * u).round();
        let btn_y = (col.bottom() - SECTION_PAD_Y * s - btn_h).round();
        let mut y = (col.y + SECTION_PAD_Y * s).round();
        let available = (btn_y - y - SECTION_PAD_Y * s).max(0.0);
        let row_h =
            section_row_height(SECTION_ROW_H * u, row_gap, Section::ALL.len(), available).floor();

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

        let btn_w = (col.w - 2.0 * pad_x).max(0.0);
        let btn_x = col.x + pad_x;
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
                (view.placeholder.as_ref(), c(t.text_dim))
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
                view.placeholder.as_ref(),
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

fn button_width(text_w: f32, pad_x: f32, max_w: f32) -> f32 {
    (text_w + 2.0 * pad_x).ceil().min(max_w.floor().max(0.0))
}

fn format_hex(color: Color) -> String {
    let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(color.r),
        channel(color.g),
        channel(color.b)
    )
}

fn swatch_color(text: &str, fallback: Color) -> Color {
    color_value(text)
        .ok()
        .flatten()
        .and_then(|hex| Color::parse(&hex))
        .unwrap_or(fallback)
}

fn section_row_height(preferred: f32, gap: f32, count: usize, available: f32) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let total_gap = gap * (count - 1) as f32;
    let distributed = ((available - total_gap) / count as f32).max(0.0);
    preferred.max(0.0).min(distributed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WrappedInfoLine {
    label: Option<String>,
    text: String,
    tone: InfoTone,
}

struct PreparedInfo {
    status: String,
    rows: Vec<WrappedInfoLine>,
}

#[derive(Debug, Clone, PartialEq)]
struct VisibleInfo {
    clip_top: f32,
    clip_bottom: f32,
    show_header: bool,
    lines: Range<usize>,
}

fn wrap_info_lines(
    lines: &[InfoLine],
    max_w: f32,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<WrappedInfoLine> {
    let mut out = Vec::new();
    for line in lines {
        let wrapped = wrap_words(&line.text, max_w, &mut measure);
        if wrapped.is_empty() {
            out.push(WrappedInfoLine {
                label: (!line.label.is_empty()).then(|| line.label.clone()),
                text: String::new(),
                tone: line.tone,
            });
        } else {
            for (idx, text) in wrapped.into_iter().enumerate() {
                out.push(WrappedInfoLine {
                    label: (idx == 0 && !line.label.is_empty()).then(|| line.label.clone()),
                    text,
                    tone: line.tone,
                });
            }
        }
    }
    out
}

fn info_row_height(line_count: usize) -> f32 {
    if line_count == 0 {
        ROW_H
    } else {
        ROW_H + line_count as f32 * INFO_LINE_H + INFO_PAD_BOTTOM
    }
}

fn visible_info(
    offset: f32,
    row_h: f32,
    header_h: f32,
    line_h: f32,
    line_count: usize,
    view_h: f32,
) -> Option<VisibleInfo> {
    if view_h <= 0.0 {
        return None;
    }
    let clip_top = offset.max(0.0);
    let clip_bottom = (offset + row_h).min(view_h);
    if clip_bottom <= clip_top {
        return None;
    }
    let show_header =
        offset >= -ROW_VISIBILITY_EPS && offset + header_h <= view_h + ROW_VISIBILITY_EPS;
    let mut first = line_count;
    let mut end = 0;
    for i in 0..line_count {
        let top = offset + header_h + i as f32 * line_h;
        let bottom = top + line_h;
        if top >= -ROW_VISIBILITY_EPS && bottom <= view_h + ROW_VISIBILITY_EPS {
            if first == line_count {
                first = i;
            }
            end = i + 1;
        }
    }
    let lines = if first < end { first..end } else { 0..0 };
    if !show_header && lines.is_empty() {
        return None;
    }
    Some(VisibleInfo {
        clip_top,
        clip_bottom,
        show_header,
        lines,
    })
}

fn row_height(setting: &Setting, with_error: bool) -> f32 {
    let base = match setting.control {
        Control::Toggle { .. }
        | Control::Number(_)
        | Control::Limit(_)
        | Control::Choice(_)
        | Control::Color(_)
        | Control::Button { .. }
        | Control::Info(_) => ROW_H,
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
        let h = heights[i];
        let end = start + h;
        if h > view_h || start < scroll {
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

fn settings_card_rect(win_w: f32, win_h: f32, s: f32) -> Rect {
    let win_w_pt = win_w / s;
    let win_h_pt = win_h / s;
    let card_w_pt = CARD_MAX_W.min(win_w_pt - 2.0 * CARD_MARGIN_X).max(1.0);
    let card_h_pt = CARD_MAX_H.min(win_h_pt - 2.0 * CARD_MARGIN_Y).max(1.0);
    let card_w = (card_w_pt * s).round();
    let card_h = (card_h_pt * s).round();
    let card_x = ((win_w - card_w) / 2.0).round();
    let card_y = ((win_h - card_h) / 2.0).round();
    Rect::new(card_x, card_y, card_w, card_h)
}

fn menu_rect(control: Rect, card: Rect, height: f32, gap: f32) -> Rect {
    let h = height.clamp(0.0, card.h.max(0.0));
    let below_y = control.bottom() + gap;
    let above_y = control.y - gap - h;
    let y = if below_y >= card.y && below_y + h <= card.bottom() {
        below_y
    } else if above_y >= card.y && above_y + h <= card.bottom() {
        above_y
    } else {
        card.bottom() - h
    };
    Rect::new(control.x, y, control.w, h)
}

#[cfg(test)]
mod tests {
    use hw_core::Rect;
    use hw_core::theme::Color;

    use super::{
        FIELD_ERROR_H, INFO_LINE_H, INFO_PAD_BOTTOM, ROW_H, RowsLayout, TEXT_ROW_H, VisibleInfo,
        WrappedInfoLine, button_width, format_hex, info_row_height, layout_rows, menu_rect,
        row_height, scrollbar_thumb, section_row_height, settings_card_rect, swatch_color,
        ui_factor, visible_info, wrap_info_lines,
    };
    use crate::projects::{InfoLine, InfoTone};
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
                Control::Toggle { .. }
                | Control::Number(_)
                | Control::Limit(_)
                | Control::Choice(_)
                | Control::Color(_)
                | Control::Button { .. }
                | Control::Info(_) => {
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

    #[test]
    fn menu_rect_bajo_el_control_cuando_cabe() {
        let card = Rect::new(100.0, 50.0, 760.0, 520.0);
        let control = Rect::new(600.0, 150.0, 210.0, 26.0);
        let got = menu_rect(control, card, 120.0, 4.0);
        assert_eq!(got, Rect::new(600.0, 180.0, 210.0, 120.0));
    }

    #[test]
    fn menu_rect_encima_cuando_no_cabe_abajo() {
        let card = Rect::new(100.0, 50.0, 760.0, 520.0);
        let control = Rect::new(600.0, 460.0, 210.0, 26.0);
        let got = menu_rect(control, card, 120.0, 4.0);
        assert_eq!(got, Rect::new(600.0, 336.0, 210.0, 120.0));
    }

    #[test]
    fn menu_rect_pegado_al_borde_inferior_si_no_cabe_en_ningun_lado() {
        let card = Rect::new(100.0, 50.0, 760.0, 200.0);
        let control = Rect::new(600.0, 130.0, 210.0, 26.0);
        let got = menu_rect(control, card, 120.0, 4.0);
        assert_eq!(got, Rect::new(600.0, 130.0, 210.0, 120.0));
    }

    #[test]
    fn menu_rect_mas_alto_que_la_tarjeta_se_ajusta_dentro() {
        let card = Rect::new(100.0, 50.0, 760.0, 100.0);
        let control = Rect::new(600.0, 80.0, 210.0, 26.0);
        let got = menu_rect(control, card, 200.0, 4.0);
        assert_eq!(got, Rect::new(600.0, 50.0, 210.0, 100.0));
    }

    #[test]
    fn settings_card_rect_centrada_y_acotada() {
        assert_eq!(
            settings_card_rect(1200.0, 800.0, 1.0),
            Rect::new(220.0, 140.0, 760.0, 520.0)
        );
        assert_eq!(
            settings_card_rect(500.0, 400.0, 1.0),
            Rect::new(24.0, 16.0, 452.0, 368.0)
        );
    }

    #[test]
    fn swatch_color_usa_hex_valido_o_fallback() {
        let fallback = Color::hex(0x282c34);
        assert_eq!(swatch_color("#61afef", fallback), Color::hex(0x61afef));
        assert_eq!(swatch_color("61AFEF", fallback), Color::hex(0x61afef));
        assert_eq!(swatch_color("  #aabbcc  ", fallback), Color::hex(0xaabbcc));
        assert_eq!(swatch_color("", fallback), fallback);
        assert_eq!(swatch_color("   ", fallback), fallback);
        assert_eq!(swatch_color("#123", fallback), fallback);
        assert_eq!(swatch_color("##112233", fallback), fallback);
        assert_eq!(swatch_color("#gggggg", fallback), fallback);
        assert_eq!(swatch_color("azul", fallback), fallback);
    }

    #[test]
    fn format_hex_formatea_rgb_en_minusculas() {
        assert_eq!(format_hex(Color::hex(0x000000)), "#000000");
        assert_eq!(format_hex(Color::hex(0x61afef)), "#61afef");
        assert_eq!(format_hex(Color::hex(0xffffff)), "#ffffff");
    }

    #[test]
    fn section_row_height_respeta_preferido_o_reparte_disponible() {
        assert_eq!(section_row_height(30.0, 2.0, 6, 300.0), 30.0);
        assert_eq!(section_row_height(75.0, 2.0, 6, 310.0), 50.0);
        assert_eq!(section_row_height(30.0, 2.0, 0, 300.0), 0.0);
        assert_eq!(section_row_height(30.0, 5.0, 6, 10.0), 0.0);
    }

    #[test]
    fn layout_rows_reveal_de_fila_mas_alta_que_la_vista_muestra_el_principio() {
        let from_top = layout_rows(&[40.0, 200.0, 40.0], 10.0, 100.0, 0.0, Some(1));
        assert_eq!(
            from_top,
            RowsLayout {
                offsets: vec![-50.0, 0.0, 210.0],
                scroll: 50.0,
                max_scroll: 200.0,
            }
        );

        let from_bottom = layout_rows(&[40.0, 200.0, 40.0], 10.0, 100.0, 180.0, Some(1));
        assert_eq!(from_bottom, from_top);

        let already_scrolled_inside = layout_rows(&[40.0, 200.0, 40.0], 10.0, 100.0, 90.0, Some(1));
        assert_eq!(already_scrolled_inside, from_top);
    }

    #[test]
    fn info_row_height_segun_renglones() {
        assert_eq!(info_row_height(0), ROW_H);
        assert_eq!(info_row_height(1), ROW_H + INFO_LINE_H + INFO_PAD_BOTTOM);
        assert_eq!(
            info_row_height(4),
            ROW_H + 4.0 * INFO_LINE_H + INFO_PAD_BOTTOM
        );
    }

    #[test]
    fn wrap_info_lines_parte_lineas_y_palabras_largas_sin_perder_texto() {
        let mono = |s: &str| s.chars().count() as f32 * 10.0;
        let lines = vec![
            InfoLine {
                label: "Tests".to_string(),
                text: "cargo test --workspace".to_string(),
                tone: InfoTone::Normal,
            },
            InfoLine {
                label: "CI".to_string(),
                text: "superlargapalabra".to_string(),
                tone: InfoTone::Dim,
            },
            InfoLine {
                label: "Vacío".to_string(),
                text: String::new(),
                tone: InfoTone::Alert,
            },
        ];

        let wrapped = wrap_info_lines(&lines, 100.0, mono);
        assert_eq!(
            wrapped,
            vec![
                WrappedInfoLine {
                    label: Some("Tests".to_string()),
                    text: "cargo test".to_string(),
                    tone: InfoTone::Normal,
                },
                WrappedInfoLine {
                    label: None,
                    text: "--workspac".to_string(),
                    tone: InfoTone::Normal,
                },
                WrappedInfoLine {
                    label: None,
                    text: "e".to_string(),
                    tone: InfoTone::Normal,
                },
                WrappedInfoLine {
                    label: Some("CI".to_string()),
                    text: "superlarga".to_string(),
                    tone: InfoTone::Dim,
                },
                WrappedInfoLine {
                    label: None,
                    text: "palabra".to_string(),
                    tone: InfoTone::Dim,
                },
                WrappedInfoLine {
                    label: Some("Vacío".to_string()),
                    text: String::new(),
                    tone: InfoTone::Alert,
                },
            ]
        );
    }

    #[test]
    fn visible_info_recorta_segun_desplazamiento() {
        let header_h = 46.0;
        let line_h = 20.0;
        let line_count = 6;
        let row_h = info_row_height(line_count);
        let view_h = 100.0;

        assert_eq!(
            visible_info(0.0, row_h, header_h, line_h, line_count, view_h),
            Some(VisibleInfo {
                clip_top: 0.0,
                clip_bottom: 100.0,
                show_header: true,
                lines: 0..2,
            })
        );

        assert_eq!(
            visible_info(-20.0, row_h, header_h, line_h, line_count, view_h),
            Some(VisibleInfo {
                clip_top: 0.0,
                clip_bottom: 100.0,
                show_header: false,
                lines: 0..3,
            })
        );

        assert_eq!(
            visible_info(-50.0, row_h, header_h, line_h, line_count, view_h),
            Some(VisibleInfo {
                clip_top: 0.0,
                clip_bottom: 100.0,
                show_header: false,
                lines: 1..5,
            })
        );

        assert_eq!(
            visible_info(-72.0, row_h, header_h, line_h, line_count, view_h),
            Some(VisibleInfo {
                clip_top: 0.0,
                clip_bottom: 100.0,
                show_header: false,
                lines: 2..6,
            })
        );

        assert_eq!(
            visible_info(60.0, row_h, header_h, line_h, line_count, view_h),
            None
        );

        assert_eq!(
            visible_info(40.0, row_h, header_h, line_h, line_count, view_h),
            Some(VisibleInfo {
                clip_top: 40.0,
                clip_bottom: 100.0,
                show_header: true,
                lines: 0..0,
            })
        );

        assert_eq!(
            visible_info(120.0, row_h, header_h, line_h, line_count, view_h),
            None
        );
        assert_eq!(
            visible_info(-row_h, row_h, header_h, line_h, line_count, view_h),
            None
        );
    }

    #[test]
    fn button_width_no_recorta_texto_con_decimales() {
        let pad_x = 12.0;
        let text_w = 72.3;
        let w = button_width(text_w, pad_x, 300.0);
        assert_eq!(w, 97.0);
        assert!(w - 2.0 * pad_x >= text_w);

        let w_frac_pad = button_width(72.1, 12.3, 300.0);
        assert_eq!(w_frac_pad, 97.0);
        assert!(w_frac_pad - 2.0 * 12.3 >= 72.1);

        assert_eq!(button_width(200.4, pad_x, 100.0), 100.0);
    }
}
