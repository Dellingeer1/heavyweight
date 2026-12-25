use std::ops::Range;

use hw_core::diff::{DiffLine, FileDiff, Hunk, LineKind};

const MIN_COLS: usize = 8;
const TAB_WIDTH: usize = 4;
const NO_NEWLINE_NOTE: &str = "Sin salto de línea al final";
const TRUNCATED_NOTE: &str = "Diff cortado: el archivo tiene más cambios de los que se muestran";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowKind {
    Hunk,
    Context,
    Added,
    Removed,
    Note,
    Comment,
    CommentMinor,
    CommentSent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RowNote {
    pub at: Option<(usize, usize)>,
    pub label: String,
    pub text: String,
    pub sent: bool,
    pub minor: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VisualRow {
    pub kind: RowKind,
    pub hunk: usize,
    pub line: Option<usize>,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
    pub header: bool,
}

pub(crate) fn char_cols(ch: char) -> usize {
    if ch.is_control() {
        return 0;
    }
    match ch as u32 {
        0x0300..=0x036F | 0x200B..=0x200D | 0xFE00..=0xFE0F => 0,
        0x1100..=0x115F
        | 0x2E80..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1FAFF
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

pub(crate) fn visual_rows(diff: &FileDiff, cols: usize, notes: &[RowNote]) -> Vec<VisualRow> {
    let limit = cols.max(MIN_COLS);
    let mut rows = Vec::new();

    for note in notes {
        if note.at.is_none() {
            push_note_rows(&mut rows, 0, note, limit);
        }
    }

    for (hunk_idx, hunk) in diff.hunks.iter().enumerate() {
        rows.push(hunk_header_row(hunk_idx, hunk));
        for (line_idx, line) in hunk.lines.iter().enumerate() {
            push_line_rows(&mut rows, hunk_idx, line_idx, line, limit);
            for note in notes {
                if note.at == Some((hunk_idx, line_idx)) {
                    push_note_rows(&mut rows, hunk_idx, note, limit);
                }
            }
        }
    }

    if diff.truncated {
        rows.push(VisualRow {
            kind: RowKind::Note,
            hunk: diff.hunks.len().saturating_sub(1),
            line: None,
            old: None,
            new: None,
            text: TRUNCATED_NOTE.to_string(),
            header: false,
        });
    }

    rows
}

pub(crate) fn number_digits(diff: &FileDiff) -> usize {
    let mut max_line = 0u32;
    for hunk in &diff.hunks {
        for line in &hunk.lines {
            if let Some(n) = line.old_line {
                max_line = max_line.max(n);
            }
            if let Some(n) = line.new_line {
                max_line = max_line.max(n);
            }
        }
    }
    let mut digits = 1usize;
    let mut value = max_line;
    while value >= 10 {
        value /= 10;
        digits += 1;
    }
    digits.max(3)
}

#[derive(Debug, Default)]
pub(crate) struct RowScroll {
    top: usize,
    pending: f32,
    max: usize,
    capacity: usize,
}

impl RowScroll {
    pub(crate) fn by(&mut self, rows: f32) -> bool {
        if !rows.is_finite() {
            return false;
        }
        self.pending += rows;
        let prev = self.top;
        let whole = self.pending.trunc();
        if whole != 0.0 {
            self.pending -= whole;
            if whole > 0.0 {
                let delta = whole as usize;
                self.top = self.top.saturating_add(delta).min(self.max);
            } else {
                let delta = (-whole) as usize;
                self.top = self.top.saturating_sub(delta);
            }
        }
        if (self.top == 0 && self.pending < 0.0) || (self.top == self.max && self.pending > 0.0) {
            self.pending = 0.0;
        }
        self.top != prev
    }

    pub(crate) fn to(&mut self, top: usize) -> bool {
        let next = top.min(self.max);
        self.pending = 0.0;
        let changed = next != self.top;
        self.top = next;
        changed
    }

    pub(crate) fn reset(&mut self) {
        self.top = 0;
        self.pending = 0.0;
    }

    pub(crate) fn window(&mut self, total: usize, capacity: usize) -> Range<usize> {
        self.capacity = capacity;
        self.max = total.saturating_sub(capacity);
        if self.top > self.max {
            self.top = self.max;
            self.pending = 0.0;
        }
        let end = self.top.saturating_add(capacity).min(total);
        self.top..end
    }

    pub(crate) fn page(&self) -> usize {
        self.capacity.saturating_sub(1).max(1)
    }

    #[cfg(test)]
    pub(crate) fn top(&self) -> usize {
        self.top
    }
}

fn hunk_header_row(hunk_idx: usize, hunk: &Hunk) -> VisualRow {
    let mut text = format!(
        "@@ -{},{} +{},{} @@",
        hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
    );
    if !hunk.section.is_empty() {
        text.push(' ');
        text.push_str(&hunk.section);
    }
    VisualRow {
        kind: RowKind::Hunk,
        hunk: hunk_idx,
        line: None,
        old: None,
        new: None,
        text,
        header: false,
    }
}

fn push_line_rows(
    rows: &mut Vec<VisualRow>,
    hunk_idx: usize,
    line_idx: usize,
    line: &DiffLine,
    limit: usize,
) {
    let kind = match line.kind {
        LineKind::Context => RowKind::Context,
        LineKind::Added => RowKind::Added,
        LineKind::Removed => RowKind::Removed,
    };
    let prepared = prepare_text(&line.text);
    let chunks = wrap_text(&prepared, limit);
    for (chunk_idx, text) in chunks.into_iter().enumerate() {
        let (old, new) = if chunk_idx == 0 {
            (line.old_line, line.new_line)
        } else {
            (None, None)
        };
        rows.push(VisualRow {
            kind,
            hunk: hunk_idx,
            line: Some(line_idx),
            old,
            new,
            text,
            header: false,
        });
    }
    if line.no_newline {
        rows.push(VisualRow {
            kind: RowKind::Note,
            hunk: hunk_idx,
            line: Some(line_idx),
            old: None,
            new: None,
            text: NO_NEWLINE_NOTE.to_string(),
            header: false,
        });
    }
}

fn push_note_rows(rows: &mut Vec<VisualRow>, hunk_idx: usize, note: &RowNote, limit: usize) {
    let kind = if note.sent {
        RowKind::CommentSent
    } else if note.minor {
        RowKind::CommentMinor
    } else {
        RowKind::Comment
    };
    rows.push(VisualRow {
        kind,
        hunk: hunk_idx,
        line: None,
        old: None,
        new: None,
        text: note.label.clone(),
        header: true,
    });
    for raw_line in note.text.split('\n') {
        let prepared = prepare_text(raw_line);
        for chunk in wrap_text(&prepared, limit) {
            rows.push(VisualRow {
                kind,
                hunk: hunk_idx,
                line: None,
                old: None,
                new: None,
                text: chunk,
                header: false,
            });
        }
    }
}

fn prepare_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut col = 0usize;
    for ch in raw.chars() {
        if ch == '\t' {
            let spaces = TAB_WIDTH - (col % TAB_WIDTH);
            for _ in 0..spaces {
                out.push(' ');
            }
            col += spaces;
        } else if !ch.is_control() {
            out.push(ch);
            col += char_cols(ch);
        }
    }
    out
}

fn wrap_text(text: &str, limit: usize) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }
    let leading_spaces = text.bytes().take_while(|&b| b == b' ').count();
    let cont_indent = if leading_spaces == text.len() {
        0
    } else {
        (leading_spaces + 2).min(limit / 2)
    };
    let mut chunks = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let indent = if chunks.is_empty() { 0 } else { cont_indent };
        let avail = limit.saturating_sub(indent);
        let split_at = find_wrap_split(rest, avail);
        let (piece, tail) = rest.split_at(split_at);
        if indent > 0 {
            let mut line = String::with_capacity(indent + piece.len());
            for _ in 0..indent {
                line.push(' ');
            }
            line.push_str(piece);
            chunks.push(line);
        } else {
            chunks.push(piece.to_string());
        }
        rest = tail;
    }
    chunks
}

fn find_wrap_split(text: &str, avail: usize) -> usize {
    let mut width = 0usize;
    let mut seen_visible = false;
    let mut last_space_end = None;
    for (idx, ch) in text.char_indices() {
        let ch_width = char_cols(ch);
        if ch_width > 0 && width + ch_width > avail && idx > 0 {
            return last_space_end.unwrap_or(idx);
        }
        width += ch_width;
        if ch == ' ' {
            if seen_visible {
                last_space_end = Some(idx + ch.len_utf8());
            }
        } else if ch_width > 0 {
            seen_visible = true;
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff_line(
        kind: LineKind,
        old_line: Option<u32>,
        new_line: Option<u32>,
        text: &str,
        no_newline: bool,
    ) -> DiffLine {
        DiffLine {
            kind,
            old_line,
            new_line,
            text: text.to_string(),
            no_newline,
        }
    }

    fn single_hunk_diff(section: &str, lines: Vec<DiffLine>, truncated: bool) -> FileDiff {
        FileDiff {
            hunks: vec![Hunk {
                old_start: 10,
                old_count: 2,
                new_start: 12,
                new_count: 3,
                section: section.to_string(),
                lines,
            }],
            binary: false,
            truncated,
        }
    }

    #[test]
    fn encabezado_con_y_sin_seccion() {
        let diff = FileDiff {
            hunks: vec![
                Hunk {
                    old_start: 1,
                    old_count: 2,
                    new_start: 1,
                    new_count: 3,
                    section: "fn ejemplo()".to_string(),
                    lines: Vec::new(),
                },
                Hunk {
                    old_start: 20,
                    old_count: 1,
                    new_start: 21,
                    new_count: 1,
                    section: String::new(),
                    lines: Vec::new(),
                },
            ],
            binary: false,
            truncated: false,
        };

        let rows = visual_rows(&diff, 8, &[]);
        assert_eq!(
            rows,
            vec![
                VisualRow {
                    kind: RowKind::Hunk,
                    hunk: 0,
                    line: None,
                    old: None,
                    new: None,
                    text: "@@ -1,2 +1,3 @@ fn ejemplo()".to_string(),
                    header: false,
                },
                VisualRow {
                    kind: RowKind::Hunk,
                    hunk: 1,
                    line: None,
                    old: None,
                    new: None,
                    text: "@@ -20,1 +21,1 @@".to_string(),
                    header: false,
                },
            ]
        );
    }

    #[test]
    fn numeracion_solo_en_el_primer_trozo() {
        let diff = single_hunk_diff(
            "",
            vec![diff_line(
                LineKind::Context,
                Some(10),
                Some(12),
                "0123456789abcdef",
                false,
            )],
            false,
        );

        let rows = visual_rows(&diff, 8, &[]);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1].kind, RowKind::Context);
        assert_eq!(rows[1].hunk, 0);
        assert_eq!(rows[1].line, Some(0));
        assert_eq!(rows[1].old, Some(10));
        assert_eq!(rows[1].new, Some(12));
        assert_eq!(rows[1].text, "01234567");

        assert_eq!(rows[2].kind, RowKind::Context);
        assert_eq!(rows[2].hunk, 0);
        assert_eq!(rows[2].line, Some(0));
        assert_eq!(rows[2].old, None);
        assert_eq!(rows[2].new, None);
        assert_eq!(rows[2].text, "  89abcd");

        assert_eq!(rows[3].kind, RowKind::Context);
        assert_eq!(rows[3].hunk, 0);
        assert_eq!(rows[3].line, Some(0));
        assert_eq!(rows[3].old, None);
        assert_eq!(rows[3].new, None);
        assert_eq!(rows[3].text, "  ef");
    }

    #[test]
    fn corte_exacto_en_el_limite_y_con_un_caracter_mas() {
        let diff = single_hunk_diff(
            "",
            vec![
                diff_line(LineKind::Added, None, Some(12), "12345678", false),
                diff_line(LineKind::Removed, Some(10), None, "123456789", false),
            ],
            false,
        );

        let rows = visual_rows(&diff, 8, &[]);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1].text, "12345678");
        assert_eq!(rows[1].kind, RowKind::Added);
        assert_eq!(rows[1].line, Some(0));

        assert_eq!(rows[2].text, "12345678");
        assert_eq!(rows[2].kind, RowKind::Removed);
        assert_eq!(rows[2].line, Some(1));
        assert_eq!(rows[2].old, Some(10));

        assert_eq!(rows[3].text, "  9");
        assert_eq!(rows[3].kind, RowKind::Removed);
        assert_eq!(rows[3].line, Some(1));
        assert_eq!(rows[3].old, None);
    }

    #[test]
    fn ancho_doble_que_no_cabe_al_final_de_la_fila() {
        assert_eq!(char_cols('中'), 2);
        assert_eq!(char_cols('😀'), 2);
        assert_eq!(char_cols('a'), 1);

        let diff = single_hunk_diff(
            "",
            vec![diff_line(
                LineKind::Added,
                None,
                Some(1),
                "1234567中x",
                false,
            )],
            false,
        );

        let rows = visual_rows(&diff, 8, &[]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].text, "1234567");
        assert_eq!(rows[2].text, "  中x");
    }

    #[test]
    fn combinante_al_final_de_un_trozo() {
        assert_eq!(char_cols('\u{0301}'), 0);
        assert_eq!(char_cols('\u{200D}'), 0);
        assert_eq!(char_cols('\u{FE0F}'), 0);
        assert_eq!(char_cols('\x1b'), 0);

        let diff = single_hunk_diff(
            "",
            vec![diff_line(
                LineKind::Context,
                Some(1),
                Some(1),
                "1234567e\u{0301}9",
                false,
            )],
            false,
        );

        let rows = visual_rows(&diff, 8, &[]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].text, "1234567e\u{0301}");
        assert_eq!(rows[2].text, "  9");
    }

    #[test]
    fn tabs_en_columnas_cero_uno_y_cuatro_y_controles_eliminados() {
        let diff = single_hunk_diff(
            "",
            vec![
                diff_line(LineKind::Context, Some(1), Some(1), "\tx", false),
                diff_line(LineKind::Context, Some(2), Some(2), "a\tx", false),
                diff_line(LineKind::Context, Some(3), Some(3), "abcd\tx", false),
                diff_line(LineKind::Context, Some(4), Some(4), "a\x07\x1bb", false),
            ],
            false,
        );

        let rows = visual_rows(&diff, 16, &[]);
        assert_eq!(rows[1].text, "    x");
        assert_eq!(rows[2].text, "a   x");
        assert_eq!(rows[3].text, "abcd    x");
        assert_eq!(rows[4].text, "ab");
    }

    #[test]
    fn linea_vacia() {
        let diff = single_hunk_diff(
            "",
            vec![diff_line(LineKind::Context, Some(5), Some(6), "", false)],
            false,
        );

        let rows = visual_rows(&diff, 8, &[]);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[1],
            VisualRow {
                kind: RowKind::Context,
                hunk: 0,
                line: Some(0),
                old: Some(5),
                new: Some(6),
                text: String::new(),
                header: false,
            }
        );
    }

    #[test]
    fn nota_de_salto_final_y_de_diff_cortado() {
        let diff = single_hunk_diff(
            "",
            vec![diff_line(
                LineKind::Removed,
                Some(10),
                None,
                "123456789",
                true,
            )],
            true,
        );

        let rows = visual_rows(&diff, 8, &[]);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[1].text, "12345678");
        assert_eq!(rows[2].text, "  9");
        assert_eq!(
            rows[3],
            VisualRow {
                kind: RowKind::Note,
                hunk: 0,
                line: Some(0),
                old: None,
                new: None,
                text: NO_NEWLINE_NOTE.to_string(),
                header: false,
            }
        );
        assert_eq!(
            rows[4],
            VisualRow {
                kind: RowKind::Note,
                hunk: 0,
                line: None,
                old: None,
                new: None,
                text: TRUNCATED_NOTE.to_string(),
                header: false,
            }
        );

        let vacio_cortado = FileDiff {
            hunks: Vec::new(),
            binary: false,
            truncated: true,
        };
        let rows_vacio = visual_rows(&vacio_cortado, 8, &[]);
        assert_eq!(
            rows_vacio,
            vec![VisualRow {
                kind: RowKind::Note,
                hunk: 0,
                line: None,
                old: None,
                new: None,
                text: TRUNCATED_NOTE.to_string(),
                header: false,
            }]
        );
    }

    #[test]
    fn cols_cero_no_se_cuelga() {
        let diff = single_hunk_diff(
            "",
            vec![diff_line(
                LineKind::Added,
                None,
                Some(1),
                "abcdefghij",
                false,
            )],
            false,
        );

        let rows = visual_rows(&diff, 0, &[]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].text, "abcdefgh");
        assert_eq!(rows[2].text, "  ij");
    }

    #[test]
    fn corte_en_espacio() {
        let chunks = wrap_text("hola mundo cruel", 12);
        assert_eq!(chunks, vec!["hola mundo ", "  cruel"]);
    }

    #[test]
    fn palabra_mas_larga_que_la_fila() {
        let chunks = wrap_text("supercalifragilistico", 10);
        assert_eq!(chunks, vec!["supercalif", "  ragilist", "  ico"]);
    }

    #[test]
    fn sangria_de_continuacion_en_codigo_con_ocho_espacios() {
        let chunks = wrap_text("        let valor = calcular(a, b);", 24);
        assert_eq!(
            chunks,
            vec![
                "        let valor = ",
                "          calcular(a, ",
                "          b);",
            ]
        );
    }

    #[test]
    fn sangria_enorme_recortada_a_la_mitad() {
        let chunks = wrap_text("                    alfa beta gamma", 20);
        assert_eq!(
            chunks,
            vec![
                "                    ",
                "          alfa beta ",
                "          gamma"
            ]
        );
    }

    #[test]
    fn linea_de_solo_espacios_mas_larga_que_la_fila() {
        let chunks = wrap_text("            ", 8);
        assert_eq!(chunks, vec!["        ", "    "]);
    }

    #[test]
    fn reconstruir_texto_original_quitando_sangria_agregada() {
        let casos = [
            ("hola mundo desde heavyweight", 14, 2),
            ("        let valor = calcular(a, b, c);", 24, 10),
            ("                    alfa beta gamma delta", 20, 10),
            ("            ", 8, 0),
            ("sin_espacios_larguisimo", 8, 2),
            ("hola mundo", 1, 0),
            ("hola mundo", 2, 1),
        ];

        for (original, limit, expected_indent) in casos {
            let chunks = wrap_text(original, limit);
            for chunk in &chunks {
                let cols: usize = chunk.chars().map(char_cols).sum();
                assert!(cols <= limit);
            }
            let prefix = " ".repeat(expected_indent);
            let mut rebuilt = String::new();
            for (i, chunk) in chunks.iter().enumerate() {
                if i == 0 {
                    rebuilt.push_str(chunk);
                } else {
                    let stripped = chunk.strip_prefix(&prefix).unwrap();
                    rebuilt.push_str(stripped);
                }
            }
            assert_eq!(rebuilt, original);
        }
    }

    #[test]
    fn digitos_de_numeros_de_linea() {
        let vacio = FileDiff::default();
        assert_eq!(number_digits(&vacio), 3);

        let pequeno = single_hunk_diff(
            "",
            vec![diff_line(
                LineKind::Context,
                Some(99),
                Some(100),
                "a",
                false,
            )],
            false,
        );
        assert_eq!(number_digits(&pequeno), 3);

        let cuatro = single_hunk_diff(
            "",
            vec![diff_line(LineKind::Removed, Some(1000), None, "a", false)],
            false,
        );
        assert_eq!(number_digits(&cuatro), 4);

        let cinco = single_hunk_diff(
            "",
            vec![diff_line(LineKind::Added, None, Some(12345), "a", false)],
            false,
        );
        assert_eq!(number_digits(&cinco), 5);
    }

    #[test]
    fn desplazamiento_con_fracciones_extremos_y_total_que_se_achica() {
        let mut scroll = RowScroll::default();
        assert_eq!(scroll.window(20, 5), 0..5);
        assert_eq!(scroll.top(), 0);

        assert!(!scroll.by(0.4));
        assert_eq!(scroll.top(), 0);
        assert!(scroll.by(0.7));
        assert_eq!(scroll.top(), 1);
        assert!(!scroll.by(0.8));
        assert_eq!(scroll.top(), 1);
        assert!(scroll.by(0.2));
        assert_eq!(scroll.top(), 2);

        assert!(scroll.by(-5.6));
        assert_eq!(scroll.top(), 0);
        assert!(!scroll.by(-0.5));
        assert!(!scroll.by(0.6));
        assert!(scroll.by(0.5));
        assert_eq!(scroll.top(), 1);

        assert!(scroll.by(20.9));
        assert_eq!(scroll.top(), 15);
        assert!(!scroll.by(1.0));
        assert!(!scroll.by(-0.6));
        assert!(scroll.by(-0.5));
        assert_eq!(scroll.top(), 14);

        assert!(scroll.to(100));
        assert_eq!(scroll.top(), 15);
        assert!(!scroll.to(15));

        assert_eq!(scroll.window(8, 5), 3..8);
        assert_eq!(scroll.top(), 3);

        assert_eq!(scroll.window(3, 5), 0..3);
        assert_eq!(scroll.top(), 0);

        assert_eq!(scroll.window(20, 5), 0..5);
        assert!(scroll.to(7));
        assert_eq!(scroll.top(), 7);
        scroll.reset();
        assert_eq!(scroll.top(), 0);
    }

    #[test]
    fn pagina_usa_capacidad_menos_uno_con_minimo_uno() {
        let mut scroll = RowScroll::default();
        assert_eq!(scroll.page(), 1);

        scroll.window(20, 0);
        assert_eq!(scroll.page(), 1);

        scroll.window(20, 1);
        assert_eq!(scroll.page(), 1);

        scroll.window(20, 2);
        assert_eq!(scroll.page(), 1);

        scroll.window(20, 12);
        assert_eq!(scroll.page(), 11);

        scroll.window(4, 5);
        assert_eq!(scroll.page(), 4);
    }

    #[test]
    fn visual_rows_con_comentarios_en_linea_partida_multilinea_y_sin_linea() {
        let diff = single_hunk_diff(
            "",
            vec![
                diff_line(LineKind::Added, None, Some(12), "0123456789abcdef", true),
                diff_line(LineKind::Context, Some(11), Some(13), "fin", false),
            ],
            false,
        );

        let sin_comentarios = visual_rows(&diff, 8, &[]);
        assert_eq!(sin_comentarios.len(), 6);

        let notes = vec![
            RowNote {
                at: None,
                label: "Comentario en la línea 99 · ya no está en el diff".to_string(),
                text: "Sin ancla".to_string(),
                sent: false,
                minor: false,
            },
            RowNote {
                at: Some((0, 0)),
                label: "Comentario".to_string(),
                text: "uno dos tres\nsegunda".to_string(),
                sent: false,
                minor: false,
            },
            RowNote {
                at: Some((0, 0)),
                label: "Enviado al agente".to_string(),
                text: "ok".to_string(),
                sent: true,
                minor: false,
            },
        ];

        let rows = visual_rows(&diff, 8, &notes);

        assert_eq!(
            rows[0],
            VisualRow {
                kind: RowKind::Comment,
                hunk: 0,
                line: None,
                old: None,
                new: None,
                text: "Comentario en la línea 99 · ya no está en el diff".to_string(),
                header: true,
            }
        );
        assert_eq!(
            rows[1],
            VisualRow {
                kind: RowKind::Comment,
                hunk: 0,
                line: None,
                old: None,
                new: None,
                text: "Sin ".to_string(),
                header: false,
            }
        );
        assert_eq!(
            rows[2],
            VisualRow {
                kind: RowKind::Comment,
                hunk: 0,
                line: None,
                old: None,
                new: None,
                text: "  ancla".to_string(),
                header: false,
            }
        );

        assert_eq!(rows[3].kind, RowKind::Hunk);
        assert_eq!(rows[4].text, "01234567");
        assert_eq!(rows[5].text, "  89abcd");
        assert_eq!(rows[6].text, "  ef");
        assert_eq!(rows[7].kind, RowKind::Note);
        assert_eq!(rows[7].text, NO_NEWLINE_NOTE);

        assert_eq!(
            rows[8],
            VisualRow {
                kind: RowKind::Comment,
                hunk: 0,
                line: None,
                old: None,
                new: None,
                text: "Comentario".to_string(),
                header: true,
            }
        );
        assert_eq!(
            rows[9],
            VisualRow {
                kind: RowKind::Comment,
                hunk: 0,
                line: None,
                old: None,
                new: None,
                text: "uno dos ".to_string(),
                header: false,
            }
        );
        assert_eq!(
            rows[10],
            VisualRow {
                kind: RowKind::Comment,
                hunk: 0,
                line: None,
                old: None,
                new: None,
                text: "  tres".to_string(),
                header: false,
            }
        );
        assert_eq!(
            rows[11],
            VisualRow {
                kind: RowKind::Comment,
                hunk: 0,
                line: None,
                old: None,
                new: None,
                text: "segunda".to_string(),
                header: false,
            }
        );
        assert_eq!(
            rows[12],
            VisualRow {
                kind: RowKind::CommentSent,
                hunk: 0,
                line: None,
                old: None,
                new: None,
                text: "Enviado al agente".to_string(),
                header: true,
            }
        );
        assert_eq!(
            rows[13],
            VisualRow {
                kind: RowKind::CommentSent,
                hunk: 0,
                line: None,
                old: None,
                new: None,
                text: "ok".to_string(),
                header: false,
            }
        );
        assert_eq!(rows[14].kind, RowKind::Context);
        assert_eq!(rows[14].text, "fin");
        assert_eq!(rows.len(), 15);
    }

    #[test]
    fn header_solo_es_verdadero_en_la_etiqueta_de_cada_comentario() {
        let diff = single_hunk_diff(
            "",
            vec![diff_line(LineKind::Added, None, Some(1), "codigo", false)],
            true,
        );
        let notes = vec![
            RowNote {
                at: Some((0, 0)),
                label: "Comentario".to_string(),
                text: "primera\nsegunda".to_string(),
                sent: false,
                minor: false,
            },
            RowNote {
                at: Some((0, 0)),
                label: "Enviado al agente".to_string(),
                text: "listo".to_string(),
                sent: true,
                minor: false,
            },
        ];

        let rows = visual_rows(&diff, 20, &notes);
        let headers: Vec<bool> = rows.iter().map(|row| row.header).collect();
        assert_eq!(
            headers,
            vec![false, false, true, false, false, true, false, false]
        );
    }

    #[test]
    fn tipo_de_fila_de_comentario_menor_pendiente_y_enviado() {
        let diff = single_hunk_diff(
            "",
            vec![diff_line(LineKind::Added, None, Some(1), "codigo", false)],
            false,
        );
        let notes = vec![
            RowNote {
                at: Some((0, 0)),
                label: "Revisor · menor".to_string(),
                text: "detalle".to_string(),
                sent: false,
                minor: true,
            },
            RowNote {
                at: Some((0, 0)),
                label: "Revisor · menor · enviado al agente".to_string(),
                text: "ya enviado".to_string(),
                sent: true,
                minor: true,
            },
            RowNote {
                at: Some((0, 0)),
                label: "Revisor · importante".to_string(),
                text: "corregir".to_string(),
                sent: false,
                minor: false,
            },
        ];

        let rows = visual_rows(&diff, 40, &notes);
        assert_eq!(rows[2].kind, RowKind::CommentMinor);
        assert!(rows[2].header);
        assert_eq!(rows[3].kind, RowKind::CommentMinor);
        assert!(!rows[3].header);
        assert_eq!(rows[4].kind, RowKind::CommentSent);
        assert!(rows[4].header);
        assert_eq!(rows[5].kind, RowKind::CommentSent);
        assert!(!rows[5].header);
        assert_eq!(rows[6].kind, RowKind::Comment);
        assert!(rows[6].header);
        assert_eq!(rows[7].kind, RowKind::Comment);
        assert!(!rows[7].header);
    }
}
