use hw_core::verify::{StepEnd, TreeState, Verification, VerifyOutcome, VerifyStep};

use crate::verify::VerifyPhase;

pub(crate) struct VerifyInput<'a> {
    pub phase: Option<&'a VerifyPhase>,
    pub verification: Option<&'a Verification>,
    pub tree: Option<&'a TreeState>,
    pub commands: Option<usize>,
    pub projects_error: bool,
    pub ready: bool,
    pub failures: u32,
    pub attempts: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VerifyBadge {
    Running,
    Reviewing,
    Failed,
    Unverified,
    Unreviewed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VerifyTone {
    Normal,
    Good,
    Bad,
    Dim,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VerifyLine {
    pub text: String,
    pub tone: VerifyTone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VerifyActions {
    pub run: bool,
    pub skip: bool,
    pub log: bool,
    pub configure: bool,
}

pub(crate) fn verify_badge(input: &VerifyInput<'_>) -> Option<VerifyBadge> {
    if input.phase.is_some() {
        return Some(VerifyBadge::Running);
    }
    if !input.ready {
        return None;
    }
    match input.verification.map(|v| v.outcome) {
        Some(VerifyOutcome::Passed) => None,
        Some(VerifyOutcome::Failed) => Some(VerifyBadge::Failed),
        Some(VerifyOutcome::Skipped) | None => Some(VerifyBadge::Unverified),
    }
}

pub(crate) fn verify_lines(input: &VerifyInput<'_>) -> Vec<VerifyLine> {
    if let Some(phase) = input.phase {
        return vec![phase_line(phase)];
    }

    if let Some(verification) = input.verification {
        let mut lines = Vec::with_capacity(1 + verification.steps.len());
        lines.push(outcome_line(verification, input));
        lines.extend(verification.steps.iter().map(step_line));
        return lines;
    }

    if input.projects_error {
        return vec![VerifyLine {
            text: "Sin verificar: projects.toml tiene un error".to_string(),
            tone: VerifyTone::Bad,
        }];
    }

    if !has_commands(input.commands) {
        return vec![VerifyLine {
            text: "Sin verificar: el proyecto no tiene comandos aprobados".to_string(),
            tone: VerifyTone::Dim,
        }];
    }

    if !input.ready {
        return Vec::new();
    }

    vec![VerifyLine {
        text: "Sin verificar".to_string(),
        tone: VerifyTone::Dim,
    }]
}

pub(crate) fn verify_actions(input: &VerifyInput<'_>) -> VerifyActions {
    let commands = has_commands(input.commands);
    let failed = input
        .verification
        .is_some_and(|v| v.outcome == VerifyOutcome::Failed);
    VerifyActions {
        run: commands && input.phase.is_none(),
        skip: input.phase.is_some() || (failed && !input.ready),
        log: input.verification.is_some_and(|v| !v.steps.is_empty()),
        configure: !commands && !input.projects_error,
    }
}

fn has_commands(commands: Option<usize>) -> bool {
    commands.is_some_and(|n| n > 0)
}

fn phase_line(phase: &VerifyPhase) -> VerifyLine {
    let text = match phase {
        VerifyPhase::Checking => "Preparando la verificación…".to_string(),
        VerifyPhase::Queued { ahead: 0 } => "En cola".to_string(),
        VerifyPhase::Queued { ahead } => format!("En cola, {ahead} por delante"),
        VerifyPhase::Running {
            index, total, name, ..
        } => format!("Verificando {} de {} · {name}", index + 1, total),
    };
    VerifyLine {
        text,
        tone: VerifyTone::Normal,
    }
}

fn outcome_line(verification: &Verification, input: &VerifyInput<'_>) -> VerifyLine {
    let (mut text, tone) = match verification.outcome {
        VerifyOutcome::Passed => ("Pasó".to_string(), VerifyTone::Good),
        VerifyOutcome::Failed => {
            let text = if input.failures >= 1 && input.failures <= input.attempts {
                format!("Falló (intento {} de {})", input.failures, input.attempts)
            } else {
                "Falló".to_string()
            };
            (text, VerifyTone::Bad)
        }
        VerifyOutcome::Skipped => ("Omitida".to_string(), VerifyTone::Dim),
    };

    let head = verification
        .head
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty());

    if let Some(commit) = head {
        let short: String = commit.chars().take(7).collect();
        text.push_str(&format!(" · commit {short}"));
    }

    if matches!(
        verification.outcome,
        VerifyOutcome::Passed | VerifyOutcome::Failed
    ) && is_outdated(head, input.tree)
    {
        text.push_str(" · desactualizada: hay cambios posteriores");
    }

    VerifyLine { text, tone }
}

pub(crate) fn is_outdated(head: Option<&str>, tree: Option<&TreeState>) -> bool {
    let (Some(head), Some(tree)) = (head, tree) else {
        return false;
    };
    tree.dirty || tree.head.as_deref() != Some(head)
}

fn step_line(step: &VerifyStep) -> VerifyLine {
    let (text, tone) = match step.end {
        StepEnd::Passed => (
            format!("✓ {} · {} s", step.name, step.secs),
            VerifyTone::Good,
        ),
        StepEnd::Failed => (
            format!("✗ {} · {} s", step.name, step.secs),
            VerifyTone::Bad,
        ),
        StepEnd::TimedOut => (
            format!("✗ {} · pasó del tiempo máximo ({} s)", step.name, step.secs),
            VerifyTone::Bad,
        ),
    };
    VerifyLine { text, tone }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    struct Case<'a> {
        name: &'a str,
        input: VerifyInput<'a>,
        badge: Option<VerifyBadge>,
        first_line: Option<(&'a str, VerifyTone)>,
        actions: VerifyActions,
    }

    fn assert_cases(cases: &[Case<'_>]) {
        for case in cases {
            assert_eq!(
                verify_badge(&case.input),
                case.badge,
                "badge en {}",
                case.name
            );
            let lines = verify_lines(&case.input);
            let first = lines.first().map(|l| (l.text.as_str(), l.tone));
            assert_eq!(first, case.first_line, "primera línea en {}", case.name);
            assert_eq!(
                verify_actions(&case.input),
                case.actions,
                "acciones en {}",
                case.name
            );
        }
    }

    fn verification(
        outcome: VerifyOutcome,
        head: Option<&str>,
        steps: Vec<VerifyStep>,
    ) -> Verification {
        Verification {
            outcome,
            head: head.map(str::to_string),
            finished: 100,
            steps,
        }
    }

    fn step(name: &str, end: StepEnd, secs: u64) -> VerifyStep {
        VerifyStep {
            name: name.to_string(),
            run: None,
            end,
            code: match end {
                StepEnd::Passed => Some(0),
                StepEnd::Failed => Some(1),
                StepEnd::TimedOut => None,
            },
            secs,
        }
    }

    fn tree(head: Option<&str>, dirty: bool) -> TreeState {
        TreeState {
            head: head.map(str::to_string),
            dirty,
            edited: dirty,
        }
    }

    #[test]
    fn tabla_de_estados_activos_y_sin_resultado() {
        let checking = VerifyPhase::Checking;
        let queued_zero = VerifyPhase::Queued { ahead: 0 };
        let queued_two = VerifyPhase::Queued { ahead: 2 };
        let running = VerifyPhase::Running {
            index: 1,
            total: 3,
            name: "Tests".to_string(),
            started: Instant::now(),
        };
        let prev_failed = verification(
            VerifyOutcome::Failed,
            Some("abc123456"),
            vec![step("Tests", StepEnd::Failed, 4)],
        );

        let cases = [
            Case {
                name: "preparando",
                input: VerifyInput {
                    phase: Some(&checking),
                    verification: None,
                    tree: None,
                    commands: Some(2),
                    projects_error: false,
                    ready: false,
                    failures: 0,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Running),
                first_line: Some(("Preparando la verificación…", VerifyTone::Normal)),
                actions: VerifyActions {
                    run: false,
                    skip: true,
                    log: false,
                    configure: false,
                },
            },
            Case {
                name: "en cola sin nadie adelante",
                input: VerifyInput {
                    phase: Some(&queued_zero),
                    verification: None,
                    tree: None,
                    commands: Some(2),
                    projects_error: false,
                    ready: false,
                    failures: 0,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Running),
                first_line: Some(("En cola", VerifyTone::Normal)),
                actions: VerifyActions {
                    run: false,
                    skip: true,
                    log: false,
                    configure: false,
                },
            },
            Case {
                name: "en cola con dos por delante y fallo previo",
                input: VerifyInput {
                    phase: Some(&queued_two),
                    verification: Some(&prev_failed),
                    tree: None,
                    commands: Some(2),
                    projects_error: false,
                    ready: true,
                    failures: 1,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Running),
                first_line: Some(("En cola, 2 por delante", VerifyTone::Normal)),
                actions: VerifyActions {
                    run: false,
                    skip: true,
                    log: true,
                    configure: false,
                },
            },
            Case {
                name: "verificando paso 2 de 3",
                input: VerifyInput {
                    phase: Some(&running),
                    verification: None,
                    tree: None,
                    commands: Some(3),
                    projects_error: false,
                    ready: false,
                    failures: 0,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Running),
                first_line: Some(("Verificando 2 de 3 · Tests", VerifyTone::Normal)),
                actions: VerifyActions {
                    run: false,
                    skip: true,
                    log: false,
                    configure: false,
                },
            },
            Case {
                name: "sin decidir comandos y sin ready",
                input: VerifyInput {
                    phase: None,
                    verification: None,
                    tree: None,
                    commands: None,
                    projects_error: false,
                    ready: false,
                    failures: 0,
                    attempts: 3,
                },
                badge: None,
                first_line: Some((
                    "Sin verificar: el proyecto no tiene comandos aprobados",
                    VerifyTone::Dim,
                )),
                actions: VerifyActions {
                    run: false,
                    skip: false,
                    log: false,
                    configure: true,
                },
            },
            Case {
                name: "cero comandos aprobados y ready",
                input: VerifyInput {
                    phase: None,
                    verification: None,
                    tree: None,
                    commands: Some(0),
                    projects_error: false,
                    ready: true,
                    failures: 0,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Unverified),
                first_line: Some((
                    "Sin verificar: el proyecto no tiene comandos aprobados",
                    VerifyTone::Dim,
                )),
                actions: VerifyActions {
                    run: false,
                    skip: false,
                    log: false,
                    configure: true,
                },
            },
            Case {
                name: "con comandos y sin ready",
                input: VerifyInput {
                    phase: None,
                    verification: None,
                    tree: None,
                    commands: Some(2),
                    projects_error: false,
                    ready: false,
                    failures: 0,
                    attempts: 3,
                },
                badge: None,
                first_line: None,
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: false,
                    configure: false,
                },
            },
            Case {
                name: "con comandos y ready sin verificar",
                input: VerifyInput {
                    phase: None,
                    verification: None,
                    tree: None,
                    commands: Some(2),
                    projects_error: false,
                    ready: true,
                    failures: 0,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Unverified),
                first_line: Some(("Sin verificar", VerifyTone::Dim)),
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: false,
                    configure: false,
                },
            },
        ];

        assert_cases(&cases);
    }

    #[test]
    fn tabla_de_resultados_paso_y_omitida() {
        let passed = verification(
            VerifyOutcome::Passed,
            Some("abc123456789"),
            vec![step("Tests", StepEnd::Passed, 12)],
        );
        let passed_no_head = verification(VerifyOutcome::Passed, None, Vec::new());
        let skipped = verification(VerifyOutcome::Skipped, None, Vec::new());
        let skipped_with_head = verification(VerifyOutcome::Skipped, Some("deadbeef0"), Vec::new());
        let clean_same = tree(Some("abc123456789"), false);
        let dirty_same = tree(Some("abc123456789"), true);
        let clean_other = tree(Some("fff9999"), false);

        let cases = [
            Case {
                name: "paso al dia",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&passed),
                    tree: Some(&clean_same),
                    commands: Some(1),
                    projects_error: false,
                    ready: true,
                    failures: 0,
                    attempts: 3,
                },
                badge: None,
                first_line: Some(("Pasó · commit abc1234", VerifyTone::Good)),
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: true,
                    configure: false,
                },
            },
            Case {
                name: "paso con cambios sin commitear",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&passed),
                    tree: Some(&dirty_same),
                    commands: Some(1),
                    projects_error: false,
                    ready: true,
                    failures: 0,
                    attempts: 3,
                },
                badge: None,
                first_line: Some((
                    "Pasó · commit abc1234 · desactualizada: hay cambios posteriores",
                    VerifyTone::Good,
                )),
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: true,
                    configure: false,
                },
            },
            Case {
                name: "paso en otro commit y sin ready",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&passed),
                    tree: Some(&clean_other),
                    commands: Some(1),
                    projects_error: false,
                    ready: false,
                    failures: 0,
                    attempts: 3,
                },
                badge: None,
                first_line: Some((
                    "Pasó · commit abc1234 · desactualizada: hay cambios posteriores",
                    VerifyTone::Good,
                )),
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: true,
                    configure: false,
                },
            },
            Case {
                name: "paso sin commit conocido",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&passed_no_head),
                    tree: Some(&dirty_same),
                    commands: Some(1),
                    projects_error: false,
                    ready: true,
                    failures: 0,
                    attempts: 3,
                },
                badge: None,
                first_line: Some(("Pasó", VerifyTone::Good)),
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: false,
                    configure: false,
                },
            },
            Case {
                name: "omitida y ready",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&skipped),
                    tree: None,
                    commands: Some(1),
                    projects_error: false,
                    ready: true,
                    failures: 0,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Unverified),
                first_line: Some(("Omitida", VerifyTone::Dim)),
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: false,
                    configure: false,
                },
            },
            Case {
                name: "omitida con commit y arbol sucio",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&skipped_with_head),
                    tree: Some(&dirty_same),
                    commands: Some(1),
                    projects_error: false,
                    ready: false,
                    failures: 0,
                    attempts: 3,
                },
                badge: None,
                first_line: Some(("Omitida · commit deadbee", VerifyTone::Dim)),
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: false,
                    configure: false,
                },
            },
        ];

        assert_cases(&cases);
    }

    #[test]
    fn tabla_de_resultados_fallidos() {
        let failed = verification(
            VerifyOutcome::Failed,
            Some("abc123456789"),
            vec![step("Lint", StepEnd::Failed, 3)],
        );
        let failed_empty = verification(VerifyOutcome::Failed, None, Vec::new());
        let clean_same = tree(Some("abc123456789"), false);
        let dirty_same = tree(Some("abc123456789"), true);
        let clean_other = tree(Some("9999999"), false);

        let cases = [
            Case {
                name: "fallo intento intermedio sin ready",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&failed),
                    tree: Some(&clean_same),
                    commands: Some(2),
                    projects_error: false,
                    ready: false,
                    failures: 2,
                    attempts: 3,
                },
                badge: None,
                first_line: Some(("Falló (intento 2 de 3) · commit abc1234", VerifyTone::Bad)),
                actions: VerifyActions {
                    run: true,
                    skip: true,
                    log: true,
                    configure: false,
                },
            },
            Case {
                name: "fallo ultimo intento y ready",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&failed),
                    tree: Some(&clean_same),
                    commands: Some(2),
                    projects_error: false,
                    ready: true,
                    failures: 3,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Failed),
                first_line: Some(("Falló (intento 3 de 3) · commit abc1234", VerifyTone::Bad)),
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: true,
                    configure: false,
                },
            },
            Case {
                name: "fallo con cero failures",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&failed),
                    tree: Some(&clean_same),
                    commands: Some(2),
                    projects_error: false,
                    ready: true,
                    failures: 0,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Failed),
                first_line: Some(("Falló · commit abc1234", VerifyTone::Bad)),
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: true,
                    configure: false,
                },
            },
            Case {
                name: "fallo por encima del maximo de intentos",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&failed),
                    tree: Some(&clean_same),
                    commands: Some(2),
                    projects_error: false,
                    ready: true,
                    failures: 4,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Failed),
                first_line: Some(("Falló · commit abc1234", VerifyTone::Bad)),
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: true,
                    configure: false,
                },
            },
            Case {
                name: "fallo desactualizado por arbol sucio",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&failed),
                    tree: Some(&dirty_same),
                    commands: Some(2),
                    projects_error: false,
                    ready: true,
                    failures: 0,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Failed),
                first_line: Some((
                    "Falló · commit abc1234 · desactualizada: hay cambios posteriores",
                    VerifyTone::Bad,
                )),
                actions: VerifyActions {
                    run: true,
                    skip: false,
                    log: true,
                    configure: false,
                },
            },
            Case {
                name: "fallo desactualizado por otro commit",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&failed),
                    tree: Some(&clean_other),
                    commands: Some(2),
                    projects_error: false,
                    ready: false,
                    failures: 1,
                    attempts: 3,
                },
                badge: None,
                first_line: Some((
                    "Falló (intento 1 de 3) · commit abc1234 · desactualizada: hay cambios posteriores",
                    VerifyTone::Bad,
                )),
                actions: VerifyActions {
                    run: true,
                    skip: true,
                    log: true,
                    configure: false,
                },
            },
            Case {
                name: "fallo sin comandos ni pasos",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&failed_empty),
                    tree: None,
                    commands: None,
                    projects_error: false,
                    ready: false,
                    failures: 0,
                    attempts: 3,
                },
                badge: None,
                first_line: Some(("Falló", VerifyTone::Bad)),
                actions: VerifyActions {
                    run: false,
                    skip: true,
                    log: false,
                    configure: true,
                },
            },
        ];

        assert_cases(&cases);
    }

    #[test]
    fn lineas_de_pasos_con_todos_los_finales() {
        let result = verification(
            VerifyOutcome::Failed,
            Some("abc1234"),
            vec![
                step("Tests", StepEnd::Passed, 12),
                step("Lint", StepEnd::Failed, 3),
                step("Tests", StepEnd::TimedOut, 600),
            ],
        );
        let input = VerifyInput {
            phase: None,
            verification: Some(&result),
            tree: None,
            commands: Some(3),
            projects_error: false,
            ready: true,
            failures: 2,
            attempts: 3,
        };

        assert_eq!(
            verify_lines(&input),
            vec![
                VerifyLine {
                    text: "Falló (intento 2 de 3) · commit abc1234".to_string(),
                    tone: VerifyTone::Bad,
                },
                VerifyLine {
                    text: "✓ Tests · 12 s".to_string(),
                    tone: VerifyTone::Good,
                },
                VerifyLine {
                    text: "✗ Lint · 3 s".to_string(),
                    tone: VerifyTone::Bad,
                },
                VerifyLine {
                    text: "✗ Tests · pasó del tiempo máximo (600 s)".to_string(),
                    tone: VerifyTone::Bad,
                },
            ]
        );
    }

    #[test]
    fn tabla_con_error_en_projects_toml() {
        let running = VerifyPhase::Running {
            index: 0,
            total: 2,
            name: "Tests".to_string(),
            started: Instant::now(),
        };
        let passed = verification(
            VerifyOutcome::Passed,
            Some("abc123456789"),
            vec![step("Tests", StepEnd::Passed, 12)],
        );

        let cases = [
            Case {
                name: "error en projects.toml sin ready",
                input: VerifyInput {
                    phase: None,
                    verification: None,
                    tree: None,
                    commands: None,
                    projects_error: true,
                    ready: false,
                    failures: 0,
                    attempts: 3,
                },
                badge: None,
                first_line: Some((
                    "Sin verificar: projects.toml tiene un error",
                    VerifyTone::Bad,
                )),
                actions: VerifyActions {
                    run: false,
                    skip: false,
                    log: false,
                    configure: false,
                },
            },
            Case {
                name: "error en projects.toml con ready",
                input: VerifyInput {
                    phase: None,
                    verification: None,
                    tree: None,
                    commands: None,
                    projects_error: true,
                    ready: true,
                    failures: 0,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Unverified),
                first_line: Some((
                    "Sin verificar: projects.toml tiene un error",
                    VerifyTone::Bad,
                )),
                actions: VerifyActions {
                    run: false,
                    skip: false,
                    log: false,
                    configure: false,
                },
            },
            Case {
                name: "error en projects.toml con fase en marcha",
                input: VerifyInput {
                    phase: Some(&running),
                    verification: None,
                    tree: None,
                    commands: None,
                    projects_error: true,
                    ready: false,
                    failures: 0,
                    attempts: 3,
                },
                badge: Some(VerifyBadge::Running),
                first_line: Some(("Verificando 1 de 2 · Tests", VerifyTone::Normal)),
                actions: VerifyActions {
                    run: false,
                    skip: true,
                    log: false,
                    configure: false,
                },
            },
            Case {
                name: "error en projects.toml con resultado guardado",
                input: VerifyInput {
                    phase: None,
                    verification: Some(&passed),
                    tree: None,
                    commands: None,
                    projects_error: true,
                    ready: true,
                    failures: 0,
                    attempts: 3,
                },
                badge: None,
                first_line: Some(("Pasó · commit abc1234", VerifyTone::Good)),
                actions: VerifyActions {
                    run: false,
                    skip: false,
                    log: true,
                    configure: false,
                },
            },
        ];

        assert_cases(&cases);
    }
}
