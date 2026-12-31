use std::ops::Range;

use hw_core::files::split_name;
use hw_core::search::{FileHits, MAX_PER_FILE, SearchResults};
use hw_core::{Rect, Session, project_name};
use hw_render::{FontStyle, Layer};

use super::field::FieldText;
use super::picker::{clip_left, draw_marked};
use super::{Hit, HitBox, RADIUS, c, ca};
use crate::App;
use crate::editor::FilePlace;
use crate::search::{SearchRow, SearchScreen, SearchState};

const FOOTER_HINT: &str = "↑↓ elegir · ↩ abrir · ⌥⌘W palabra · ⌥⌘R regex · esc salir";
const SEARCHING: &str = "Buscando…";
const FIELD_PAD_X: f32 = 10.0;
const BUTTON_PAD_X: f32 = 6.0;
const BUTTON_GAP: f32 = 4.0;
const ROW_PAD_X: f32 = 8.0;
const FOLDER_GAP: f32 = 10.0;
const NUMBER_GAP: f32 = 12.0;
const FOOTER_GAP: f32 = 12.0;
const CHARS_BEFORE_MARK: usize = 8;

fn placeholder(place: &FilePlace, session: &Session) -> String {
    let title = place
        .task
        .and_then(|id| session.task(id))
        .map(|task| task.title.as_str())
        .filter(|title| !title.is_empty());
    match title {
        Some(title) => format!("Buscar en {title}"),
        None => format!("Buscar en {}", project_name(&place.root)),
    }
}

fn empty_text(state: &SearchState, regex: bool) -> String {
    match state {
        SearchState::Empty => "Escribe lo que buscas".to_string(),
        SearchState::NoGit => "Esta carpeta no está en un repositorio de Git".to_string(),
        SearchState::Searching => SEARCHING.to_string(),
        SearchState::Ready => "Sin resultados".to_string(),
        SearchState::Failed(reason) if regex => {
            format!("Expresión regular no válida: {reason}")
        }
        SearchState::Failed(reason) => format!("No se pudo buscar: {reason}"),
    }
}

fn count_label(found: &FileHits) -> String {
    if found.full() {
        format!("{MAX_PER_FILE}+")
    } else {
        found.hits.len().to_string()
    }
}

fn footer_count(state: &SearchState, results: &SearchResults) -> String {
    if *state == SearchState::Searching {
        return SEARCHING.to_string();
    }
    if results.total == 0 {
        return String::new();
    }
    let plural = |count: usize, one: &str, many: &str| {
        let noun = if count == 1 { one } else { many };
        format!("{count} {noun}")
    };
    let mut text = format!(
        "{} en {}",
        plural(results.total, "resultado", "resultados"),
        plural(results.files.len(), "archivo", "archivos")
    );
    if results.cut {
        text.push_str(" · hay más: afina la búsqueda");
    }
    text
}

fn visible_text(text: &str, marks: &[Range<usize>], max_chars: usize) -> (String, Vec<usize>) {
    let len = text.chars().count();
    let room = max_chars.saturating_sub(1);
    let from = match marks.first() {
        Some(first) if len > max_chars && first.end > room => first
            .start
            .saturating_sub(CHARS_BEFORE_MARK)
            .min(len.saturating_sub(room)),
        _ => 0,
    };
    let positions = marks.iter().cloned().flatten();
    if from == 0 {
        return (text.to_string(), positions.collect());
    }
    let mut visible = String::from("…");
    visible.extend(text.chars().skip(from));
    let shifted = positions
        .filter_map(|at| at.checked_sub(from).map(|at| at + 1))
        .collect();
    (visible, shifted)
}

impl App {
    pub(super) fn draw_search(&mut self, l: &mut Layer, hits: &mut Vec<HitBox>, main: Rect) {
        let Some(mut screen) = self.search.take() else {
            return;
        };
        self.draw_search_panel(l, hits, main, &mut screen);
        self.search = Some(screen);
    }

    fn draw_search_panel(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        area: Rect,
        screen: &mut SearchScreen,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        l.rounded(area.x, area.y, area.w, area.h, RADIUS * s, c(t.term_bg));
        hits.push(HitBox {
            rect: area,
            hit: Hit::SearchPanel,
            tooltip: None,
        });

        screen.caret = None;
        let pad = 12.0 * s;
        let x0 = (area.x + pad).round();
        let x1 = (area.right() - pad).round();
        let content_w = (x1 - x0).max(0.0);
        let y0 = (area.y + pad).round();
        if content_w <= 0.0 {
            return;
        }

        let ts = self.ts();
        let (ui_a, ui_lh) = ts.ui_line(FontStyle::Ui);
        let (bold_a, bold_lh) = ts.ui_line(FontStyle::UiBold);
        let (small_a, small_lh) = ts.ui_line(FontStyle::UiSmall);
        let cell = ts.metrics;

        let field = Rect::new(x0, y0, content_w, (ui_lh + 16.0 * s).round());
        self.draw_search_field(l, hits, field, screen);

        let list_y = field.bottom() + 8.0 * s;
        let row_h = (ui_lh + 8.0 * s).max(cell.height + 2.0 * s).round();
        let mut list_h = (area.bottom() - pad - list_y).max(0.0);
        let footer_h = small_lh + 8.0 * s;
        if list_h >= footer_h + row_h {
            list_h -= footer_h;
            let base = (area.bottom() - pad - small_lh + small_a).round();
            let count = footer_count(&screen.state, &screen.results);
            let ts = self.ts();
            let count_w = ts.measure(&count, FontStyle::UiSmall).min(content_w);
            l.text(
                ts,
                &count,
                (x1 - count_w).round(),
                base,
                FontStyle::UiSmall,
                c(t.text_dim),
                count_w + 1.0,
            );
            let hint_w = ts.measure(FOOTER_HINT, FontStyle::UiSmall);
            if hint_w + FOOTER_GAP * s + count_w <= content_w {
                l.text(
                    ts,
                    FOOTER_HINT,
                    x0,
                    base,
                    FontStyle::UiSmall,
                    c(t.text_dim),
                    hint_w + 1.0,
                );
            }
        }

        let capacity = (list_h / row_h).floor().max(0.0) as usize;
        let window = screen.window(capacity);
        let first = window.start;
        let left = x0 + ROW_PAD_X * s;
        let right = x1 - ROW_PAD_X * s;
        let total = screen.rows().len();
        if total == 0 {
            if capacity > 0 && right > left {
                l.text(
                    self.ts(),
                    &empty_text(&screen.state, screen.regex),
                    left,
                    (list_y + (row_h - ui_lh) / 2.0 + ui_a).round(),
                    FontStyle::Ui,
                    c(t.text_dim),
                    right - left,
                );
            }
            return;
        }

        let last_number = screen.rows()[window.clone()]
            .iter()
            .filter_map(|row| match *row {
                SearchRow::Hit { file, hit } => Some(screen.results.files[file].hits[hit].line),
                SearchRow::File(_) => None,
            })
            .max()
            .unwrap_or(0);
        let number_w = self
            .ts()
            .measure(&last_number.to_string(), FontStyle::UiSmall);
        let selected = screen.selected();
        let allow_hover = self.settings.is_none()
            && self.task_modal.is_none()
            && self.shortcuts.is_none()
            && self.picker.is_none();

        for (at, i) in window.enumerate() {
            let rect = Rect::new(x0, (list_y + at as f32 * row_h).round(), content_w, row_h);
            let small_base = (rect.y + (rect.h - small_lh) / 2.0 + small_a).round();
            match screen.rows()[i] {
                SearchRow::File(file) => {
                    let found = &screen.results.files[file];
                    let (folder, name) = split_name(&found.path);
                    let count = count_label(found);
                    let ts = self.ts();
                    let count_w = ts.measure(&count, FontStyle::UiSmall);
                    let text_right = right - count_w - FOLDER_GAP * s;
                    if text_right <= left {
                        continue;
                    }
                    l.text(
                        ts,
                        &count,
                        (right - count_w).round(),
                        small_base,
                        FontStyle::UiSmall,
                        c(t.text_dim),
                        count_w + 1.0,
                    );
                    let name_w = l.text(
                        ts,
                        name,
                        left,
                        (rect.y + (rect.h - bold_lh) / 2.0 + bold_a).round(),
                        FontStyle::UiBold,
                        c(t.text_bright),
                        text_right - left,
                    );
                    let folder_x = left + name_w + FOLDER_GAP * s;
                    let (clipped, _) = clip_left(folder, &[], text_right - folder_x, |text| {
                        ts.measure(text, FontStyle::UiSmall)
                    });
                    if !clipped.is_empty() {
                        l.text(
                            ts,
                            &clipped,
                            folder_x,
                            small_base,
                            FontStyle::UiSmall,
                            c(t.text_dim),
                            text_right - folder_x + 1.0,
                        );
                    }
                }
                SearchRow::Hit { file, hit } => {
                    if selected == Some(i) {
                        l.rounded(rect.x, rect.y, rect.w, rect.h, 6.0 * s, c(t.active_bg));
                    } else if allow_hover && self.hovered(rect) {
                        l.rounded(rect.x, rect.y, rect.w, rect.h, 6.0 * s, c(t.hover_bg));
                    }
                    hits.push(HitBox {
                        rect,
                        hit: Hit::SearchRow(i),
                        tooltip: None,
                    });
                    let found = &screen.results.files[file].hits[hit];
                    let number = found.line.to_string();
                    let text_x = (left + number_w + NUMBER_GAP * s).round();
                    let text_w = right - text_x;
                    if text_w <= 0.0 || cell.width <= 0.0 {
                        continue;
                    }
                    let ts = self.ts();
                    let own_w = ts.measure(&number, FontStyle::UiSmall);
                    l.text(
                        ts,
                        &number,
                        (left + number_w - own_w).round(),
                        small_base,
                        FontStyle::UiSmall,
                        c(t.text_dim),
                        own_w + 1.0,
                    );
                    let max_chars = (text_w / cell.width).floor() as usize;
                    let (text, marks) = visible_text(&found.text, &found.marks, max_chars);
                    draw_marked(
                        l,
                        ts,
                        &text,
                        &marks,
                        text_x,
                        (rect.y + (rect.h - cell.height) / 2.0 + cell.baseline).round(),
                        FontStyle::Regular,
                        c(t.text),
                        c(t.accent),
                        text_w,
                    );
                }
            }
        }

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

    fn draw_search_field(
        &mut self,
        l: &mut Layer,
        hits: &mut Vec<HitBox>,
        area: Rect,
        screen: &mut SearchScreen,
    ) {
        let s = self.scale;
        let t = self.theme.clone();
        l.bordered(
            area.x,
            area.y,
            area.w,
            area.h,
            7.0 * s,
            c(t.sidebar_bg),
            1.0 * s,
            c(t.border),
        );

        let (label_a, label_lh) = self.ts().ui_line(FontStyle::UiSmallBold);
        let button_h = (label_lh + 8.0 * s).min(area.h);
        let mut right = area.right() - BUTTON_PAD_X * s;
        for (label, active, hit, tooltip) in [
            (
                ".*",
                screen.regex,
                Hit::SearchRegex,
                "Expresión regular (⌥⌘R)",
            ),
            ("W", screen.word, Hit::SearchWord, "Palabra completa (⌥⌘W)"),
        ] {
            let label_w = self.ts().measure(label, FontStyle::UiSmallBold);
            let button_w = label_w + 2.0 * BUTTON_PAD_X * s;
            let button = Rect::new(
                (right - button_w).round(),
                (area.y + (area.h - button_h) / 2.0).round(),
                button_w,
                button_h,
            );
            if button.x <= area.x {
                break;
            }
            if active {
                l.rounded(
                    button.x,
                    button.y,
                    button.w,
                    button.h,
                    5.0 * s,
                    c(t.active_bg),
                );
            }
            l.text(
                self.ts(),
                label,
                button.x + BUTTON_PAD_X * s,
                (button.y + (button.h - label_lh) / 2.0 + label_a).round(),
                FontStyle::UiSmallBold,
                c(if active { t.accent } else { t.text_dim }),
                label_w + 1.0,
            );
            hits.push(HitBox {
                rect: button,
                hit,
                tooltip: Some(tooltip.to_string()),
            });
            right = button.x - BUTTON_GAP * s;
        }

        let text_x = area.x + FIELD_PAD_X * s;
        let text_w = (right - BUTTON_GAP * s - text_x).max(0.0);
        let owns_preedit = self.picker.is_none()
            && self.tab_edit.is_none()
            && self.settings.is_none()
            && self.task_modal.is_none();
        let preedit = self.preedit.clone().filter(|_| owns_preedit);
        let placeholder = placeholder(&screen.place, &self.session);
        screen.caret = self.draw_line_field(
            l,
            Rect::new(text_x, area.y, text_w, area.h),
            FieldText {
                line: &screen.line,
                preedit: preedit.as_deref(),
                placeholder: &placeholder,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use hw_core::WorkspaceId;
    use hw_core::search::LineHit;

    use super::*;

    fn found(count: usize) -> FileHits {
        FileHits {
            path: "a.rs".into(),
            hits: vec![
                LineHit {
                    line: 1,
                    text: "x".into(),
                    marks: Vec::new(),
                };
                count
            ],
        }
    }

    fn with_mark(text: &str, mark: Range<usize>, max_chars: usize) -> (String, Vec<usize>) {
        visible_text(text, std::slice::from_ref(&mark), max_chars)
    }

    fn marked(visible: &(String, Vec<usize>)) -> String {
        let chars: Vec<char> = visible.0.chars().collect();
        visible.1.iter().map(|&at| chars[at]).collect()
    }

    #[test]
    fn empty_text_explica_cada_estado() {
        let failed = SearchState::Failed("motivo".into());
        assert_eq!(
            empty_text(&SearchState::Empty, false),
            "Escribe lo que buscas"
        );
        assert_eq!(
            empty_text(&SearchState::NoGit, false),
            "Esta carpeta no está en un repositorio de Git"
        );
        assert_eq!(empty_text(&SearchState::Searching, true), "Buscando…");
        assert_eq!(empty_text(&SearchState::Ready, true), "Sin resultados");
        assert_eq!(
            empty_text(&failed, true),
            "Expresión regular no válida: motivo"
        );
        assert_eq!(empty_text(&failed, false), "No se pudo buscar: motivo");
    }

    #[test]
    fn footer_count_usa_singulares_y_avisa_si_hay_mas() {
        let results = |files: Vec<FileHits>, cut| SearchResults {
            total: files.iter().map(|file| file.hits.len()).sum(),
            files,
            cut,
        };
        let ready = SearchState::Ready;
        assert_eq!(
            footer_count(&ready, &results(vec![found(1)], false)),
            "1 resultado en 1 archivo"
        );
        assert_eq!(
            footer_count(&ready, &results(vec![found(2), found(3)], false)),
            "5 resultados en 2 archivos"
        );
        assert_eq!(
            footer_count(&ready, &results(vec![found(2)], true)),
            "2 resultados en 1 archivo · hay más: afina la búsqueda"
        );
        assert_eq!(footer_count(&ready, &SearchResults::default()), "");
        assert_eq!(
            footer_count(&SearchState::Searching, &results(vec![found(2)], true)),
            "Buscando…"
        );
        assert_eq!(
            footer_count(&SearchState::Empty, &SearchResults::default()),
            ""
        );
    }

    #[test]
    fn count_label_indica_el_tope_por_archivo() {
        assert_eq!(count_label(&found(1)), "1");
        assert_eq!(count_label(&found(MAX_PER_FILE - 1)), "199");
        assert_eq!(count_label(&found(MAX_PER_FILE)), "200+");
    }

    #[test]
    fn placeholder_nombra_la_tarea_o_el_proyecto() {
        let mut session = Session::new();
        session.add_workspace("/tmp/alfa".into());
        let id = session
            .add_task("Arreglar X".into(), String::new(), 1)
            .unwrap();
        let mut place = FilePlace {
            root: PathBuf::from("/tmp/alfa"),
            workspace: WorkspaceId(1),
            task: None,
        };
        assert_eq!(placeholder(&place, &session), "Buscar en alfa");
        place.task = Some(id);
        assert_eq!(placeholder(&place, &session), "Buscar en Arreglar X");
    }

    #[test]
    fn visible_text_deja_igual_lo_que_cabe_o_ya_muestra_la_coincidencia() {
        let short = visible_text("let ñu = 1;", &[4..6, 9..10], 11);
        assert_eq!(short, ("let ñu = 1;".to_string(), vec![4, 5, 9]));
        let long = "uno".to_string() + &"x".repeat(50);
        assert_eq!(
            visible_text(&long, &[0..3, 10..11], 20),
            (long.clone(), vec![0, 1, 2, 10])
        );
        assert_eq!(visible_text(&long, &[], 20), (long.clone(), Vec::new()));
        assert_eq!(visible_text("", &[], 0), (String::new(), Vec::new()));
    }

    #[test]
    fn visible_text_se_corre_hasta_la_primera_coincidencia() {
        let text = format!("{}uno{}uno", "ñ".repeat(40), "x".repeat(40));
        let shown = visible_text(&text, &[40..43, 83..86], 20);
        assert_eq!(
            shown.0,
            format!("…{}uno{}uno", "ñ".repeat(8), "x".repeat(40))
        );
        assert_eq!(marked(&shown), "unouno");

        let end = format!("{}uno", "x".repeat(40));
        let shown = with_mark(&end, 40..43, 20);
        assert_eq!(shown.0, format!("…{}uno", "x".repeat(16)));
        assert_eq!(shown.0.chars().count(), 20);
        assert_eq!(marked(&shown), "uno");
    }

    #[test]
    fn visible_text_muestra_una_coincidencia_justo_en_el_borde() {
        let text = format!("{}uno{}", "x".repeat(17), "y".repeat(30));
        let shown = with_mark(&text, 17..20, 20);
        assert_eq!(shown.0.chars().take(12).collect::<String>(), "…xxxxxxxxuno");
        assert_eq!(marked(&shown), "uno");

        let whole = "x".repeat(60);
        assert_eq!(with_mark(&whole, 0..60, 20).0, whole);
        for max in 0..3 {
            assert_eq!(marked(&with_mark(&text, 17..20, max)), "uno");
        }
    }
}
