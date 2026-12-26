use std::fmt::Write;

use crate::verify::{
    MAX_STEP_TAIL_CHARS, MAX_STEP_TAIL_LINES, MAX_TOTAL_TAIL_CHARS, clean_output, output_tail,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRef {
    pub repo: String,
    pub id: String,
}

fn valid_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.starts_with('-')
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_ascii_digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

pub fn job_ref(check_url: &str, pr_url: &str) -> Option<JobRef> {
    let pr_rest = pr_url.strip_prefix("https://")?;
    let mut parts = pr_rest.split('/');
    let host = parts.next()?;
    let owner = parts.next()?;
    let name = parts.next()?;
    if parts.next()? != "pull" {
        return None;
    }
    let number = parts.next()?;
    if parts.next().is_some()
        || !valid_segment(host)
        || !valid_segment(owner)
        || !valid_segment(name)
        || !is_ascii_digits(number)
    {
        return None;
    }

    let repo = format!("{host}/{owner}/{name}");
    let prefix = format!("https://{repo}/actions/runs/");
    let check_rest = check_url.strip_prefix(&prefix)?;
    let (run_id, after_job) = check_rest.split_once("/job/")?;
    if !is_ascii_digits(run_id) {
        return None;
    }

    let job_end = after_job.find(['?', '#', '/']).unwrap_or(after_job.len());
    let job_id = &after_job[..job_end];
    if !is_ascii_digits(job_id) {
        return None;
    }

    Some(JobRef {
        repo,
        id: job_id.to_string(),
    })
}

pub fn log_args(job: &JobRef) -> Vec<String> {
    vec![
        "run".into(),
        "view".into(),
        "--job".into(),
        job.id.clone(),
        "--log-failed".into(),
        "-R".into(),
        job.repo.clone(),
    ]
}

fn strip_two_tabs(line: &str) -> &str {
    let Some((_, rest)) = line.split_once('\t') else {
        return line;
    };
    let Some((_, text)) = rest.split_once('\t') else {
        return line;
    };
    text
}

fn strip_timestamp(line: &str) -> &str {
    let bytes = line.as_bytes();
    if bytes.len() < 20 {
        return line;
    }
    let date_time_ok = bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit)
        && bytes[10] == b'T'
        && bytes[11..13].iter().all(u8::is_ascii_digit)
        && bytes[13] == b':'
        && bytes[14..16].iter().all(u8::is_ascii_digit)
        && bytes[16] == b':'
        && bytes[17..19].iter().all(u8::is_ascii_digit);
    if !date_time_ok {
        return line;
    }

    let mut idx = 19;
    if bytes.get(idx) == Some(&b'.') {
        idx += 1;
        let frac_start = idx;
        while bytes.get(idx).is_some_and(u8::is_ascii_digit) {
            idx += 1;
        }
        if idx == frac_start {
            return line;
        }
    }

    if bytes.get(idx) != Some(&b'Z') {
        return line;
    }
    idx += 1;

    match bytes.get(idx) {
        Some(&b' ') => &line[idx + 1..],
        None => &line[idx..],
        Some(_) => line,
    }
}

fn strip_annotation(line: &str) -> Option<&str> {
    let Some(after_open) = line.strip_prefix("##[") else {
        return Some(line);
    };
    let Some((tag, rest)) = after_open.split_once(']') else {
        return Some(line);
    };
    if tag.is_empty()
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Some(line);
    }
    if tag == "endgroup" && rest.trim().is_empty() {
        return None;
    }
    Some(rest)
}

pub fn clean_job_log(raw: &str) -> String {
    let mut lines = Vec::new();
    for line in raw.lines() {
        let line = strip_two_tabs(line);
        let line = line.strip_prefix('\u{feff}').unwrap_or(line);
        let line = strip_timestamp(line);
        let Some(line) = strip_annotation(line) else {
            continue;
        };
        lines.push(line);
    }
    clean_output(&lines.join("\n"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckReport<'a> {
    pub label: &'a str,
    pub url: &'a str,
    pub log: Option<&'a str>,
}

pub fn ci_message(head: &str, reports: &[CheckReport<'_>], attempt: Option<(u32, u32)>) -> String {
    let mut out = String::from("Falló el CI del PR");
    let head = head.trim();
    if !head.is_empty() {
        let short: String = head.chars().take(7).collect();
        let _ = write!(out, " en el commit {short}");
    }
    if let Some((attempt, attempts)) = attempt {
        let _ = write!(out, " (intento {attempt} de {attempts})");
    }
    out.push('.');

    if !reports.is_empty() {
        out.push('\n');
        for report in reports {
            let _ = write!(out, "\n✗ {}", report.label);
        }
    }

    let mut remaining = MAX_TOTAL_TAIL_CHARS;
    for report in reports {
        out.push_str("\n\n");
        let url = report.url.trim();
        let log = report.log.filter(|s| !s.trim().is_empty());
        if let Some(log) = log
            && remaining > 0
        {
            let tail = output_tail(log, MAX_STEP_TAIL_LINES, MAX_STEP_TAIL_CHARS.min(remaining));
            remaining = remaining.saturating_sub(tail.chars().count());
            if url.is_empty() {
                let _ = write!(out, "Final del registro de «{}»:\n{tail}", report.label);
            } else {
                let _ = write!(
                    out,
                    "Final del registro de «{}» (completo en {url}):\n{tail}",
                    report.label
                );
            }
        } else if !url.is_empty() {
            let _ = write!(out, "El registro de «{}» está en {url}.", report.label);
        } else {
            let _ = write!(out, "No se pudo leer el registro de «{}».", report.label);
        }
    }

    out.push_str(
        "\n\nSi el fallo viene de tu cambio, corrígelo, haz commit y repite los pasos de entrega: hw task pr y hw task done. Si no viene de tu cambio, no toques nada: vuelve a entregar con hw task done y explica en el resumen por qué falla.",
    );

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_ref_extrae_repo_e_id_en_urls_validas() {
        let pr = "https://github.com/org-1/repo_2.rs/pull/42";
        assert_eq!(
            job_ref(
                "https://github.com/org-1/repo_2.rs/actions/runs/123456/job/789012",
                pr,
            ),
            Some(JobRef {
                repo: "github.com/org-1/repo_2.rs".into(),
                id: "789012".into(),
            })
        );
        assert_eq!(
            job_ref(
                "https://github.com/org-1/repo_2.rs/actions/runs/123456/job/789012?pr=7",
                pr,
            ),
            Some(JobRef {
                repo: "github.com/org-1/repo_2.rs".into(),
                id: "789012".into(),
            })
        );
        assert_eq!(
            job_ref(
                "https://github.com/org-1/repo_2.rs/actions/runs/123456/job/789012#step:3:1",
                pr,
            ),
            Some(JobRef {
                repo: "github.com/org-1/repo_2.rs".into(),
                id: "789012".into(),
            })
        );
        assert_eq!(
            job_ref(
                "https://github.com/org-1/repo_2.rs/actions/runs/123456/job/789012/",
                pr,
            ),
            Some(JobRef {
                repo: "github.com/org-1/repo_2.rs".into(),
                id: "789012".into(),
            })
        );
        assert_eq!(
            job_ref(
                "https://git.empresa.internal/equipo/proyecto/actions/runs/99/job/555?pr=3",
                "https://git.empresa.internal/equipo/proyecto/pull/3",
            ),
            Some(JobRef {
                repo: "git.empresa.internal/equipo/proyecto".into(),
                id: "555".into(),
            })
        );
    }

    #[test]
    fn job_ref_rechaza_otro_repo_otro_host_ids_invalidos_y_urls_mal_formadas() {
        let pr = "https://github.com/org/repo/pull/10";
        assert_eq!(
            job_ref("https://github.com/org/otro/actions/runs/123/job/456", pr,),
            None
        );
        assert_eq!(
            job_ref("https://gitlab.com/org/repo/actions/runs/123/job/456", pr,),
            None
        );
        assert_eq!(
            job_ref("https://github.com/org/repo/actions/runs/12a/job/456", pr,),
            None
        );
        assert_eq!(
            job_ref("https://github.com/org/repo/actions/runs/123/job/45b", pr,),
            None
        );
        assert_eq!(
            job_ref("https://github.com/org/repo/actions/runs//job/456", pr,),
            None
        );
        assert_eq!(
            job_ref("https://github.com/org/repo/actions/runs/123/job/", pr,),
            None
        );
        assert_eq!(
            job_ref("https://github.com/org/repo/actions/runs/123", pr),
            None
        );
        assert_eq!(
            job_ref(
                "https://github.com/org/repo/actions/runs/123/job/456",
                "https://github.com/org/repo/issues/10",
            ),
            None
        );
        assert_eq!(
            job_ref(
                "https://github.com/org/repo/actions/runs/123/job/456",
                "http://github.com/org/repo/pull/10",
            ),
            None
        );
        assert_eq!(
            job_ref(
                "https://github.com/org/repo/actions/runs/123/job/456",
                "https://github.com/org/repo/pull/abc",
            ),
            None
        );
        assert_eq!(
            job_ref(
                "https://github.com/-org/repo/actions/runs/123/job/456",
                "https://github.com/-org/repo/pull/10",
            ),
            None
        );
        assert_eq!(
            job_ref(
                "https://-github.com/org/repo/actions/runs/123/job/456",
                "https://-github.com/org/repo/pull/10",
            ),
            None
        );
        assert_eq!(
            job_ref(
                "https://github.com/org/-repo/actions/runs/123/job/456",
                "https://github.com/org/-repo/pull/10",
            ),
            None
        );
    }

    #[test]
    fn log_args_construye_argumentos_de_gh() {
        let job = JobRef {
            repo: "github.com/org/repo".into(),
            id: "789012".into(),
        };
        assert_eq!(
            log_args(&job),
            vec![
                "run",
                "view",
                "--job",
                "789012",
                "--log-failed",
                "-R",
                "github.com/org/repo",
            ]
        );
    }

    #[test]
    fn clean_job_log_limpia_tabuladores_bom_fechas_anotaciones_y_ansi() {
        let raw = concat!(
            "test\tRun tests\t\u{feff}2026-12-26T10:11:12.1234567Z ##[group]cargo test\n",
            "test\tRun tests\t2026-12-26T10:11:13.0000000Z \x1b[31;1merror\x1b[0m: falló\n",
            "test\tRun tests\t2026-12-26T10:11:14.1234567Z ##[error]Process completed with exit code 1.\n",
            "test\tRun tests\t2026-12-26T10:11:15.1234567Z ##[endgroup]\n",
            "test\tRun tests\t2026-12-26T10:11:16Z columna\tcon\ttab\n",
            "linea sin tabuladores\n",
        );

        assert_eq!(
            clean_job_log(raw),
            concat!(
                "cargo test\n",
                "error: falló\n",
                "Process completed with exit code 1.\n",
                "columna\tcon\ttab\n",
                "linea sin tabuladores",
            )
        );
    }

    #[test]
    fn ci_message_con_intento_con_y_sin_registro() {
        let reports = [
            CheckReport {
                label: "CI / test",
                url: "https://github.com/org/repo/actions/runs/1/job/10",
                log: Some("error: falló el test\n"),
            },
            CheckReport {
                label: "CI / lint",
                url: "https://github.com/org/repo/actions/runs/1/job/11",
                log: None,
            },
        ];

        let esperado = "\
Falló el CI del PR en el commit abc1234 (intento 1 de 3).

✗ CI / test
✗ CI / lint

Final del registro de «CI / test» (completo en https://github.com/org/repo/actions/runs/1/job/10):
error: falló el test

El registro de «CI / lint» está en https://github.com/org/repo/actions/runs/1/job/11.

Si el fallo viene de tu cambio, corrígelo, haz commit y repite los pasos de entrega: hw task pr y hw task done. Si no viene de tu cambio, no toques nada: vuelve a entregar con hw task done y explica en el resumen por qué falla.";

        assert_eq!(
            ci_message("abc1234567890", &reports, Some((1, 3))),
            esperado
        );
    }

    #[test]
    fn ci_message_sin_intento_y_sin_url() {
        let reports = [
            CheckReport {
                label: "CI / test",
                url: "",
                log: Some("fallo local\n"),
            },
            CheckReport {
                label: "CI / lint",
                url: "   ",
                log: Some("   \n\t\n"),
            },
            CheckReport {
                label: "CI / build",
                url: "",
                log: None,
            },
        ];

        let esperado = "\
Falló el CI del PR en el commit abc1234.

✗ CI / test
✗ CI / lint
✗ CI / build

Final del registro de «CI / test»:
fallo local

No se pudo leer el registro de «CI / lint».

No se pudo leer el registro de «CI / build».

Si el fallo viene de tu cambio, corrígelo, haz commit y repite los pasos de entrega: hw task pr y hw task done. Si no viene de tu cambio, no toques nada: vuelve a entregar con hw task done y explica en el resumen por qué falla.";

        assert_eq!(ci_message("abc1234", &reports, None), esperado);
    }

    #[test]
    fn ci_message_con_head_vacio() {
        let reports = [CheckReport {
            label: "CI / test",
            url: "https://ejemplo.test/1",
            log: None,
        }];

        let con_intento = "\
Falló el CI del PR (intento 2 de 3).

✗ CI / test

El registro de «CI / test» está en https://ejemplo.test/1.

Si el fallo viene de tu cambio, corrígelo, haz commit y repite los pasos de entrega: hw task pr y hw task done. Si no viene de tu cambio, no toques nada: vuelve a entregar con hw task done y explica en el resumen por qué falla.";

        assert_eq!(ci_message("", &reports, Some((2, 3))), con_intento);

        let sin_intento = "\
Falló el CI del PR.

✗ CI / test

El registro de «CI / test» está en https://ejemplo.test/1.

Si el fallo viene de tu cambio, corrígelo, haz commit y repite los pasos de entrega: hw task pr y hw task done. Si no viene de tu cambio, no toques nada: vuelve a entregar con hw task done y explica en el resumen por qué falla.";

        assert_eq!(ci_message("   ", &reports, None), sin_intento);
    }

    #[test]
    fn ci_message_respeta_limites_de_lineas_y_caracteres() {
        let muchas_lineas = (1..=50)
            .map(|n| format!("linea {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let esperado_lineas = format!(
            "[…]\n{}",
            (11..=50)
                .map(|n| format!("linea {n}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let msg_lineas = ci_message(
            "deadbeef",
            &[CheckReport {
                label: "Lineas",
                url: "https://ejemplo.test/lineas",
                log: Some(&muchas_lineas),
            }],
            None,
        );
        assert!(msg_lineas.contains(&format!(
            "Final del registro de «Lineas» (completo en https://ejemplo.test/lineas):\n{esperado_lineas}\n\n"
        )));

        let bloque_a = "a".repeat(3000);
        let bloque_b = "b".repeat(3000);
        let bloque_c = "c".repeat(3000);
        let bloque_d = "d".repeat(500);
        let bloque_e = "e".repeat(500);
        let reports = [
            CheckReport {
                label: "Uno",
                url: "https://ejemplo.test/1",
                log: Some(&bloque_a),
            },
            CheckReport {
                label: "Dos",
                url: "https://ejemplo.test/2",
                log: Some(&bloque_b),
            },
            CheckReport {
                label: "Tres",
                url: "https://ejemplo.test/3",
                log: Some(&bloque_c),
            },
            CheckReport {
                label: "Cuatro",
                url: "https://ejemplo.test/4",
                log: Some(&bloque_d),
            },
            CheckReport {
                label: "Cinco",
                url: "",
                log: Some(&bloque_e),
            },
        ];

        let esperado = format!(
            "\
Falló el CI del PR en el commit deadbee (intento 1 de 2).

✗ Uno
✗ Dos
✗ Tres
✗ Cuatro
✗ Cinco

Final del registro de «Uno» (completo en https://ejemplo.test/1):
{bloque_a}

Final del registro de «Dos» (completo en https://ejemplo.test/2):
{bloque_b}

Final del registro de «Tres» (completo en https://ejemplo.test/3):
{bloque_c}

El registro de «Cuatro» está en https://ejemplo.test/4.

No se pudo leer el registro de «Cinco».

Si el fallo viene de tu cambio, corrígelo, haz commit y repite los pasos de entrega: hw task pr y hw task done. Si no viene de tu cambio, no toques nada: vuelve a entregar con hw task done y explica en el resumen por qué falla."
        );

        assert_eq!(ci_message("deadbeef", &reports, Some((1, 2))), esperado);
    }
}
