use std::collections::BTreeMap;
use std::ops::Range;

pub const MAX_PER_FILE: usize = 200;
const MAX_LINE_CHARS: usize = 400;
const CHARS_BEFORE_MARK: usize = 40;
const TAB: &str = "    ";
const RESET: &str = "\x1b[0m";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchTool {
    Ripgrep,
    GitGrep,
}

impl SearchTool {
    pub fn program(self) -> &'static str {
        match self {
            Self::Ripgrep => "rg",
            Self::GitGrep => "git",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    pub text: String,
    pub word: bool,
    pub regex: bool,
    pub case_sensitive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHit {
    pub line: u32,
    pub text: String,
    pub marks: Vec<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHits {
    pub path: String,
    pub hits: Vec<LineHit>,
}

impl FileHits {
    pub fn full(&self) -> bool {
        self.hits.len() >= MAX_PER_FILE
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub files: Vec<FileHits>,
    pub total: usize,
    pub cut: bool,
}

pub fn search_args(tool: SearchTool, query: &SearchQuery) -> Vec<String> {
    let max_per_file = MAX_PER_FILE.to_string();
    let mut args: Vec<&str> = match tool {
        SearchTool::Ripgrep => vec![
            "--no-config",
            "--no-messages",
            "--no-ignore-dot",
            "--hidden",
            "--glob",
            "!.git",
            "--null",
            "--line-number",
            "--no-heading",
            "--color",
            "always",
            "--colors",
            "path:none",
            "--colors",
            "line:none",
            "--colors",
            "column:none",
            "--colors",
            "match:none",
            "--colors",
            "match:fg:1,2,3",
            "--max-columns",
            "500",
            "--max-columns-preview",
        ],
        SearchTool::GitGrep => vec![
            "-c",
            "core.quotePath=false",
            "-c",
            "color.grep.match=#010203",
            "-c",
            "color.grep.filename=",
            "-c",
            "color.grep.lineNumber=",
            "-c",
            "color.grep.separator=",
            "-c",
            "color.grep.selected=",
            "-c",
            "color.grep.context=",
            "grep",
            "--untracked",
            "-I",
            "-n",
            "-z",
            "--color=always",
        ],
    };
    args.extend(["--max-count", &max_per_file]);
    match (tool, query.case_sensitive) {
        (_, false) => args.push("--ignore-case"),
        (SearchTool::Ripgrep, true) => args.push("--case-sensitive"),
        (SearchTool::GitGrep, true) => {}
    }
    if query.word {
        args.push("--word-regexp");
    }
    match (tool, query.regex) {
        (_, false) => args.push("--fixed-strings"),
        (SearchTool::GitGrep, true) => args.push("--extended-regexp"),
        (SearchTool::Ripgrep, true) => {}
    }
    args.extend(["-e", &query.text]);
    if tool == SearchTool::Ripgrep {
        args.extend(["--", "."]);
    }
    args.into_iter().map(String::from).collect()
}

pub fn parse_results(tool: SearchTool, out: &str, cut: bool) -> SearchResults {
    let complete = if cut {
        &out[..out.rfind('\n').map_or(0, |end| end + 1)]
    } else {
        out
    };
    let mut by_path: BTreeMap<&str, Vec<LineHit>> = BTreeMap::new();
    let mut total = 0;
    for line in complete.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let Some((path, number, raw)) = split_line(tool, line) else {
            continue;
        };
        by_path
            .entry(path)
            .or_default()
            .push(line_hit(tool, number, raw));
        total += 1;
    }
    let files = by_path
        .into_iter()
        .map(|(path, mut hits)| {
            hits.sort_by_key(|hit| hit.line);
            FileHits {
                path: path.to_string(),
                hits,
            }
        })
        .collect();
    SearchResults { files, total, cut }
}

pub fn error_text(stderr: &str) -> String {
    let mut lines = stderr.lines().map(str::trim_end);
    let reason = lines
        .clone()
        .find_map(|line| line.strip_prefix("error: "))
        .or_else(|| lines.clone().find_map(|line| line.strip_prefix("rg: ")))
        .or_else(|| {
            lines
                .rfind(|line| !line.is_empty())
                .map(|line| line.strip_prefix("fatal: ").unwrap_or(line))
        })
        .map(str::trim)
        .filter(|reason| !reason.is_empty());
    reason.unwrap_or("error desconocido").to_string()
}

fn without_reset(text: &str) -> &str {
    text.strip_prefix(RESET).unwrap_or(text)
}

fn split_line(tool: SearchTool, line: &str) -> Option<(&str, u32, &str)> {
    let (path, rest) = line.split_once('\0')?;
    let path = without_reset(path);
    let path = path.strip_suffix(RESET).unwrap_or(path);
    let path = path.strip_prefix("./").unwrap_or(path);
    if path.is_empty() {
        return None;
    }
    let rest = without_reset(rest);
    let digits = rest.find(|c: char| !c.is_ascii_digit())?;
    let number = rest[..digits].parse().ok()?;
    let separator = match tool {
        SearchTool::Ripgrep => ':',
        SearchTool::GitGrep => '\0',
    };
    let raw = without_reset(&rest[digits..]).strip_prefix(separator)?;
    Some((path, number, raw))
}

fn without_long_line_notice(raw: &str) -> Option<&str> {
    let (text, notice) = raw.strip_suffix(']')?.rsplit_once(" [... ")?;
    let counted = notice
        .strip_suffix(" more matches")
        .is_some_and(|count| !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit()));
    (counted || notice == "1 more match" || notice == "omitted end of long line").then_some(text)
}

fn escape_sequence(text: &str) -> Option<&str> {
    let params = text.strip_prefix("\x1b[")?;
    let end = params.find(|c: char| !(' '..='?').contains(&c))?;
    matches!(params.as_bytes()[end], b'@'..=b'~').then(|| &text[..end + 3])
}

fn clean_text(raw: &str) -> (String, Vec<Range<usize>>) {
    let mut text = String::with_capacity(raw.len());
    let mut chars = 0;
    let mut marks = Vec::new();
    let mut mark_start = None;
    let mut rest = raw;
    while let Some(c) = rest.chars().next() {
        if let Some(sequence) = escape_sequence(rest) {
            match sequence {
                "\x1b[38;2;1;2;3m" => mark_start = Some(chars),
                RESET | "\x1b[m" => {
                    if let Some(start) = mark_start.take() {
                        marks.push(start..chars);
                    }
                }
                _ => {}
            }
            rest = &rest[sequence.len()..];
            continue;
        }
        if c == '\t' {
            text.push_str(TAB);
            chars += TAB.len();
        } else if !c.is_control() {
            text.push(c);
            chars += 1;
        }
        rest = &rest[c.len_utf8()..];
    }
    if let Some(start) = mark_start {
        marks.push(start..chars);
    }
    (text, marks)
}

fn clip_marks(marks: &[Range<usize>], window: Range<usize>) -> Vec<Range<usize>> {
    marks
        .iter()
        .map(|mark| {
            let start = mark.start.clamp(window.start, window.end);
            let end = mark.end.clamp(window.start, window.end);
            start - window.start..end - window.start
        })
        .filter(|mark| !mark.is_empty())
        .collect()
}

fn line_hit(tool: SearchTool, line: u32, raw: &str) -> LineHit {
    let shortened = match tool {
        SearchTool::Ripgrep => without_long_line_notice(raw),
        SearchTool::GitGrep => None,
    };
    let (full, marks) = clean_text(shortened.unwrap_or(raw));
    let indent = full.chars().take_while(|c| c.is_whitespace()).count();
    let trimmed = full.trim();
    let len = trimmed.chars().count();
    let marks = clip_marks(&marks, indent..indent + len);

    let from = match marks.first() {
        Some(first) if first.start >= MAX_LINE_CHARS => first.start - CHARS_BEFORE_MARK,
        _ => 0,
    };
    let to = len.min(from + MAX_LINE_CHARS);
    let mut marks = clip_marks(&marks, from..to);
    let mut text = String::new();
    if from > 0 {
        text.push('…');
        for mark in &mut marks {
            *mark = mark.start + 1..mark.end + 1;
        }
    }
    text.extend(trimmed.chars().skip(from).take(to - from));
    if to < len || shortened.is_some() {
        text.push('…');
    }
    LineHit { line, text, marks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SearchTool::{GitGrep, Ripgrep};

    const MARK: &str = "\x1b[38;2;1;2;3m";

    fn query(text: &str) -> SearchQuery {
        SearchQuery {
            text: text.into(),
            word: false,
            regex: false,
            case_sensitive: false,
        }
    }

    fn rg_line(path: &str, line: u32, text: &str) -> String {
        format!("\x1b[0m./{path}\x1b[0m\0\x1b[0m{line}\x1b[0m:{text}\n")
    }

    fn git_line(path: &str, line: u32, text: &str) -> String {
        format!("{path}\0{line}\0{text}\n")
    }

    fn rg_mark(text: &str) -> String {
        format!("\x1b[0m{MARK}{text}\x1b[0m")
    }

    fn only_hit(tool: SearchTool, out: &str) -> LineHit {
        let results = parse_results(tool, out, false);
        assert_eq!(results.total, 1);
        assert_eq!(results.files.len(), 1);
        results.files[0].hits[0].clone()
    }

    fn rg_hit(text: &str) -> LineHit {
        only_hit(Ripgrep, &rg_line("a.rs", 1, text))
    }

    fn marked(hit: &LineHit) -> Vec<String> {
        hit.marks
            .iter()
            .map(|mark| hit.text.chars().skip(mark.start).take(mark.len()).collect())
            .collect()
    }

    fn places(results: &SearchResults) -> Vec<(&str, Vec<u32>)> {
        results
            .files
            .iter()
            .map(|file| {
                (
                    file.path.as_str(),
                    file.hits.iter().map(|hit| hit.line).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn argumentos_completos_de_rg_y_sus_variantes() {
        assert_eq!(Ripgrep.program(), "rg");
        let base = [
            "--no-config",
            "--no-messages",
            "--no-ignore-dot",
            "--hidden",
            "--glob",
            "!.git",
            "--null",
            "--line-number",
            "--no-heading",
            "--color",
            "always",
            "--colors",
            "path:none",
            "--colors",
            "line:none",
            "--colors",
            "column:none",
            "--colors",
            "match:none",
            "--colors",
            "match:fg:1,2,3",
            "--max-columns",
            "500",
            "--max-columns-preview",
            "--max-count",
            "200",
        ];
        let plain = search_args(Ripgrep, &query("-uno dos"));
        assert_eq!(plain[..base.len()], base);
        assert_eq!(
            plain[base.len()..],
            [
                "--ignore-case",
                "--fixed-strings",
                "-e",
                "-uno dos",
                "--",
                "."
            ]
        );

        let all = search_args(
            Ripgrep,
            &SearchQuery {
                word: true,
                regex: true,
                case_sensitive: true,
                ..query("a+")
            },
        );
        assert_eq!(all[..base.len()], base);
        assert_eq!(
            all[base.len()..],
            ["--case-sensitive", "--word-regexp", "-e", "a+", "--", "."]
        );
    }

    #[test]
    fn argumentos_completos_de_git_y_sus_variantes() {
        assert_eq!(GitGrep.program(), "git");
        let base = [
            "-c",
            "core.quotePath=false",
            "-c",
            "color.grep.match=#010203",
            "-c",
            "color.grep.filename=",
            "-c",
            "color.grep.lineNumber=",
            "-c",
            "color.grep.separator=",
            "-c",
            "color.grep.selected=",
            "-c",
            "color.grep.context=",
            "grep",
            "--untracked",
            "-I",
            "-n",
            "-z",
            "--color=always",
            "--max-count",
            "200",
        ];
        let plain = search_args(GitGrep, &query("uno"));
        assert_eq!(plain[..base.len()], base);
        assert_eq!(
            plain[base.len()..],
            ["--ignore-case", "--fixed-strings", "-e", "uno"]
        );

        let all = search_args(
            GitGrep,
            &SearchQuery {
                word: true,
                regex: true,
                case_sensitive: true,
                ..query("a+")
            },
        );
        assert_eq!(all[..base.len()], base);
        assert_eq!(
            all[base.len()..],
            ["--word-regexp", "--extended-regexp", "-e", "a+"]
        );
    }

    #[test]
    fn lee_la_salida_real_de_los_dos_programas() {
        let expected = SearchResults {
            files: vec![FileHits {
                path: "src/a.rs".into(),
                hits: vec![LineHit {
                    line: 2,
                    text: "let Uno = 1;".into(),
                    marks: vec![Range { start: 4, end: 7 }],
                }],
            }],
            total: 1,
            cut: false,
        };
        let rg = "\x1b[0m./src/a.rs\x1b[0m\0\x1b[0m2\x1b[0m:\tlet \x1b[0m\x1b[38;2;1;2;3mUno\x1b[0m = 1;\n";
        assert_eq!(parse_results(Ripgrep, rg, false), expected);
        let git = "src/a.rs\x002\0\tlet \x1b[38;2;1;2;3mUno\x1b[m = 1;\n";
        assert_eq!(parse_results(GitGrep, git, false), expected);
    }

    #[test]
    fn marca_varias_coincidencias_con_tildes_emoji_y_tabuladores() {
        let uno = rg_mark("uno");
        let hit = rg_hit(&format!("\t  ñandú 🦤\t{uno}{uno} y {} \r", rg_mark("\tü")));
        assert_eq!(hit.text, "ñandú 🦤    unouno y     ü");
        assert_eq!(hit.marks, [11..14, 14..17, 20..25]);
        assert_eq!(marked(&hit), ["uno", "uno", "    ü"]);
    }

    #[test]
    fn descarta_las_secuencias_y_controles_propios_del_archivo() {
        let hit = rg_hit(&format!(
            "\x1b[31mrojo\x1b[0m \x1b[2K\x07{}\x1b[1;4m fin\x1b",
            rg_mark("uno")
        ));
        assert_eq!(hit.text, "rojo uno fin");
        assert_eq!(marked(&hit), ["uno"]);
        assert_eq!(rg_hit("a \x1b[31ñ b").text, "a [31ñ b");
    }

    #[test]
    fn omite_marcas_vacias_y_recorta_las_que_caen_en_los_bordes() {
        let hit = rg_hit(&format!("{}uno{}", rg_mark("   "), rg_mark("")));
        assert_eq!(hit.text, "uno");
        assert!(hit.marks.is_empty());
        let hit = rg_hit(&rg_mark("  uno  "));
        assert_eq!(hit.text, "uno");
        assert_eq!(hit.marks, [Range { start: 0, end: 3 }]);
        assert_eq!(rg_hit(&rg_mark("   ")).text, "");
    }

    #[test]
    fn acepta_rutas_con_espacios_y_dos_puntos() {
        for (tool, out) in [
            (Ripgrep, rg_line("mi dir/b:12:c.txt", 7, "x: 3: y")),
            (GitGrep, git_line("mi dir/b:12:c.txt", 7, "x: 3: y")),
        ] {
            let results = parse_results(tool, &out, false);
            assert_eq!(places(&results), [("mi dir/b:12:c.txt", vec![7])]);
            assert_eq!(results.files[0].hits[0].text, "x: 3: y");
        }
    }

    #[test]
    fn cambia_los_avisos_de_linea_larga_solo_en_rg() {
        for notice in [
            " [... 0 more matches]",
            " [... 175 more matches]",
            " [... 1 more match]",
            " [... omitted end of long line]",
        ] {
            let text = format!("{} y{notice}", rg_mark("uno"));
            assert_eq!(rg_hit(&text).text, "uno y…");
            let hit = only_hit(GitGrep, &git_line("a.rs", 1, &format!("uno{notice}")));
            assert_eq!(hit.text, format!("uno{notice}"));
        }
        for other in [
            "a [... más]",
            "a [...  more matches]",
            "a [... x more matches]",
        ] {
            assert_eq!(rg_hit(other).text, other);
        }
    }

    #[test]
    fn corta_las_lineas_de_mil_caracteres() {
        let filler = "ñ".repeat(997);
        let start = rg_hit(&format!("{}{filler}", rg_mark("uno")));
        assert_eq!(start.text, format!("uno{}…", "ñ".repeat(397)));
        assert_eq!(start.marks, [Range { start: 0, end: 3 }]);

        let end = rg_hit(&format!("{filler}{}", rg_mark("uno")));
        assert_eq!(end.text, format!("…{}uno", "ñ".repeat(40)));
        assert_eq!(marked(&end), ["uno"]);

        let middle = rg_hit(&format!("{filler}{}{filler}", rg_mark("uno")));
        assert_eq!(
            middle.text,
            format!("…{}uno{}…", "ñ".repeat(40), "ñ".repeat(357))
        );
        assert_eq!(marked(&middle), ["uno"]);
    }

    #[test]
    fn recorta_la_marca_que_cruza_el_corte_y_omite_las_siguientes() {
        let hit = rg_hit(&format!(
            "{}{} {}",
            "x".repeat(398),
            rg_mark("uno"),
            rg_mark("uno")
        ));
        assert_eq!(hit.text, format!("{}un…", "x".repeat(398)));
        assert_eq!(
            hit.marks,
            [Range {
                start: 398,
                end: 400
            }]
        );

        let exact = rg_hit(&"x".repeat(400));
        assert_eq!(exact.text, "x".repeat(400));
    }

    #[test]
    fn agrupa_y_ordena_archivos_intercalados() {
        let out = [
            rg_line("b.rs", 9, "x"),
            rg_line("a/z.rs", 1, "x"),
            rg_line("b.rs", 2, "x"),
            rg_line("B.rs", 5, "x"),
            rg_line("a/z.rs", 10, "x"),
        ]
        .concat();
        let results = parse_results(Ripgrep, &out, false);
        assert_eq!(
            places(&results),
            [
                ("B.rs", vec![5]),
                ("a/z.rs", vec![1, 10]),
                ("b.rs", vec![2, 9])
            ]
        );
        assert_eq!(results.total, 5);
    }

    #[test]
    fn full_indica_que_el_archivo_llego_al_tope() {
        let lines = |count: u32| -> String { (1..=count).map(|n| rg_line("a", n, "x")).collect() };
        let max = MAX_PER_FILE as u32;
        assert!(!parse_results(Ripgrep, &lines(max - 1), false).files[0].full());
        assert!(parse_results(Ripgrep, &lines(max), false).files[0].full());
    }

    #[test]
    fn cut_descarta_la_ultima_linea_si_quedo_a_medias() {
        let whole = git_line("a.rs", 1, "uno");
        let partial = format!("{whole}{}", git_line("a.rs", 2, "dos").trim_end());

        let cut = parse_results(GitGrep, &partial, true);
        assert!(cut.cut);
        assert_eq!(places(&cut), [("a.rs", vec![1])]);
        let same = parse_results(GitGrep, &whole, true);
        assert_eq!(same.total, 1);
        assert_eq!(parse_results(GitGrep, "a.rs\x001\0un", true).total, 0);
        assert_eq!(parse_results(GitGrep, &partial, false).total, 2);
    }

    #[test]
    fn omite_salida_vacia_y_lineas_que_no_encajan() {
        assert_eq!(parse_results(Ripgrep, "", false), SearchResults::default());
        let out = [
            "\n--\nsin formato\n./a.rs\0:x\n./a.rs\x00x:y\n./a.rs\x0012\n\x001:x\n",
            "./a.rs\x0099999999999:x\n./a.rs\x003-x\n",
            &rg_line("a.rs", 4, "bien"),
        ]
        .concat();
        assert_eq!(
            places(&parse_results(Ripgrep, &out, false)),
            [("a.rs", vec![4])]
        );
    }

    #[test]
    fn error_text_deja_el_motivo_en_una_linea() {
        let rg =
            "rg: regex parse error:\n    (?:a{2)\n        ^^\nerror: unclosed counted repetition\n";
        assert_eq!(error_text(rg), "unclosed counted repetition");
        let literal = "rg: the literal \"\\n\" is not allowed in a regex\n\nConsider enabling multiline mode with the --multiline flag (or -U for short).\nWhen multiline mode is enabled, new line characters can be matched.\n";
        assert_eq!(
            error_text(literal),
            "the literal \"\\n\" is not allowed in a regex"
        );
        let git = "warning: algo\nfatal: -e option, '(': parentheses not balanced\n\n";
        assert_eq!(error_text(git), "-e option, '(': parentheses not balanced");
        assert_eq!(
            error_text("No such file or directory (os error 2)"),
            "No such file or directory (os error 2)"
        );
        assert_eq!(error_text(""), "error desconocido");
        assert_eq!(error_text("\n  \n"), "error desconocido");
    }
}
