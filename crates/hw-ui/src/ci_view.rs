use hw_core::pr::{CheckState, PrCheck, PrStatus};

use crate::verify_view::VerifyTone;

const MAX_CHECKS: usize = 20;

pub(crate) struct CiInput<'a> {
    pub(crate) status: Option<&'a PrStatus>,
    pub(crate) waiting: bool,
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

    lines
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
    use hw_core::pr::{PrChecks, PrPhase};

    use super::*;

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
        assert_eq!(
            ci_lines(&CiInput {
                status: None,
                waiting: false,
            }),
            vec![]
        );
        assert_eq!(
            ci_lines(&CiInput {
                status: None,
                waiting: true,
            }),
            vec![CiLine {
                text: "Esperando los checks del PR".to_string(),
                tone: VerifyTone::Dim,
                check: None,
            }]
        );

        let empty = pr_status(Vec::new());
        assert_eq!(
            ci_lines(&CiInput {
                status: Some(&empty),
                waiting: false,
            }),
            vec![]
        );
        assert_eq!(
            ci_lines(&CiInput {
                status: Some(&empty),
                waiting: true,
            }),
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

        let lines = ci_lines(&CiInput {
            status: Some(&status),
            waiting: true,
        });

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

        let lines = ci_lines(&CiInput {
            status: Some(&status),
            waiting: false,
        });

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
        let exact_lines = ci_lines(&CiInput {
            status: Some(&exact_status),
            waiting: false,
        });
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
        let many_lines = ci_lines(&CiInput {
            status: Some(&many_status),
            waiting: false,
        });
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
}
