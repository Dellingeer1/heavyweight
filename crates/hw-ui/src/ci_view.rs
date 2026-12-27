use hw_core::pr::{CheckState, PrCheck, PrPhase, PrStatus};

use crate::verify_view::VerifyTone;

const MAX_CHECKS: usize = 20;

pub(crate) struct CiInput<'a> {
    pub(crate) status: Option<&'a PrStatus>,
    pub(crate) waiting: bool,
    pub(crate) holding: bool,
    pub(crate) sent: Option<&'a str>,
    pub(crate) failures: u32,
    pub(crate) attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CiLine {
    pub(crate) text: String,
    pub(crate) tone: VerifyTone,
    pub(crate) check: Option<usize>,
}

pub(crate) fn ci_lines(input: &CiInput<'_>) -> Vec<CiLine> {
    let list = input
        .status
        .map(|status| status.list.as_slice())
        .unwrap_or(&[]);
    if list.is_empty() {
        if input.waiting {
            return vec![CiLine {
                text: "Esperando los checks del PR".to_string(),
                tone: VerifyTone::Dim,
                check: None,
            }];
        }
        return Vec::new();
    }

    let mut lines: Vec<CiLine> = list
        .iter()
        .take(MAX_CHECKS)
        .enumerate()
        .map(|(index, check)| check_line(index, check))
        .collect();

    if list.len() > MAX_CHECKS {
        let rest = list.len() - MAX_CHECKS;
        lines.push(CiLine {
            text: format!("y {rest} más en el PR"),
            tone: VerifyTone::Dim,
            check: None,
        });
    }

    if let Some(status) = input.status
        && status.failed_checks().next().is_some()
        && let Some(line) = failure_status_line(input, status)
    {
        lines.push(line);
    }

    lines
}

pub(crate) fn can_send_ci(input: &CiInput<'_>) -> bool {
    if input.holding {
        return false;
    }
    let Some(status) = input.status else {
        return false;
    };
    status.phase == PrPhase::Open && !status.is_running() && status.failed_checks().next().is_some()
}

fn failure_status_line(input: &CiInput<'_>, status: &PrStatus) -> Option<CiLine> {
    if input.holding {
        return Some(CiLine {
            text: "El fallo le llega al agente cuando termine su turno".to_string(),
            tone: VerifyTone::Normal,
            check: None,
        });
    }
    if input.sent == Some(status.head.as_str()) {
        let text = if input.failures > 0 {
            format!(
                "El agente recibió este fallo · intento {} de {}",
                input.failures, input.attempts
            )
        } else {
            "El agente recibió este fallo".to_string()
        };
        return Some(CiLine {
            text,
            tone: VerifyTone::Dim,
            check: None,
        });
    }
    if input.failures > 0 && input.failures >= input.attempts {
        let text = if input.failures == 1 {
            "Ya no vuelve solo al agente".to_string()
        } else {
            format!(
                "Falló {} veces seguidas: ya no vuelve solo al agente",
                input.failures
            )
        };
        return Some(CiLine {
            text,
            tone: VerifyTone::Bad,
            check: None,
        });
    }
    None
}

fn check_line(index: usize, check: &PrCheck) -> CiLine {
    let label = check.label();
    let (text, tone) = match check.state {
        CheckState::Passed => (format!("✓ {label}"), VerifyTone::Good),
        CheckState::Failed => (format!("✗ {label} · falló"), VerifyTone::Bad),
        CheckState::ActionRequired => {
            (format!("✗ {label} · pide una acción tuya"), VerifyTone::Bad)
        }
        CheckState::Cancelled => (format!("✗ {label} · cancelado"), VerifyTone::Bad),
        CheckState::Running => (format!("… {label} · en curso"), VerifyTone::Normal),
        CheckState::Skipped => (format!("– {label} · omitido"), VerifyTone::Dim),
    };
    let check_index = (!check.url.is_empty()).then_some(index);
    CiLine {
        text,
        tone,
        check: check_index,
    }
}

#[cfg(test)]
mod tests {
    use hw_core::pr::PrChecks;

    use super::*;

    fn ci_input(status: Option<&PrStatus>, waiting: bool) -> CiInput<'_> {
        CiInput {
            status,
            waiting,
            holding: false,
            sent: None,
            failures: 0,
            attempts: 3,
        }
    }

    fn pr_status(list: Vec<PrCheck>) -> PrStatus {
        PrStatus {
            phase: PrPhase::Open,
            draft: false,
            checks: PrChecks::None,
            list,
            changes_requested: false,
            approved: false,
            conflict: false,
            head: "abc1234".to_string(),
        }
    }

    fn pr_check(name: &str, workflow: &str, state: CheckState, url: &str) -> PrCheck {
        PrCheck {
            name: name.to_string(),
            workflow: workflow.to_string(),
            state,
            url: url.to_string(),
            external: false,
        }
    }

    #[test]
    fn vacio_con_y_sin_espera() {
        assert_eq!(ci_lines(&ci_input(None, false)), vec![]);
        assert_eq!(
            ci_lines(&ci_input(None, true)),
            vec![CiLine {
                text: "Esperando los checks del PR".to_string(),
                tone: VerifyTone::Dim,
                check: None,
            }]
        );

        let empty = pr_status(Vec::new());
        assert_eq!(ci_lines(&ci_input(Some(&empty), false)), vec![]);
        assert_eq!(
            ci_lines(&ci_input(Some(&empty), true)),
            vec![CiLine {
                text: "Esperando los checks del PR".to_string(),
                tone: VerifyTone::Dim,
                check: None,
            }]
        );
    }

    #[test]
    fn cada_estado_en_el_orden_de_la_lista() {
        let status = pr_status(vec![
            pr_check("test", "CI", CheckState::Passed, "https://example.com/0"),
            pr_check("clippy", "", CheckState::Failed, "https://example.com/1"),
            pr_check(
                "deploy",
                "Release",
                CheckState::ActionRequired,
                "https://example.com/2",
            ),
            pr_check("lint", "", CheckState::Cancelled, "https://example.com/3"),
            pr_check("build", "CI", CheckState::Running, "https://example.com/4"),
            pr_check("docs", "", CheckState::Skipped, "https://example.com/5"),
        ]);

        let lines = ci_lines(&ci_input(Some(&status), true));

        assert_eq!(
            lines,
            vec![
                CiLine {
                    text: "✓ CI / test".to_string(),
                    tone: VerifyTone::Good,
                    check: Some(0),
                },
                CiLine {
                    text: "✗ clippy · falló".to_string(),
                    tone: VerifyTone::Bad,
                    check: Some(1),
                },
                CiLine {
                    text: "✗ Release / deploy · pide una acción tuya".to_string(),
                    tone: VerifyTone::Bad,
                    check: Some(2),
                },
                CiLine {
                    text: "✗ lint · cancelado".to_string(),
                    tone: VerifyTone::Bad,
                    check: Some(3),
                },
                CiLine {
                    text: "… CI / build · en curso".to_string(),
                    tone: VerifyTone::Normal,
                    check: Some(4),
                },
                CiLine {
                    text: "– docs · omitido".to_string(),
                    tone: VerifyTone::Dim,
                    check: Some(5),
                },
            ]
        );
    }

    #[test]
    fn sin_enlace_deja_check_en_none() {
        let status = pr_status(vec![
            pr_check("sin_url", "", CheckState::Passed, ""),
            pr_check("con_url", "", CheckState::Failed, "https://example.com/1"),
            pr_check("otro_sin_url", "CI", CheckState::Running, ""),
        ]);

        let lines = ci_lines(&ci_input(Some(&status), false));

        assert_eq!(
            lines,
            vec![
                CiLine {
                    text: "✓ sin_url".to_string(),
                    tone: VerifyTone::Good,
                    check: None,
                },
                CiLine {
                    text: "✗ con_url · falló".to_string(),
                    tone: VerifyTone::Bad,
                    check: Some(1),
                },
                CiLine {
                    text: "… CI / otro_sin_url · en curso".to_string(),
                    tone: VerifyTone::Normal,
                    check: None,
                },
            ]
        );
    }

    #[test]
    fn limita_a_veinte_checks_y_muestra_el_resto() {
        let exact: Vec<PrCheck> = (0..20)
            .map(|i| {
                pr_check(
                    &format!("check-{i}"),
                    "",
                    CheckState::Passed,
                    &format!("https://example.com/{i}"),
                )
            })
            .collect();
        let exact_status = pr_status(exact);
        let exact_lines = ci_lines(&ci_input(Some(&exact_status), false));
        assert_eq!(exact_lines.len(), 20);
        assert_eq!(
            exact_lines[19],
            CiLine {
                text: "✓ check-19".to_string(),
                tone: VerifyTone::Good,
                check: Some(19),
            }
        );

        let many: Vec<PrCheck> = (0..23)
            .map(|i| {
                pr_check(
                    &format!("check-{i}"),
                    "",
                    CheckState::Passed,
                    &format!("https://example.com/{i}"),
                )
            })
            .collect();
        let many_status = pr_status(many);
        let many_lines = ci_lines(&ci_input(Some(&many_status), false));
        assert_eq!(many_lines.len(), 21);
        assert_eq!(
            many_lines[19],
            CiLine {
                text: "✓ check-19".to_string(),
                tone: VerifyTone::Good,
                check: Some(19),
            }
        );
        assert_eq!(
            many_lines[20],
            CiLine {
                text: "y 3 más en el PR".to_string(),
                tone: VerifyTone::Dim,
                check: None,
            }
        );
    }

    #[test]
    fn linea_de_estado_del_fallo_y_prioridad() {
        let failed = pr_status(vec![pr_check(
            "test",
            "CI",
            CheckState::Failed,
            "https://example.com/0",
        )]);

        let holding = ci_lines(&CiInput {
            status: Some(&failed),
            waiting: false,
            holding: true,
            sent: Some("abc1234"),
            failures: 3,
            attempts: 3,
        });
        assert_eq!(
            holding.last(),
            Some(&CiLine {
                text: "El fallo le llega al agente cuando termine su turno".to_string(),
                tone: VerifyTone::Normal,
                check: None,
            })
        );

        let sent_with_attempts = ci_lines(&CiInput {
            status: Some(&failed),
            waiting: false,
            holding: false,
            sent: Some("abc1234"),
            failures: 2,
            attempts: 3,
        });
        assert_eq!(
            sent_with_attempts.last(),
            Some(&CiLine {
                text: "El agente recibió este fallo · intento 2 de 3".to_string(),
                tone: VerifyTone::Dim,
                check: None,
            })
        );

        let sent_manual = ci_lines(&CiInput {
            status: Some(&failed),
            waiting: false,
            holding: false,
            sent: Some("abc1234"),
            failures: 0,
            attempts: 3,
        });
        assert_eq!(
            sent_manual.last(),
            Some(&CiLine {
                text: "El agente recibió este fallo".to_string(),
                tone: VerifyTone::Dim,
                check: None,
            })
        );

        let sent_wins_over_exhausted = ci_lines(&CiInput {
            status: Some(&failed),
            waiting: false,
            holding: false,
            sent: Some("abc1234"),
            failures: 3,
            attempts: 3,
        });
        assert_eq!(
            sent_wins_over_exhausted.last(),
            Some(&CiLine {
                text: "El agente recibió este fallo · intento 3 de 3".to_string(),
                tone: VerifyTone::Dim,
                check: None,
            })
        );

        let exhausted_many = ci_lines(&CiInput {
            status: Some(&failed),
            waiting: false,
            holding: false,
            sent: Some("otro"),
            failures: 3,
            attempts: 3,
        });
        assert_eq!(
            exhausted_many.last(),
            Some(&CiLine {
                text: "Falló 3 veces seguidas: ya no vuelve solo al agente".to_string(),
                tone: VerifyTone::Bad,
                check: None,
            })
        );

        let exhausted_one = ci_lines(&CiInput {
            status: Some(&failed),
            waiting: false,
            holding: false,
            sent: None,
            failures: 1,
            attempts: 1,
        });
        assert_eq!(
            exhausted_one.last(),
            Some(&CiLine {
                text: "Ya no vuelve solo al agente".to_string(),
                tone: VerifyTone::Bad,
                check: None,
            })
        );
    }

    #[test]
    fn sin_checks_fallidos_no_agrega_linea_de_fallo() {
        let passed = pr_status(vec![
            pr_check("test", "CI", CheckState::Passed, "https://example.com/0"),
            pr_check("lint", "", CheckState::Cancelled, "https://example.com/1"),
        ]);

        let lines = ci_lines(&CiInput {
            status: Some(&passed),
            waiting: false,
            holding: true,
            sent: Some("abc1234"),
            failures: 3,
            attempts: 3,
        });
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn can_send_ci_requiere_pr_abierto_con_fallo_sin_en_curso_ni_pendiente() {
        let failed = pr_status(vec![pr_check(
            "test",
            "CI",
            CheckState::Failed,
            "https://example.com/0",
        )]);
        assert!(can_send_ci(&ci_input(Some(&failed), false)));
        assert!(!can_send_ci(&ci_input(None, false)));
        assert!(!can_send_ci(&CiInput {
            holding: true,
            ..ci_input(Some(&failed), false)
        }));

        let mut closed = failed.clone();
        closed.phase = PrPhase::Closed;
        assert!(!can_send_ci(&ci_input(Some(&closed), false)));

        let mut merged = failed.clone();
        merged.phase = PrPhase::Merged;
        assert!(!can_send_ci(&ci_input(Some(&merged), false)));

        let running = pr_status(vec![
            pr_check("test", "CI", CheckState::Failed, ""),
            pr_check("build", "CI", CheckState::Running, ""),
        ]);
        assert!(!can_send_ci(&ci_input(Some(&running), false)));

        let passed = pr_status(vec![pr_check("test", "CI", CheckState::Passed, "")]);
        assert!(!can_send_ci(&ci_input(Some(&passed), false)));

        let cancelled = pr_status(vec![pr_check("lint", "", CheckState::Cancelled, "")]);
        assert!(!can_send_ci(&ci_input(Some(&cancelled), false)));
    }
}
