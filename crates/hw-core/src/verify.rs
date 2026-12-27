use std::fmt::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepEnd {
    Passed,
    Failed,
    TimedOut,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyStep {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    pub end: StepEnd,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
    #[serde(default)]
    pub secs: u64,
}

impl VerifyStep {
    pub fn describe(&self) -> String {
        match self.end {
            StepEnd::Passed => format!("{}: pasó", self.name),
            StepEnd::Failed => match self.code {
                Some(code) => format!("{}: falló (código {code})", self.name),
                None => format!("{}: falló", self.name),
            },
            StepEnd::TimedOut => format!("{}: superó el tiempo máximo", self.name),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifyOutcome {
    Passed,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verification {
    pub outcome: VerifyOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default)]
    pub finished: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<VerifyStep>,
}

impl Verification {
    pub fn covers(&self, tree: &TreeState) -> bool {
        self.outcome == VerifyOutcome::Passed
            && !tree.dirty
            && self.head.is_some()
            && self.head == tree.head
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeState {
    pub head: Option<String>,
    pub dirty: bool,
    pub edited: bool,
}

pub fn tree_state_args() -> Vec<String> {
    vec![
        "status".into(),
        "--porcelain=v2".into(),
        "--branch".into(),
        "--untracked-files=normal".into(),
    ]
}

pub fn parse_tree_state(out: &str) -> Option<TreeState> {
    let mut head: Option<Option<String>> = None;
    let mut dirty = false;
    let mut edited = false;

    for line in out.lines() {
        if let Some(oid) = line.strip_prefix("# branch.oid ") {
            let oid = oid.trim();
            if oid == "(initial)" {
                head = Some(None);
            } else if !oid.is_empty() {
                head = Some(Some(oid.to_string()));
            }
        } else if !line.starts_with('#') && !line.is_empty() {
            dirty = true;
            edited |= !line.starts_with("? ");
        }
    }

    Some(TreeState {
        head: head?,
        dirty,
        edited,
    })
}

fn strip_ansi_and_controls(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    while let Some(&b) = chars.peek() {
                        if matches!(b, ' '..='?') {
                            chars.next();
                        } else {
                            if matches!(b, '@'..='~') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(b) = chars.next() {
                        if b == '\x07' {
                            break;
                        }
                        if b == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(b) if matches!(b, ' '..='~') => {
                    chars.next();
                    if matches!(b, ' '..='/') {
                        while let Some(&next) = chars.peek() {
                            if matches!(next, ' '..='/') {
                                chars.next();
                            } else {
                                if matches!(next, '0'..='~') {
                                    chars.next();
                                }
                                break;
                            }
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        if matches!(c, '\n' | '\t' | '\r') || !c.is_control() {
            out.push(c);
        }
    }

    out
}

pub fn clean_output(raw: &str) -> String {
    let stripped = strip_ansi_and_controls(raw);
    let mut out = String::with_capacity(stripped.len());
    let mut segments = stripped.split('\n').peekable();

    while let Some(segment) = segments.next() {
        let has_newline = segments.peek().is_some();
        let line = if has_newline {
            segment.strip_suffix('\r').unwrap_or(segment)
        } else {
            segment
        };
        let visible = line.rsplit('\r').next().unwrap_or(line);
        out.push_str(visible);
        if has_newline {
            out.push('\n');
        }
    }

    out
}

pub fn output_tail(clean: &str, max_lines: usize, max_chars: usize) -> String {
    if max_lines == 0 || max_chars == 0 {
        return String::new();
    }

    let mut lines: Vec<&str> = clean.lines().collect();
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return String::new();
    }

    let last = lines[lines.len() - 1];
    let last_chars = last.chars().count();
    if last_chars > max_chars {
        let skip = last_chars - max_chars;
        let tail = last
            .char_indices()
            .nth(skip)
            .map_or("", |(idx, _)| &last[idx..]);
        return format!("[…]\n{tail}");
    }

    let mut kept = 1usize;
    let mut used_chars = last_chars;
    while kept < lines.len() && kept < max_lines {
        let candidate = lines[lines.len() - 1 - kept];
        let cost = candidate.chars().count() + 1;
        if used_chars + cost > max_chars {
            break;
        }
        used_chars += cost;
        kept += 1;
    }

    let truncated = kept < lines.len();
    let tail = lines[lines.len() - kept..].join("\n");
    if truncated {
        format!("[…]\n{tail}")
    } else {
        tail
    }
}

pub fn log_file_name(index: usize, name: &str) -> String {
    let num = index + 1;
    let mut slug = String::with_capacity(name.len());
    let mut pending_dash = false;

    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() {
            pending_dash = true;
        }
    }

    if slug.is_empty() {
        format!("{num}.log")
    } else {
        format!("{num}-{slug}.log")
    }
}

pub(crate) const MAX_STEP_TAIL_LINES: usize = 40;
pub(crate) const MAX_STEP_TAIL_CHARS: usize = 3000;
pub(crate) const MAX_TOTAL_TAIL_CHARS: usize = 9000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepReport<'a> {
    pub step: &'a VerifyStep,
    pub output: &'a str,
    pub log: &'a Path,
}

pub fn failure_message(
    head: Option<&str>,
    reports: &[StepReport<'_>],
    attempt: u32,
    attempts: u32,
) -> String {
    let mut out = String::new();
    match head.map(str::trim).filter(|h| !h.is_empty()) {
        Some(commit) => {
            let short: String = commit.chars().take(7).collect();
            let _ = write!(
                out,
                "La verificación del commit {short} falló (intento {attempt} de {attempts})."
            );
        }
        None => {
            let _ = write!(
                out,
                "La verificación falló (intento {attempt} de {attempts})."
            );
        }
    }

    if !reports.is_empty() {
        out.push('\n');
        for report in reports {
            out.push('\n');
            out.push_str(&report.step.describe());
        }
    }

    let mut remaining = MAX_TOTAL_TAIL_CHARS;
    for report in reports {
        if report.step.end == StepEnd::Passed {
            continue;
        }
        out.push_str("\n\n");
        if report.output.trim().is_empty() {
            let _ = write!(out, "«{}» no escribió nada.", report.step.name);
        } else if remaining == 0 {
            let _ = write!(
                out,
                "Salida completa de «{}» en {}.",
                report.step.name,
                report.log.display()
            );
        } else {
            let tail = output_tail(
                report.output,
                MAX_STEP_TAIL_LINES,
                MAX_STEP_TAIL_CHARS.min(remaining),
            );
            remaining = remaining.saturating_sub(tail.chars().count());
            let _ = write!(
                out,
                "Final de la salida de «{}» (completa en {}):\n{tail}",
                report.step.name,
                report.log.display()
            );
        }
    }

    out.push_str("\n\n");
    if attempt < attempts {
        out.push_str(
            "Corrige los fallos, haz commit y repite los pasos de entrega: hw task pr si corresponde y hw task done. La tarea no queda entregada hasta que la verificación pase.",
        );
    } else {
        out.push_str(
            "Era el último intento: la persona ya recibió la tarea con la verificación fallida. No sigas intentándolo; explica en tu respuesta qué falla y qué probaste.",
        );
    }

    out
}

pub fn waiting_message(progress: &str) -> String {
    format!(
        "La verificación sigue en marcha ({progress}). Vuelve a ejecutar hw task done para esperar el resultado: no empieza de nuevo. La tarea todavía no está entregada."
    )
}

pub fn dirty_message() -> &'static str {
    "Hay cambios sin commit. La verificación corre sobre un commit: haz commit de todo, sin dejar cambios sueltos, y vuelve a ejecutar hw task done. Este aviso no gasta un intento."
}

pub fn changed_message() -> &'static str {
    "El código cambió mientras se verificaba, así que el resultado no sirve. Revisa git status: si los cambios son tuyos, haz commit; si los dejó uno de los comandos (un archivo generado, por ejemplo), agrégalo al commit o a .gitignore, según corresponda. Después vuelve a ejecutar hw task done. Este aviso no gasta un intento."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_state_args_y_parse_tree_state() {
        assert_eq!(
            tree_state_args(),
            vec![
                "status",
                "--porcelain=v2",
                "--branch",
                "--untracked-files=normal",
            ]
        );

        let clean = "\
# branch.oid 0123456789abcdef0123456789abcdef01234567
# branch.head main
# branch.upstream origin/main
";
        assert_eq!(
            parse_tree_state(clean),
            Some(TreeState {
                head: Some("0123456789abcdef0123456789abcdef01234567".into()),
                dirty: false,
                edited: false,
            })
        );

        let dirty = "\
# branch.oid deadbeef
# branch.head main
1 .M N... 100644 100644 100644 a a src/lib.rs
? nuevo.txt
";
        assert_eq!(
            parse_tree_state(dirty),
            Some(TreeState {
                head: Some("deadbeef".into()),
                dirty: true,
                edited: true,
            })
        );

        for (line, edited) in [
            ("? nuevo.txt", false),
            ("1 .M N... 100644 100644 100644 a a src/lib.rs", true),
            ("1 A. N... 000000 100644 100644 0 a agregado.rs", true),
            ("2 R. N... 100644 100644 100644 a a R100 b.rs\ta.rs", true),
            (
                "u UU N... 100644 100644 100644 100644 a b c src/lib.rs",
                true,
            ),
        ] {
            assert_eq!(
                parse_tree_state(&format!("# branch.oid deadbeef\n{line}\n")),
                Some(TreeState {
                    head: Some("deadbeef".into()),
                    dirty: true,
                    edited,
                }),
                "{line}"
            );
        }

        let initial_clean = "\
# branch.oid (initial)
# branch.head main
";
        assert_eq!(
            parse_tree_state(initial_clean),
            Some(TreeState {
                head: None,
                dirty: false,
                edited: false,
            })
        );

        let initial_dirty = "\
# branch.oid (initial)
# branch.head main
? archivo.rs
";
        assert_eq!(
            parse_tree_state(initial_dirty),
            Some(TreeState {
                head: None,
                dirty: true,
                edited: false,
            })
        );

        assert_eq!(parse_tree_state("# branch.head main\n"), None);
        assert_eq!(parse_tree_state(""), None);
    }

    #[test]
    fn verification_covers_solo_si_paso_mismo_head_y_arbol_limpio() {
        let passed = Verification {
            outcome: VerifyOutcome::Passed,
            head: Some("abc123".into()),
            finished: 100,
            steps: Vec::new(),
        };
        let clean_same = TreeState {
            head: Some("abc123".into()),
            dirty: false,
            edited: false,
        };
        assert!(passed.covers(&clean_same));

        let dirty_same = TreeState {
            head: Some("abc123".into()),
            dirty: true,
            edited: false,
        };
        assert!(!passed.covers(&dirty_same));

        let clean_other = TreeState {
            head: Some("def456".into()),
            dirty: false,
            edited: false,
        };
        assert!(!passed.covers(&clean_other));

        let failed = Verification {
            outcome: VerifyOutcome::Failed,
            ..passed.clone()
        };
        assert!(!failed.covers(&clean_same));

        let skipped = Verification {
            outcome: VerifyOutcome::Skipped,
            ..passed.clone()
        };
        assert!(!skipped.covers(&clean_same));

        let no_head = Verification {
            head: None,
            ..passed
        };
        let tree_no_head = TreeState {
            head: None,
            dirty: false,
            edited: false,
        };
        assert!(!no_head.covers(&tree_no_head));
        assert!(!no_head.covers(&clean_same));
    }

    #[test]
    fn verify_step_guarda_el_comando_y_lee_pasos_anteriores_sin_el() {
        let before = r#"{"name":"Tests","end":"passed","code":0,"secs":3}"#;
        let mut step: VerifyStep = serde_json::from_str(before).unwrap();
        assert_eq!(step.run, None);
        assert_eq!(serde_json::to_string(&step).unwrap(), before);

        step.run = Some("cargo test".into());
        let json = serde_json::to_string(&step).unwrap();
        assert!(json.contains(r#""run":"cargo test""#));
        assert_eq!(serde_json::from_str::<VerifyStep>(&json).unwrap(), step);
    }

    #[test]
    fn verify_step_describe_cubre_todos_los_finales() {
        let step = |end, code| VerifyStep {
            name: "Tests".into(),
            run: None,
            end,
            code,
            secs: 5,
        };
        assert_eq!(step(StepEnd::Passed, Some(0)).describe(), "Tests: pasó");
        assert_eq!(
            step(StepEnd::Failed, Some(101)).describe(),
            "Tests: falló (código 101)"
        );
        assert_eq!(step(StepEnd::Failed, None).describe(), "Tests: falló");
        assert_eq!(
            step(StepEnd::TimedOut, None).describe(),
            "Tests: superó el tiempo máximo"
        );
    }

    #[test]
    fn clean_output_limpia_ansi_controles_y_retornos() {
        assert_eq!(
            clean_output("\x1b[31;1merror\x1b[0m: fallo en \x1b[36mverificación\x1b[0m"),
            "error: fallo en verificación"
        );
        assert_eq!(
            clean_output("\x1b]8;;https://ejemplo.test\x07enlace\x1b]8;;\x07"),
            "enlace"
        );
        assert_eq!(
            clean_output("\x1b]8;;https://ejemplo.test\x1b\\enlace\x1b]8;;\x1b\\"),
            "enlace"
        );
        assert_eq!(clean_output("\x1bMhola\x1b7\x1b(Bmundo"), "holamundo");
        assert_eq!(clean_output("a\x00\x07\x08\tb\x7fc\nd"), "a\tbc\nd");
        assert_eq!(
            clean_output("compilando 10%\rcompilando 50%\rcompilando 100%\n"),
            "compilando 100%\n"
        );
        assert_eq!(clean_output("primera\r\nsegunda\r\n"), "primera\nsegunda\n");
        assert_eq!(
            clean_output("10%\r\x1b[32m100%\x1b[0m\r\nlisto\r\n"),
            "100%\nlisto\n"
        );
        assert_eq!(clean_output("texto\x1b[31"), "texto");
        assert_eq!(clean_output("texto\x1b]8;;https://cortado"), "texto");
        assert_eq!(clean_output("texto\x1b"), "texto");
    }

    #[test]
    fn output_tail_recorta_por_lineas_y_caracteres() {
        assert_eq!(output_tail("uno\ndos\n\n\n", 5, 100), "uno\ndos");
        assert_eq!(output_tail("\n  \n\n", 5, 100), "");
        assert_eq!(
            output_tail("uno\ndos\ntres\ncuatro\n", 2, 100),
            "[…]\ntres\ncuatro"
        );
        assert_eq!(output_tail("aaaa\nbbbb\ncccc", 10, 9), "[…]\nbbbb\ncccc");
        assert_eq!(output_tail("aaaa\nbbbb\ncccc", 10, 8), "[…]\ncccc");
        assert_eq!(output_tail("áéíóúñ", 5, 3), "[…]\nóúñ");
        assert_eq!(output_tail("primera\nsegunda_larga", 5, 5), "[…]\nlarga");
    }

    #[test]
    fn log_file_name_normaliza_indice_y_nombre() {
        assert_eq!(log_file_name(0, "Tests (Rust)"), "1-tests-rust.log");
        assert_eq!(log_file_name(2, "  Clippy --all  "), "3-clippy-all.log");
        assert_eq!(log_file_name(0, "!!! ---"), "1.log");
        assert_eq!(log_file_name(4, ""), "5.log");
        assert_eq!(log_file_name(1, "Verificación"), "2-verificaci-n.log");
    }

    #[test]
    fn failure_message_dos_fallidos_y_uno_que_paso() {
        let paso = VerifyStep {
            name: "Formato".into(),
            run: None,
            end: StepEnd::Passed,
            code: Some(0),
            secs: 1,
        };
        let clippy = VerifyStep {
            name: "Clippy".into(),
            run: None,
            end: StepEnd::Failed,
            code: Some(101),
            secs: 4,
        };
        let tests = VerifyStep {
            name: "Tests".into(),
            run: None,
            end: StepEnd::TimedOut,
            code: None,
            secs: 60,
        };
        let reports = [
            StepReport {
                step: &paso,
                output: "todo bien\n",
                log: Path::new("/tmp/1-formato.log"),
            },
            StepReport {
                step: &clippy,
                output: "error: variable sin usar\n",
                log: Path::new("/tmp/2-clippy.log"),
            },
            StepReport {
                step: &tests,
                output: "test lento ... esperando\n",
                log: Path::new("/tmp/3-tests.log"),
            },
        ];

        let esperado = "\
La verificación del commit abc1234 falló (intento 2 de 3).

Formato: pasó
Clippy: falló (código 101)
Tests: superó el tiempo máximo

Final de la salida de «Clippy» (completa en /tmp/2-clippy.log):
error: variable sin usar

Final de la salida de «Tests» (completa en /tmp/3-tests.log):
test lento ... esperando

Corrige los fallos, haz commit y repite los pasos de entrega: hw task pr si corresponde y hw task done. La tarea no queda entregada hasta que la verificación pase.";

        assert_eq!(
            failure_message(Some("abc1234567890"), &reports, 2, 3),
            esperado
        );
    }

    #[test]
    fn failure_message_ultimo_intento() {
        let tests = VerifyStep {
            name: "Tests".into(),
            run: None,
            end: StepEnd::Failed,
            code: Some(1),
            secs: 3,
        };
        let reports = [StepReport {
            step: &tests,
            output: "falló el test\n",
            log: Path::new("/tmp/1-tests.log"),
        }];

        let esperado = "\
La verificación del commit abc1234 falló (intento 3 de 3).

Tests: falló (código 1)

Final de la salida de «Tests» (completa en /tmp/1-tests.log):
falló el test

Era el último intento: la persona ya recibió la tarea con la verificación fallida. No sigas intentándolo; explica en tu respuesta qué falla y qué probaste.";

        assert_eq!(failure_message(Some("abc1234"), &reports, 3, 3), esperado);
        assert!(failure_message(Some("abc1234"), &reports, 4, 3).ends_with(
            "Era el último intento: la persona ya recibió la tarea con la verificación fallida. No sigas intentándolo; explica en tu respuesta qué falla y qué probaste."
        ));
    }

    #[test]
    fn failure_message_sin_commit_y_sin_salida() {
        let tests = VerifyStep {
            name: "Tests".into(),
            run: None,
            end: StepEnd::Failed,
            code: None,
            secs: 2,
        };
        let reports = [StepReport {
            step: &tests,
            output: "   \n\t\n",
            log: Path::new("/tmp/1-tests.log"),
        }];

        let esperado = "\
La verificación falló (intento 1 de 3).

Tests: falló

«Tests» no escribió nada.

Corrige los fallos, haz commit y repite los pasos de entrega: hw task pr si corresponde y hw task done. La tarea no queda entregada hasta que la verificación pase.";

        assert_eq!(failure_message(None, &reports, 1, 3), esperado);
    }

    #[test]
    fn failure_message_salidas_que_pasan_del_total() {
        let paso = |name: &str| VerifyStep {
            name: name.into(),
            run: None,
            end: StepEnd::Failed,
            code: Some(1),
            secs: 1,
        };
        let s1 = paso("Uno");
        let s2 = paso("Dos");
        let s3 = paso("Tres");
        let s4 = paso("Cuatro");
        let bloque_a = "a".repeat(3000);
        let bloque_b = "b".repeat(3000);
        let bloque_c = "c".repeat(3000);
        let bloque_d = "d".repeat(500);
        let reports = [
            StepReport {
                step: &s1,
                output: &bloque_a,
                log: Path::new("/tmp/1-uno.log"),
            },
            StepReport {
                step: &s2,
                output: &bloque_b,
                log: Path::new("/tmp/2-dos.log"),
            },
            StepReport {
                step: &s3,
                output: &bloque_c,
                log: Path::new("/tmp/3-tres.log"),
            },
            StepReport {
                step: &s4,
                output: &bloque_d,
                log: Path::new("/tmp/4-cuatro.log"),
            },
        ];

        let esperado = format!(
            "\
La verificación del commit deadbee falló (intento 1 de 2).

Uno: falló (código 1)
Dos: falló (código 1)
Tres: falló (código 1)
Cuatro: falló (código 1)

Final de la salida de «Uno» (completa en /tmp/1-uno.log):
{bloque_a}

Final de la salida de «Dos» (completa en /tmp/2-dos.log):
{bloque_b}

Final de la salida de «Tres» (completa en /tmp/3-tres.log):
{bloque_c}

Salida completa de «Cuatro» en /tmp/4-cuatro.log.

Corrige los fallos, haz commit y repite los pasos de entrega: hw task pr si corresponde y hw task done. La tarea no queda entregada hasta que la verificación pase."
        );

        assert_eq!(failure_message(Some("deadbeef"), &reports, 1, 2), esperado);
    }

    #[test]
    fn mensajes_de_espera_y_cambios() {
        assert_eq!(
            waiting_message("2 de 3, Tests"),
            "La verificación sigue en marcha (2 de 3, Tests). Vuelve a ejecutar hw task done para esperar el resultado: no empieza de nuevo. La tarea todavía no está entregada."
        );
        assert_eq!(
            dirty_message(),
            "Hay cambios sin commit. La verificación corre sobre un commit: haz commit de todo, sin dejar cambios sueltos, y vuelve a ejecutar hw task done. Este aviso no gasta un intento."
        );
        assert_eq!(
            changed_message(),
            "El código cambió mientras se verificaba, así que el resultado no sirve. Revisa git status: si los cambios son tuyos, haz commit; si los dejó uno de los comandos (un archivo generado, por ejemplo), agrégalo al commit o a .gitignore, según corresponda. Después vuelve a ejecutar hw task done. Este aviso no gasta un intento."
        );
    }
}
