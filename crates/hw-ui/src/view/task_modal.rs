use std::cell::RefCell;

use hw_core::Rect;
use hw_core::theme::Color;
use hw_render::{FontStyle, Layer};

use super::overlays::slice_around_cursor;
use super::{Hit, HitBox, c, ca};
use crate::App;
use crate::task_modal::{ModalFocus, ProfileOption, kind_label};

const CARD_MAX_W: f32 = 520.0;
const CARD_MARGIN_X: f32 = 24.0;
const CARD_MARGIN_Y: f32 = 16.0;
const CARD_MIN_TOP: f32 = 8.0;
const PAD: f32 = 20.0;
const FIELD_PAD_X: f32 = 10.0;
const FIELD_PAD_Y: f32 = 8.0;
const TITLE_FIELD_H: f32 = 34.0;
const DESC_FIT_ROWS: usize = 2;
const DESC_MIN_ROWS: usize = 6;
const DESC_MAX_ROWS: usize = 10;
const LABEL_GAP: f32 = 6.0;
const SECTION_GAP: f32 = 14.0;
const HEADER_GAP: f32 = 16.0;
const TOGGLE_H: f32 = 46.0;
const TOGGLE_INNER_PAD: f32 = 8.0;
const SW_W: f32 = 36.0;
const SW_H: f32 = 20.0;
const KNOB_D: f32 = 16.0;
const KNOB_MARGIN: f32 = 2.0;
const PROFILE_BTN_W: f32 = 24.0;
const PROFILE_CTRL_H: f32 = 26.0;
const PROFILE_GAP: f32 = 4.0;
const PROFILE_NAME_MAX_W: f32 = 160.0;
const SELECTOR_H: f32 = 24.0;
const SELECTOR_BTN_W: f32 = 20.0;
const SELECTOR_LABEL_GAP: f32 = 6.0;
const SELECTOR_GAP: f32 = 4.0;
const SELECTOR_TOP_GAP: f32 = 6.0;
const SELECTOR_VALUE_MAX_W: f32 = 180.0;
const HEADER_ITEM_GAP: f32 = 16.0;
const FOOTER_GAP_TOP: f32 = 12.0;
const FOOTER_PAD_TOP: f32 = 12.0;
const FOOTER_PAD_BOTTOM: f32 = 16.0;
const BTN_H: f32 = 28.0;
const BTN_GAP: f32 = 8.0;

const CARD_BG: Color = Color::hex(0x111318);
const BACKDROP_BG: Color = Color::hex(0x000000);

const MODAL_TITLE: &str = "Nueva tarea";
const EDIT_MODAL_TITLE: &str = "Editar tarea";
const ADJUST_MODAL_TITLE: &str = "Ajustar la propuesta";
const TITLE_LABEL: &str = "Título";
const TITLE_PLACEHOLDER: &str = "Título de la tarea";
const DESC_LABEL: &str = "Descripción";
const DESC_PLACEHOLDER: &str = "Descripción o prompt para el agente (opcional)";
const LAUNCH_LABEL: &str = "Lanzar ahora";
const LAUNCH_HELP: &str = "Abre el agente con la descripción como prompt";
const WORKTREE_LABEL: &str = "Crear worktree";
const WORKTREE_ON_HELP: &str = "En su propia carpeta y rama";
const WORKTREE_OFF_HELP: &str = "En la carpeta del proyecto, en la rama actual";
const PROJECT_LABEL: &str = "Proyecto";
const KIND_LABEL: &str = "Tipo";
const PROFILE_LABEL: &str = "Perfil";
const PROFILE_PREV: &str = "‹";
const PROFILE_NEXT: &str = "›";
const CANCEL_LABEL: &str = "Cancelar";
const CREATE_LABEL: &str = "Crear";
const SAVE_LABEL: &str = "Guardar";

struct Selector {
    label: &'static str,
    value: String,
    hit: fn(i8) -> Hit,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SelectorLayout {
    label_w: f32,
    ctrl_x: f32,
    btn_w: f32,
    value_x: f32,
    value_w: f32,
    next_x: f32,
    ctrl_w: f32,
    total_w: f32,
}

fn selector_row_h(s: f32, small_lh: f32) -> f32 {
    (SELECTOR_H * s).max(small_lh + 4.0 * s).round()
}

fn selector_layout(
    max_w: f32,
    label_w: f32,
    value_w: f32,
    value_max_w: f32,
    btn_w: f32,
    label_gap: f32,
    value_gap: f32,
) -> SelectorLayout {
    let avail = max_w.max(0.0);
    let each_btn_w = btn_w.max(0.0).min((avail / 2.0).floor().max(0.0));
    let rem = (avail - 2.0 * each_btn_w).max(0.0);
    let lgap = label_gap.max(0.0);
    let shown_label_w = if label_w > 0.0 && rem > lgap {
        label_w.min(rem - lgap).max(0.0)
    } else {
        0.0
    };
    let used_label_gap = if shown_label_w > 0.0 { lgap } else { 0.0 };
    let rem_val = (rem - shown_label_w - used_label_gap).max(0.0);
    let vgap = value_gap.max(0.0);
    let raw_val = value_w.max(0.0).min(value_max_w.max(0.0));
    let (shown_value_w, used_value_gap) = if raw_val > 0.0 && rem_val > 2.0 * vgap {
        (raw_val.min(rem_val - 2.0 * vgap).max(0.0), vgap)
    } else {
        (0.0, 0.0)
    };
    let ctrl_x = shown_label_w + used_label_gap;
    let value_x = ctrl_x + each_btn_w + used_value_gap;
    let next_x = value_x + shown_value_w + used_value_gap;
    let ctrl_w = (next_x + each_btn_w - ctrl_x).max(0.0);
    let total_w = (ctrl_x + ctrl_w).max(0.0);
    SelectorLayout {
        label_w: shown_label_w,
        ctrl_x,
        btn_w: each_btn_w,
        value_x,
        value_w: shown_value_w,
        next_x,
        ctrl_w,
        total_w,
    }
}

fn header_project_room(content_w: f32, kind_w: f32, gap: f32) -> f32 {
    (content_w - kind_w - gap).max(0.0)
}

fn header_kind_offset(project_w: f32, gap: f32) -> f32 {
    if project_w > 0.0 {
        project_w + gap
    } else {
        0.0
    }
}

struct ToggleRow {
    which: ModalFocus,
    label: &'static str,
    help: &'static str,
    on: bool,
}

impl App {
    fn modal_selector_layout(&mut self, selector: &Selector, max_w: f32) -> SelectorLayout {
        let s = self.scale;
        let (label_tw, value_tw) = {
            let ts = self.ts();
            (
                ts.measure(selector.label, FontStyle::UiSmall),
                ts.measure(&selector.value, FontStyle::UiSmall),
            )
        };
        selector_layout(
            max_w.floor().max(0.0),
            label_tw.ceil(),
            value_tw.ceil(),
            (SELECTOR_VALUE_MAX_W * s).round(),
            (SELECTOR_BTN_W * s).round(),
            (SELECTOR_LABEL_GAP * s).round(),
            (SELECTOR_GAP * s).round(),
        )
    }

    fn draw_modal_selector(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        origin: (f32, f32),
        max_w: f32,
        selector: &Selector,
        focused: bool,
    ) -> f32 {
        let s = self.scale;
        let t = self.theme.clone();
        let (small_a, small_lh, prev_tw, next_tw) = {
            let ts = self.ts();
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let pw = ts.measure(PROFILE_PREV, FontStyle::UiSmall);
            let nw = ts.measure(PROFILE_NEXT, FontStyle::UiSmall);
            (sa, slh, pw, nw)
        };
        let row_h = selector_row_h(s, small_lh);
        let x = origin.0.round();
        let y = origin.1.round();
        let layout = self.modal_selector_layout(selector, max_w);
        let ctrl_rect = Rect::new((x + layout.ctrl_x).round(), y, layout.ctrl_w, row_h);
        let prev_rect = Rect::new(ctrl_rect.x, y, layout.btn_w, row_h);
        let next_rect = Rect::new((x + layout.next_x).round(), y, layout.btn_w, row_h);
        let base = (y + (row_h - small_lh) / 2.0 + small_a).round();

        let prev_hover = layout.btn_w > 0.0 && self.hovered(prev_rect);
        let next_hover = layout.btn_w > 0.0 && self.hovered(next_rect);
        if prev_hover {
            l.rounded(
                prev_rect.x,
                prev_rect.y,
                prev_rect.w,
                prev_rect.h,
                6.0 * s,
                ca(t.text_bright, 0.10),
            );
        }
        if next_hover {
            l.rounded(
                next_rect.x,
                next_rect.y,
                next_rect.w,
                next_rect.h,
                6.0 * s,
                ca(t.text_bright, 0.10),
            );
        }
        if focused && layout.ctrl_w > 0.0 {
            l.bordered(
                ctrl_rect.x,
                ctrl_rect.y,
                ctrl_rect.w,
                ctrl_rect.h,
                6.0 * s,
                0,
                1.0 * s,
                c(t.accent),
            );
        }

        {
            let ts = self.ts();
            if layout.label_w > 0.0 {
                l.text(
                    ts,
                    selector.label,
                    x,
                    base,
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    layout.label_w,
                );
            }
            if layout.btn_w > 0.0 {
                l.text(
                    ts,
                    PROFILE_PREV,
                    prev_rect.x + (prev_rect.w - prev_tw) / 2.0,
                    base,
                    FontStyle::UiSmall,
                    if prev_hover {
                        c(t.text_bright)
                    } else {
                        c(t.text_dim)
                    },
                    prev_rect.w,
                );
            }
            if layout.value_w > 0.0 {
                l.text(
                    ts,
                    &selector.value,
                    (x + layout.value_x).round(),
                    base,
                    FontStyle::UiSmall,
                    c(t.text_bright),
                    layout.value_w,
                );
            }
            if layout.btn_w > 0.0 {
                l.text(
                    ts,
                    PROFILE_NEXT,
                    next_rect.x + (next_rect.w - next_tw) / 2.0,
                    base,
                    FontStyle::UiSmall,
                    if next_hover {
                        c(t.text_bright)
                    } else {
                        c(t.text_dim)
                    },
                    next_rect.w,
                );
            }
        }

        if layout.ctrl_w > 0.0 {
            hits.push(HitBox {
                rect: ctrl_rect,
                hit: (selector.hit)(1),
                tooltip: None,
            });
        }
        if layout.btn_w > 0.0 {
            hits.push(HitBox {
                rect: prev_rect,
                hit: (selector.hit)(-1),
                tooltip: None,
            });
            hits.push(HitBox {
                rect: next_rect,
                hit: (selector.hit)(1),
                tooltip: None,
            });
        }
        layout.total_w
    }

    fn draw_modal_toggle(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        row: Rect,
        toggle: &ToggleRow,
        focused: bool,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        let (ui_a, ui_lh, small_a, small_lh) = {
            let ts = self.ts();
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            (ua, ulh, sa, slh)
        };
        let inner = TOGGLE_INNER_PAD * s;
        let hover = self.hovered(row);
        if focused {
            l.bordered(
                row.x,
                row.y,
                row.w,
                row.h,
                8.0 * s,
                c(t.hover_bg),
                1.0 * s,
                c(t.accent),
            );
        } else if hover {
            l.rounded(row.x, row.y, row.w, row.h, 8.0 * s, c(t.hover_bg));
        }

        let sw_w = SW_W * s;
        let sw_h = SW_H * s;
        let knob_d = KNOB_D * s;
        let knob_m = KNOB_MARGIN * s;
        let sw_x = (row.right() - inner - sw_w).round();
        let sw_y = (row.y + (row.h - sw_h) / 2.0).round();
        l.rounded(
            sw_x,
            sw_y,
            sw_w,
            sw_h,
            10.0 * s,
            if toggle.on {
                c(t.accent)
            } else {
                ca(t.text_dim, 0.4)
            },
        );
        let knob_x = if toggle.on {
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

        let text_x = row.x + inner;
        let text_max_w = (sw_x - 12.0 * s - text_x).max(0.0);
        let text_gap = 2.0 * s;
        let block_h = ui_lh + text_gap + small_lh;
        let top_y = row.y + (row.h - block_h) / 2.0;
        {
            let ts = self.ts();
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
            hit: Hit::TaskModalToggle(toggle.which),
            tooltip: None,
        });
    }

    fn draw_modal_profile(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        row: Rect,
        option: &ProfileOption,
        focused: bool,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        let (ui_a, ui_lh, small_a, small_lh, label_w, prev_w, next_w) = {
            let ts = self.ts();
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let lw = ts.measure(&option.label, FontStyle::Ui);
            let pw = ts.measure(PROFILE_PREV, FontStyle::Ui);
            let nw = ts.measure(PROFILE_NEXT, FontStyle::Ui);
            (ua, ulh, sa, slh, lw, pw, nw)
        };
        let inner = TOGGLE_INNER_PAD * s;
        let hover = self.hovered(row);
        if focused {
            l.bordered(
                row.x,
                row.y,
                row.w,
                row.h,
                8.0 * s,
                c(t.hover_bg),
                1.0 * s,
                c(t.accent),
            );
        } else if hover {
            l.rounded(row.x, row.y, row.w, row.h, 8.0 * s, c(t.hover_bg));
        }

        let ctrl_h = (PROFILE_CTRL_H * s).max(ui_lh + 6.0 * s).round();
        let ctrl_y = (row.y + (row.h - ctrl_h) / 2.0).round();
        let btn_w = (PROFILE_BTN_W * s).round();
        let gap = (PROFILE_GAP * s).round();
        let right_x = (row.right() - inner).round();
        let max_name_w = (PROFILE_NAME_MAX_W * s)
            .min((row.w - 2.0 * inner - 2.0 * btn_w - 2.0 * gap - 120.0 * s).max(0.0));
        let name_w = label_w.min(max_name_w).max(0.0);
        let next_rect = Rect::new((right_x - btn_w).round(), ctrl_y, btn_w, ctrl_h);
        let name_x = (next_rect.x - gap - name_w).round();
        let prev_rect = Rect::new((name_x - gap - btn_w).round(), ctrl_y, btn_w, ctrl_h);
        let ctrl_base = (ctrl_y + (ctrl_h - ui_lh) / 2.0 + ui_a).round();

        let prev_hover = self.hovered(prev_rect);
        let next_hover = self.hovered(next_rect);
        if prev_hover {
            l.rounded(
                prev_rect.x,
                prev_rect.y,
                prev_rect.w,
                prev_rect.h,
                6.0 * s,
                ca(t.text_bright, 0.10),
            );
        }
        if next_hover {
            l.rounded(
                next_rect.x,
                next_rect.y,
                next_rect.w,
                next_rect.h,
                6.0 * s,
                ca(t.text_bright, 0.10),
            );
        }

        let text_x = row.x + inner;
        let text_max_w = (prev_rect.x - 12.0 * s - text_x).max(0.0);
        let text_gap = 2.0 * s;
        let block_h = ui_lh + text_gap + small_lh;
        let top_y = row.y + (row.h - block_h) / 2.0;
        {
            let ts = self.ts();
            l.text(
                ts,
                PROFILE_LABEL,
                text_x,
                (top_y + ui_a).round(),
                FontStyle::Ui,
                c(t.text_bright),
                text_max_w,
            );
            l.text(
                ts,
                &option.detail,
                text_x,
                (top_y + ui_lh + text_gap + small_a).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                text_max_w,
            );
            l.text(
                ts,
                PROFILE_PREV,
                prev_rect.x + (prev_rect.w - prev_w) / 2.0,
                ctrl_base,
                FontStyle::Ui,
                if prev_hover {
                    c(t.text_bright)
                } else {
                    c(t.text_dim)
                },
                prev_rect.w,
            );
            l.text(
                ts,
                &option.label,
                name_x,
                ctrl_base,
                FontStyle::Ui,
                c(t.text_bright),
                name_w + 1.0,
            );
            l.text(
                ts,
                PROFILE_NEXT,
                next_rect.x + (next_rect.w - next_w) / 2.0,
                ctrl_base,
                FontStyle::Ui,
                if next_hover {
                    c(t.text_bright)
                } else {
                    c(t.text_dim)
                },
                next_rect.w,
            );
        }

        hits.push(HitBox {
            rect: row,
            hit: Hit::TaskModalProfile(1),
            tooltip: None,
        });
        hits.push(HitBox {
            rect: prev_rect,
            hit: Hit::TaskModalProfile(-1),
            tooltip: None,
        });
        hits.push(HitBox {
            rect: next_rect,
            hit: Hit::TaskModalProfile(1),
            tooltip: None,
        });
    }

    pub(super) fn draw_task_modal(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>) {
        let Some(modal) = self.task_modal.as_ref() else {
            return;
        };
        let focus = modal.focus;
        let target_ws = modal.workspace;
        let shows_projects = modal.shows_projects();
        let kind_selector = Selector {
            label: KIND_LABEL,
            value: kind_label(modal.kind).to_string(),
            hit: Hit::TaskModalKind,
        };
        let modal_title = if modal.adjusting.is_some() {
            ADJUST_MODAL_TITLE
        } else if modal.edit.is_some() {
            EDIT_MODAL_TITLE
        } else {
            MODAL_TITLE
        };
        let submit_label = if modal.edit.is_some() {
            SAVE_LABEL
        } else {
            CREATE_LABEL
        };
        let worktree_toggle = ToggleRow {
            which: ModalFocus::Worktree,
            label: WORKTREE_LABEL,
            help: if modal.use_worktree {
                WORKTREE_ON_HELP
            } else {
                WORKTREE_OFF_HELP
            },
            on: modal.use_worktree,
        };
        let profile_option = modal
            .shows_profile()
            .then(|| modal.profiles.get(modal.profile).cloned())
            .flatten();
        let launch_toggle = ToggleRow {
            which: ModalFocus::Launch,
            label: LAUNCH_LABEL,
            help: LAUNCH_HELP,
            on: modal.launch_now,
        };
        let title_text = modal.title.text().to_string();
        let title_cursor = modal.title.cursor();
        let title_all_selected = modal.title.is_all_selected();
        let mut desc = modal.description.clone();
        let prev_desc_scroll = modal.description_scroll;

        let s = self.scale;
        let (win_w, win_h) = (self.size.0 as f32, self.size.1 as f32);
        let t = self.theme.clone();
        let project_name = match target_ws {
            Some(id) => self
                .session
                .workspaces
                .iter()
                .find(|w| w.id == id)
                .map(|w| w.name.clone()),
            None => self.session.active_workspace().map(|w| w.name.clone()),
        }
        .unwrap_or_default();
        let title_preedit = if focus == ModalFocus::Title {
            self.preedit.clone()
        } else {
            None
        };
        if focus == ModalFocus::Description
            && let Some(pre) = self.preedit.as_deref()
        {
            desc.insert(pre);
        }

        l.rect(0.0, 0.0, win_w, win_h, ca(BACKDROP_BG, 0.45));
        hits.push(HitBox {
            rect: Rect::new(0.0, 0.0, win_w, win_h),
            hit: Hit::TaskModalBackdrop,
            tooltip: None,
        });

        let (hdr_a, hdr_lh, ui_a, ui_lh, small_a, small_lh, esc_w, cancel_tw, create_tw) = {
            let ts = self.ts();
            let (ha, hlh) = ts.ui_line(FontStyle::UiBold);
            let (ua, ulh) = ts.ui_line(FontStyle::Ui);
            let (sa, slh) = ts.ui_line(FontStyle::UiSmall);
            let ew = ts.measure("esc", FontStyle::UiSmall);
            let cw = ts.measure(CANCEL_LABEL, FontStyle::UiSmall);
            let crw = ts.measure(submit_label, FontStyle::UiSmallBold);
            (ha, hlh, ua, ulh, sa, slh, ew, cw, crw)
        };

        let pad = PAD * s;
        let field_pad_x = FIELD_PAD_X * s;
        let field_pad_y = FIELD_PAD_Y * s;
        let label_gap = LABEL_GAP * s;
        let section_gap = SECTION_GAP * s;
        let sep_h = (1.0 * s).max(1.0);
        let selector_h = selector_row_h(s, small_lh);
        let header_h = pad + hdr_lh + SELECTOR_TOP_GAP * s + selector_h + HEADER_GAP * s;
        let title_h = (TITLE_FIELD_H * s).max(ui_lh + 12.0 * s).round();
        let toggle_h = (TOGGLE_H * s).max(ui_lh + small_lh + 14.0 * s).round();
        let btn_h = (BTN_H * s).round();
        let footer_h =
            FOOTER_GAP_TOP * s + sep_h + FOOTER_PAD_TOP * s + btn_h + FOOTER_PAD_BOTTOM * s;

        let win_w_pt = win_w / s;
        let card_w = (CARD_MAX_W.min(win_w_pt - 2.0 * CARD_MARGIN_X).max(1.0) * s).round();
        let content_w = (card_w - 2.0 * pad).max(1.0);
        let desc_inner_w = (content_w - 2.0 * field_pad_x).max(1.0);
        let (desc_rows, desc_cursor_row, desc_cursor_x) = {
            let ts = RefCell::new(self.ts());
            let measure = |text: &str| ts.borrow_mut().measure(text, FontStyle::Ui);
            let rows = desc.layout(desc_inner_w, measure);
            let (crow, cx) = desc.cursor_position(&rows, measure);
            (rows, crow, cx)
        };
        let option_rows = 2 + usize::from(profile_option.is_some());
        let fixed_h = header_h
            + small_lh
            + label_gap
            + title_h
            + section_gap
            + small_lh
            + label_gap
            + 2.0 * field_pad_y
            + section_gap
            + option_rows as f32 * toggle_h
            + footer_h;
        let max_h = win_h - 2.0 * CARD_MARGIN_Y * s;
        let visible_desc_rows =
            description_rows(desc_rows.len()).min(rows_that_fit(max_h - fixed_h, ui_lh));
        let desc_scroll = scroll_top(
            desc_rows.len(),
            visible_desc_rows,
            desc_cursor_row,
            prev_desc_scroll,
        );
        if let Some(modal) = self.task_modal.as_mut() {
            modal.description_width = desc_inner_w;
            modal.description_scroll = desc_scroll;
        }
        let desc_h = (visible_desc_rows as f32 * ui_lh + 2.0 * field_pad_y).round();

        let card_h = (fixed_h + visible_desc_rows as f32 * ui_lh).round();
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
            hit: Hit::TaskModalCard,
            tooltip: None,
        });

        let hdr_y = card.y + pad;
        let title_max_w = (content_w - esc_w - 12.0 * s).max(0.0);
        {
            let ts = self.ts();
            l.text(
                ts,
                modal_title,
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
        let line_x = card.x + pad;
        let line_y = (hdr_y + hdr_lh + SELECTOR_TOP_GAP * s).round();
        let line_w = content_w.floor();
        let item_gap = (HEADER_ITEM_GAP * s).round();
        let kind_w = self.modal_selector_layout(&kind_selector, line_w).total_w;
        let project_room = header_project_room(line_w, kind_w, item_gap);
        let project_w = if shows_projects {
            let selector = Selector {
                label: PROJECT_LABEL,
                value: project_name,
                hit: Hit::TaskModalProject,
            };
            self.draw_modal_selector(
                l,
                hits,
                (line_x, line_y),
                project_room,
                &selector,
                focus == ModalFocus::Project,
            )
        } else {
            let ts = self.ts();
            let name_w = ts
                .measure(&project_name, FontStyle::UiSmall)
                .ceil()
                .min(project_room);
            if name_w > 0.0 {
                l.text(
                    ts,
                    &project_name,
                    line_x,
                    (line_y + (selector_h - small_lh) / 2.0 + small_a).round(),
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    name_w,
                );
            }
            name_w
        };
        let kind_x = header_kind_offset(project_w, item_gap);
        self.draw_modal_selector(
            l,
            hits,
            (line_x + kind_x, line_y),
            line_w - kind_x,
            &kind_selector,
            focus == ModalFocus::Kind,
        );

        let mut y = (card.y + header_h).round();

        {
            let ts = self.ts();
            l.text(
                ts,
                TITLE_LABEL,
                card.x + pad,
                (y + small_a).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                content_w,
            );
        }
        let title_r = Rect::new(
            card.x + pad,
            (y + small_lh + label_gap).round(),
            content_w,
            title_h,
        );
        let title_focused = focus == ModalFocus::Title;
        l.bordered(
            title_r.x,
            title_r.y,
            title_r.w,
            title_r.h,
            7.0 * s,
            c(t.term_bg),
            1.0 * s,
            if title_focused {
                c(t.accent)
            } else {
                c(t.border)
            },
        );
        {
            let text_x = title_r.x + field_pad_x;
            let inner_w = (title_r.w - 2.0 * field_pad_x).max(1.0);
            let baseline = (title_r.y + (title_r.h - ui_lh) / 2.0 + ui_a).round();
            let caret_h = (ui_lh + 2.0 * s).min(title_r.h - 10.0 * s).max(1.0);
            let caret_y = (title_r.y + (title_r.h - caret_h) / 2.0).round();

            let mut composed = title_text;
            let mut caret = title_cursor.min(composed.len());
            if let Some(pre) = &title_preedit {
                composed.insert_str(caret, pre);
                caret += pre.len();
            }

            if composed.is_empty() {
                let ts = self.ts();
                l.text(
                    ts,
                    TITLE_PLACEHOLDER,
                    text_x,
                    baseline,
                    FontStyle::Ui,
                    c(t.text_dim),
                    inner_w,
                );
                if title_focused {
                    l.rect(
                        text_x.round(),
                        caret_y,
                        (1.5 * s).max(1.0),
                        caret_h,
                        c(t.accent),
                    );
                }
            } else if title_focused {
                let ts = self.ts();
                let (vis, caret_x) =
                    slice_around_cursor(ts, &composed, caret, (inner_w - 2.0 * s).max(1.0));
                if title_all_selected && !vis.is_empty() && title_preedit.is_none() {
                    let sw = ts.measure(vis, FontStyle::Ui).min(inner_w);
                    l.rounded(
                        text_x - 1.0 * s,
                        caret_y,
                        sw + 2.0 * s,
                        caret_h,
                        3.0 * s,
                        ca(t.accent, 0.28),
                    );
                }
                let mut pen = text_x;
                for ch in vis.chars() {
                    let Some(g) = ts.glyph(ch, FontStyle::Ui) else {
                        continue;
                    };
                    if pen + g.advance > text_x + inner_w {
                        break;
                    }
                    l.glyph(&g, pen, baseline, c(t.text_bright));
                    pen += g.advance;
                }
                let cx = (text_x + caret_x.min((inner_w - 1.0 * s).max(0.0))).round();
                l.rect(cx, caret_y, (1.5 * s).max(1.0), caret_h, c(t.accent));
            } else {
                let ts = self.ts();
                l.text(
                    ts,
                    &composed,
                    text_x,
                    baseline,
                    FontStyle::Ui,
                    c(t.text_bright),
                    inner_w,
                );
            }
        }
        hits.push(HitBox {
            rect: title_r,
            hit: Hit::TaskModalField(ModalFocus::Title),
            tooltip: None,
        });

        y = (title_r.bottom() + section_gap).round();

        {
            let ts = self.ts();
            l.text(
                ts,
                DESC_LABEL,
                card.x + pad,
                (y + small_a).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                content_w,
            );
        }
        let desc_r = Rect::new(
            card.x + pad,
            (y + small_lh + label_gap).round(),
            content_w,
            desc_h,
        );
        let desc_focused = focus == ModalFocus::Description;
        l.bordered(
            desc_r.x,
            desc_r.y,
            desc_r.w,
            desc_r.h,
            7.0 * s,
            c(t.term_bg),
            1.0 * s,
            if desc_focused {
                c(t.accent)
            } else {
                c(t.border)
            },
        );
        {
            let text_x = desc_r.x + field_pad_x;
            let text_y = desc_r.y + field_pad_y;
            let row_h = ui_lh.round().max(1.0);
            let ts = self.ts();
            if desc.text().is_empty() {
                l.text(
                    ts,
                    DESC_PLACEHOLDER,
                    text_x,
                    (text_y + ui_a).round(),
                    FontStyle::Ui,
                    c(t.text_dim),
                    desc_inner_w,
                );
            } else {
                for (vis_idx, row) in desc_rows
                    .iter()
                    .skip(desc_scroll)
                    .take(visible_desc_rows)
                    .enumerate()
                {
                    let slice = row.slice(desc.text());
                    if slice.is_empty() {
                        continue;
                    }
                    let row_y = text_y + vis_idx as f32 * ui_lh;
                    if desc_focused && desc.is_all_selected() {
                        let sw = ts.measure(slice, FontStyle::Ui).min(desc_inner_w);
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
                        desc_inner_w + 1.0,
                    );
                }
            }
            if desc_focused
                && desc_cursor_row >= desc_scroll
                && desc_cursor_row < desc_scroll + visible_desc_rows
            {
                let caret_y = (text_y + (desc_cursor_row - desc_scroll) as f32 * ui_lh).round();
                let cx = (text_x + desc_cursor_x.min((desc_inner_w - 1.0 * s).max(0.0))).round();
                l.rect(cx, caret_y, (1.5 * s).max(1.0), row_h, c(t.accent));
            }
        }
        hits.push(HitBox {
            rect: desc_r,
            hit: Hit::TaskModalField(ModalFocus::Description),
            tooltip: None,
        });

        y = (desc_r.bottom() + section_gap).round();

        let row_inset = (pad - TOGGLE_INNER_PAD * s).max(0.0);
        let row_w = card.w - 2.0 * row_inset;
        let worktree_row = Rect::new(card.x + row_inset, y, row_w, toggle_h);
        self.draw_modal_toggle(
            l,
            hits,
            worktree_row,
            &worktree_toggle,
            focus == ModalFocus::Worktree,
        );
        y = worktree_row.bottom();
        if let Some(option) = &profile_option {
            let profile_row = Rect::new(card.x + row_inset, y, row_w, toggle_h);
            self.draw_modal_profile(l, hits, profile_row, option, focus == ModalFocus::Profile);
            y = profile_row.bottom();
        }
        let launch_row = Rect::new(card.x + row_inset, y, row_w, toggle_h);
        self.draw_modal_toggle(
            l,
            hits,
            launch_row,
            &launch_toggle,
            focus == ModalFocus::Launch,
        );
        y = launch_row.bottom();

        let sep_y = (y + FOOTER_GAP_TOP * s).round();
        l.rect(
            card.x + 1.0 * s,
            sep_y,
            card.w - 2.0 * s,
            sep_h,
            c(t.border),
        );

        let create_w = (create_tw + 28.0 * s).round();
        let cancel_w = (cancel_tw + 24.0 * s).round();
        let btn_y = (sep_y + sep_h + FOOTER_PAD_TOP * s).round();
        let create_r = Rect::new(
            (card.right() - pad - create_w).round(),
            btn_y,
            create_w,
            btn_h,
        );
        let cancel_r = Rect::new(
            (create_r.x - BTN_GAP * s - cancel_w).round(),
            btn_y,
            cancel_w,
            btn_h,
        );

        let cancel_focused = focus == ModalFocus::Cancel;
        let cancel_hover = self.hovered(cancel_r);
        let cancel_fill = if cancel_hover || cancel_focused {
            c(t.hover_bg)
        } else {
            0
        };
        let cancel_border = if cancel_focused {
            c(t.accent)
        } else {
            c(t.border)
        };
        l.bordered(
            cancel_r.x,
            cancel_r.y,
            cancel_r.w,
            cancel_r.h,
            6.0 * s,
            cancel_fill,
            1.0 * s,
            cancel_border,
        );

        let create_focused = focus == ModalFocus::Create;
        let create_hover = self.hovered(create_r);
        let create_fill = ca(
            t.accent,
            if create_hover || create_focused {
                0.32
            } else {
                0.20
            },
        );
        let create_border = if create_focused {
            c(t.accent)
        } else {
            ca(t.accent, 0.55)
        };
        l.bordered(
            create_r.x,
            create_r.y,
            create_r.w,
            create_r.h,
            6.0 * s,
            create_fill,
            if create_focused { 1.5 * s } else { 1.0 * s },
            create_border,
        );

        let btn_base = (btn_y + (btn_h - small_lh) / 2.0 + small_a).round();
        {
            let ts = self.ts();
            l.text(
                ts,
                CANCEL_LABEL,
                cancel_r.x + (cancel_r.w - cancel_tw) / 2.0,
                btn_base,
                FontStyle::UiSmall,
                c(t.text_bright),
                cancel_r.w,
            );
            l.text(
                ts,
                submit_label,
                create_r.x + (create_r.w - create_tw) / 2.0,
                btn_base,
                FontStyle::UiSmallBold,
                c(t.text_bright),
                create_r.w,
            );
        }
        hits.push(HitBox {
            rect: cancel_r,
            hit: Hit::TaskModalCancel,
            tooltip: None,
        });
        hits.push(HitBox {
            rect: create_r,
            hit: Hit::TaskModalCreate,
            tooltip: None,
        });
    }
}

pub(super) fn rows_that_fit(room: f32, row_h: f32) -> usize {
    ((room / row_h.max(1.0)).floor().max(0.0) as usize).max(DESC_FIT_ROWS)
}

fn description_rows(rows: usize) -> usize {
    rows.clamp(DESC_MIN_ROWS, DESC_MAX_ROWS)
}

pub(super) fn scroll_top(
    total_rows: usize,
    visible_rows: usize,
    cursor_row: usize,
    prev_scroll: usize,
) -> usize {
    if visible_rows == 0 || total_rows <= visible_rows {
        return 0;
    }
    let max_scroll = total_rows - visible_rows;
    let cursor = cursor_row.min(total_rows - 1);
    let mut top = prev_scroll.min(max_scroll);
    if cursor < top {
        top = cursor;
    } else if cursor >= top + visible_rows {
        top = cursor + 1 - visible_rows;
    }
    top.min(max_scroll)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description_rows_acota_entre_minimo_y_maximo() {
        assert_eq!(description_rows(0), 6);
        assert_eq!(description_rows(6), 6);
        assert_eq!(description_rows(8), 8);
        assert_eq!(description_rows(10), 10);
        assert_eq!(description_rows(30), 10);
    }

    #[test]
    fn la_descripcion_cede_filas_si_la_ventana_es_baja() {
        assert_eq!(rows_that_fit(200.0, 18.0), 11);
        assert_eq!(rows_that_fit(80.0, 18.0), 4);
        assert_eq!(rows_that_fit(10.0, 18.0), 2);
        assert_eq!(rows_that_fit(-50.0, 18.0), 2);
    }

    #[test]
    fn scroll_top_lista_corta() {
        assert_eq!(scroll_top(0, 6, 0, 0), 0);
        assert_eq!(scroll_top(4, 6, 2, 3), 0);
        assert_eq!(scroll_top(6, 6, 5, 2), 0);
        assert_eq!(scroll_top(10, 10, 9, 4), 0);
        assert_eq!(scroll_top(10, 0, 5, 2), 0);
    }

    #[test]
    fn scroll_top_mantiene_o_ajusta_segun_cursor() {
        assert_eq!(scroll_top(20, 10, 7, 3), 3);
        assert_eq!(scroll_top(20, 10, 2, 5), 2);
        assert_eq!(scroll_top(20, 10, 0, 8), 0);
        assert_eq!(scroll_top(20, 10, 14, 2), 5);
        assert_eq!(scroll_top(20, 10, 19, 0), 10);
        assert_eq!(scroll_top(20, 10, 19, 10), 10);
        assert_eq!(scroll_top(12, 10, 5, 8), 2);
    }

    #[test]
    fn el_tipo_cabe_siempre_y_el_proyecto_es_el_que_se_corta() {
        let (kind_w, gap) = (120.0, 16.0);
        for (content_w, natural_w, project_w, kind_x) in [
            (480.0, 90.0, 90.0, 106.0),
            (480.0, 600.0, 344.0, 360.0),
            (200.0, 90.0, 64.0, 80.0),
            (130.0, 90.0, 0.0, 0.0),
            (480.0, 0.0, 0.0, 0.0),
        ] {
            let shown = header_project_room(content_w, kind_w, gap).min(natural_w);
            assert_eq!(shown, project_w);
            assert_eq!(header_kind_offset(shown, gap), kind_x);
            assert!(kind_x + kind_w <= content_w);
        }
    }

    #[test]
    fn selector_layout_nombre_corto_largo_y_max_w_estrecho() {
        let short = selector_layout(480.0, 50.0, 60.0, 180.0, 20.0, 6.0, 4.0);
        assert_eq!(short.label_w, 50.0);
        assert_eq!(short.btn_w, 20.0);
        assert_eq!(short.value_w, 60.0);
        assert_eq!(short.ctrl_x, 56.0);
        assert_eq!(short.value_x, 80.0);
        assert_eq!(short.next_x, 144.0);
        assert_eq!(short.ctrl_w, 108.0);
        assert_eq!(short.total_w, 164.0);

        let long = selector_layout(480.0, 50.0, 500.0, 180.0, 20.0, 6.0, 4.0);
        assert_eq!(long.value_w, 180.0);
        assert_eq!(long.btn_w, 20.0);
        assert!(long.next_x + long.btn_w <= 480.0);
        assert_eq!(long.total_w, 284.0);

        let tight_card = selector_layout(200.0, 50.0, 500.0, 180.0, 20.0, 6.0, 4.0);
        assert_eq!(tight_card.label_w, 50.0);
        assert_eq!(tight_card.btn_w, 20.0);
        assert_eq!(tight_card.value_w, 96.0);
        assert_eq!(tight_card.next_x + tight_card.btn_w, 200.0);
        assert_eq!(tight_card.total_w, 200.0);

        let narrower_than_arrows = selector_layout(30.0, 50.0, 60.0, 180.0, 20.0, 6.0, 4.0);
        assert!(narrower_than_arrows.label_w >= 0.0);
        assert!(narrower_than_arrows.btn_w >= 0.0);
        assert!(narrower_than_arrows.value_w >= 0.0);
        assert!(narrower_than_arrows.ctrl_w >= 0.0);
        assert!(narrower_than_arrows.total_w >= 0.0);
        assert!(narrower_than_arrows.total_w <= 30.0);
        assert_eq!(narrower_than_arrows.btn_w, 15.0);
        assert_eq!(narrower_than_arrows.value_w, 0.0);

        let negative_max = selector_layout(-10.0, 50.0, 60.0, 180.0, 20.0, 6.0, 4.0);
        assert_eq!(negative_max.label_w, 0.0);
        assert_eq!(negative_max.btn_w, 0.0);
        assert_eq!(negative_max.value_w, 0.0);
        assert_eq!(negative_max.ctrl_w, 0.0);
        assert_eq!(negative_max.total_w, 0.0);
    }
}
