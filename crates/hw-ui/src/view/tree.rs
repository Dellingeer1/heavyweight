use hw_core::Rect;
use hw_core::tree::RowKind;
use hw_render::{FontStyle, Layer};

use super::review::{kind_color, kind_letter};
use super::{Hit, HitBox, RADIUS, c, ca};
use crate::App;
use crate::tree::TreeScreen;

const FOOTER_HINT: &str = "→ abrir · ← cerrar · ↩ abrir en el editor · esc salir";
const LINK_MARK: &str = " →";
const INDENT: f32 = 16.0;
const ARROW_W: f32 = 14.0;
const MARK_GAP: f32 = 8.0;
const DOT_D: f32 = 5.0;

fn note_text(kind: RowKind) -> Option<&'static str> {
    match kind {
        RowKind::Loading => Some("Leyendo…"),
        RowKind::Empty => Some("Vacía"),
        RowKind::Failed => Some("No se pudo leer la carpeta"),
        RowKind::Cut => Some("Hay más de 5.000 elementos: se muestran los primeros"),
        RowKind::Folder { .. } | RowKind::File | RowKind::FolderLink => None,
    }
}

fn changes_label(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 archivo con cambios".to_string()),
        n => Some(format!("{n} archivos con cambios")),
    }
}

impl App {
    pub(super) fn draw_tree(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, main: Rect) {
        let Some(mut screen) = self.files_tree.take() else {
            return;
        };
        self.draw_tree_panel(l, hits, main, &mut screen);
        self.files_tree = Some(screen);
    }

    fn draw_tree_panel(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        area: Rect,
        screen: &mut TreeScreen,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        l.rounded(area.x, area.y, area.w, area.h, RADIUS * s, c(t.term_bg));
        hits.push(HitBox {
            rect: area,
            hit: Hit::TreePanel,
            tooltip: None,
        });

        let pad = 12.0 * s;
        let x0 = (area.x + pad).round();
        let x1 = (area.right() - pad).round();
        let content_w = (x1 - x0).max(0.0);
        let y0 = (area.y + pad).round();
        if content_w <= 0.0 {
            return;
        }

        let ts = self.ts();
        let (_, bold_lh) = ts.ui_line(FontStyle::UiBold);
        let (ui_a, ui_lh) = ts.ui_line(FontStyle::Ui);
        let (small_a, small_lh) = ts.ui_line(FontStyle::UiSmall);
        let (small_bold_a, small_bold_lh) = ts.ui_line(FontStyle::UiSmallBold);

        let hdr_h = bold_lh.max(small_lh);
        let hdr_base = (y0 + (hdr_h - small_lh) / 2.0 + small_a).round();
        let mut path_w = content_w;
        if let Some(label) = changes_label(screen.marks.len()) {
            let label_w = ts.measure(&label, FontStyle::UiSmall);
            if label_w + MARK_GAP * s <= content_w {
                let label_x = (x1 - label_w).round();
                l.text(
                    ts,
                    &label,
                    label_x,
                    hdr_base,
                    FontStyle::UiSmall,
                    c(t.accent),
                    label_w + 1.0,
                );
                path_w = (label_x - MARK_GAP * s - x0).max(0.0);
            }
        }
        l.text(
            ts,
            &hw_core::paths::tildify(&screen.place.root),
            x0,
            hdr_base,
            FontStyle::UiSmall,
            c(t.text_dim),
            path_w,
        );

        let sep_y = (y0 + hdr_h + 8.0 * s).round();
        l.rect(x0, sep_y, content_w, (1.0 * s).max(1.0), c(t.border));

        let list_y = sep_y + 8.0 * s;
        let row_h = (ui_lh + 8.0 * s).round();
        let mut list_h = (area.bottom() - pad - list_y).max(0.0);
        let footer_h = small_lh + 8.0 * s;
        if ts.measure(FOOTER_HINT, FontStyle::UiSmall) <= content_w && list_h >= footer_h + row_h {
            list_h -= footer_h;
            l.text(
                ts,
                FOOTER_HINT,
                x0,
                (area.bottom() - pad - small_lh + small_a).round(),
                FontStyle::UiSmall,
                c(t.text_dim),
                content_w + 1.0,
            );
        }

        let capacity = (list_h / row_h).floor().max(0.0) as usize;
        let window = screen.window(capacity);
        let first = window.start;
        let selected = screen.tree.selected();
        let allow_hover = self.settings.is_none()
            && self.task_modal.is_none()
            && self.shortcuts.is_none()
            && self.picker.is_none();

        for (at, i) in window.enumerate() {
            let row = &screen.tree.rows()[i];
            let rect = Rect::new(x0, (list_y + at as f32 * row_h).round(), content_w, row_h);
            let is_selected = selected == Some(i);
            if is_selected {
                l.rounded(rect.x, rect.y, rect.w, rect.h, 6.0 * s, c(t.active_bg));
            } else if row.selectable() && allow_hover && self.hovered(rect) {
                l.rounded(rect.x, rect.y, rect.w, rect.h, 6.0 * s, c(t.hover_bg));
            }

            let right = rect.right() - 8.0 * s;
            let arrow_x = rect.x + 8.0 * s + row.depth as f32 * INDENT * s;
            let name_x = (arrow_x + ARROW_W * s).round();
            let ui_base = (rect.y + (rect.h - ui_lh) / 2.0 + ui_a).round();
            let ts = self.ts();

            if let Some(note) = note_text(row.kind) {
                if right > name_x {
                    l.text(
                        ts,
                        note,
                        name_x,
                        ui_base,
                        FontStyle::Ui,
                        c(t.text_dim),
                        right - name_x,
                    );
                }
                continue;
            }

            let changed = match row.kind {
                RowKind::File => screen.marks.file(&row.path),
                _ => None,
            };
            let is_folder = matches!(row.kind, RowKind::Folder { .. });
            let dirty_folder = is_folder && screen.marks.folder(&row.path);
            let suffix_w = if let Some(kind) = changed {
                MARK_GAP * s + ts.measure(kind_letter(kind), FontStyle::UiSmallBold)
            } else if dirty_folder {
                (MARK_GAP + DOT_D) * s
            } else if row.kind == RowKind::FolderLink {
                ts.measure(LINK_MARK, FontStyle::Ui)
            } else {
                0.0
            };
            let name = if is_folder {
                format!("{}/", row.name())
            } else {
                row.name().to_string()
            };
            let name_avail = (right - name_x - suffix_w).max(0.0);
            let clipped = ts.measure(&name, FontStyle::Ui) > name_avail;
            hits.push(HitBox {
                rect,
                hit: Hit::TreeRow(i),
                tooltip: clipped.then(|| row.path.clone()),
            });
            if name_avail <= 0.0 {
                continue;
            }

            if let RowKind::Folder { open } = row.kind {
                l.text(
                    ts,
                    if open { "▾" } else { "▸" },
                    arrow_x,
                    ui_base,
                    FontStyle::Ui,
                    c(t.text_dim),
                    ARROW_W * s,
                );
            }
            let name_color = match changed {
                Some(kind) => kind_color(kind, &t),
                None if is_selected => t.text_bright,
                None => t.text,
            };
            let name_w = l.text(
                ts,
                &name,
                name_x,
                ui_base,
                FontStyle::Ui,
                c(name_color),
                name_avail,
            );
            let name_end = name_x + name_w;
            if let Some(kind) = changed {
                l.text(
                    ts,
                    kind_letter(kind),
                    (name_end + MARK_GAP * s).round(),
                    (rect.y + (rect.h - small_bold_lh) / 2.0 + small_bold_a).round(),
                    FontStyle::UiSmallBold,
                    c(kind_color(kind, &t)),
                    f32::INFINITY,
                );
            } else if dirty_folder {
                let d = DOT_D * s;
                l.rounded(
                    (name_end + MARK_GAP * s).round(),
                    (rect.y + (rect.h - d) / 2.0).round(),
                    d,
                    d,
                    d / 2.0,
                    c(t.accent),
                );
            } else if row.kind == RowKind::FolderLink {
                l.text(
                    ts,
                    LINK_MARK,
                    name_end,
                    ui_base,
                    FontStyle::Ui,
                    c(t.text_dim),
                    f32::INFINITY,
                );
            }
        }

        let total = screen.tree.rows().len();
        if capacity > 0 && total > capacity {
            let track_h = capacity as f32 * row_h;
            let max_top = (total - capacity) as f32;
            let thumb_h =
                (track_h * capacity as f32 / total as f32).clamp((24.0 * s).min(track_h), track_h);
            let thumb_y = list_y + (track_h - thumb_h) * (first as f32 / max_top);
            let bar_w = 3.0 * s;
            l.rounded(
                area.right() - 4.0 * s - bar_w,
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
    fn note_text_solo_para_filas_informativas() {
        assert_eq!(note_text(RowKind::Loading), Some("Leyendo…"));
        assert_eq!(note_text(RowKind::Empty), Some("Vacía"));
        assert_eq!(
            note_text(RowKind::Failed),
            Some("No se pudo leer la carpeta")
        );
        assert_eq!(
            note_text(RowKind::Cut),
            Some("Hay más de 5.000 elementos: se muestran los primeros")
        );
        for kind in [
            RowKind::Folder { open: true },
            RowKind::Folder { open: false },
            RowKind::File,
            RowKind::FolderLink,
        ] {
            assert_eq!(note_text(kind), None);
        }
    }

    #[test]
    fn changes_label_distingue_ninguno_uno_y_varios() {
        assert_eq!(changes_label(0), None);
        assert_eq!(changes_label(1).as_deref(), Some("1 archivo con cambios"));
        assert_eq!(
            changes_label(12).as_deref(),
            Some("12 archivos con cambios")
        );
    }
}
