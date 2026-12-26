use hw_core::verify::TreeState;
use hw_core::{AgentReview, CriterionReport, CriterionResult, ReviewOutcome};

use crate::verify_view::{VerifyBadge, VerifyLine, VerifyTone, is_outdated};

pub(crate) struct ReviewerInput<'a> {
    pub on: bool,
    pub own_worktree: bool,
    pub running: Option<&'a str>,
    pub holding: bool,
    pub review: Option<&'a AgentReview>,
    pub tree: Option<&'a TreeState>,
    pub ready: bool,
    pub skip: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReviewerActions {
    pub run: bool,
    pub stop: bool,
    pub skip: Option<bool>,
}

pub(crate) fn reviewer_badge(input: &ReviewerInput<'_>) -> Option<VerifyBadge> {
    if input.running.is_some() || input.holding {
        return Some(VerifyBadge::Reviewing);
    }
    if !input.ready {
        return None;
    }
    match input.review.map(|r| r.outcome) {
        Some(ReviewOutcome::Failed | ReviewOutcome::SameModel) => Some(VerifyBadge::Unreviewed),
        Some(ReviewOutcome::Reviewed | ReviewOutcome::Cancelled) | None => None,
    }
}

pub(crate) fn merge_badge(
    verify: Option<VerifyBadge>,
    reviewer: Option<VerifyBadge>,
) -> Option<VerifyBadge> {
    if verify == Some(VerifyBadge::Running) {
        return verify;
    }
    if reviewer == Some(VerifyBadge::Reviewing) {
        return reviewer;
    }
    verify.or(reviewer)
}

pub(crate) fn reviewer_lines(input: &ReviewerInput<'_>) -> Vec<VerifyLine> {
    if let Some(name) = input.running {
        let name = name.trim();
        let text = if name.is_empty() {
            "Revisando".to_string()
        } else {
            format!("Revisando · {name}")
        };
        return vec![VerifyLine {
            text,
            tone: VerifyTone::Normal,
        }];
    }

    if input.holding {
        let count = input.review.map_or(0, |r| r.important);
        let text = if count == 1 {
            "1 comentario importante espera a que el agente termine su turno".to_string()
        } else {
            format!("{count} comentarios importantes esperan a que el agente termine su turno")
        };
        return vec![VerifyLine {
            text,
            tone: VerifyTone::Normal,
        }];
    }

    let outcome = input.review.map(|review| outcome_line(review, input.tree));
    let skipped = (input.on && input.skip).then(|| VerifyLine {
        text: "Omitida en esta tarea".to_string(),
        tone: VerifyTone::Dim,
    });
    outcome.into_iter().chain(skipped).collect()
}

pub(crate) fn criteria_lines(input: &ReviewerInput<'_>) -> Vec<VerifyLine> {
    if input.running.is_some() {
        return Vec::new();
    }
    let Some(review) = input.review else {
        return Vec::new();
    };
    if review.outcome != ReviewOutcome::Reviewed {
        return Vec::new();
    }
    review.criteria.iter().map(criterion_line).collect()
}

pub(crate) fn reviewer_actions(input: &ReviewerInput<'_>) -> ReviewerActions {
    if input.running.is_some() || input.holding {
        return ReviewerActions {
            run: false,
            stop: true,
            skip: None,
        };
    }
    if !input.on || !input.own_worktree {
        return ReviewerActions {
            run: false,
            stop: false,
            skip: None,
        };
    }
    let skip = if input.skip {
        Some(false)
    } else if !input.ready {
        Some(true)
    } else {
        None
    };
    ReviewerActions {
        run: true,
        stop: false,
        skip,
    }
}

fn outcome_line(review: &AgentReview, tree: Option<&TreeState>) -> VerifyLine {
    let head = review
        .head
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty());

    match review.outcome {
        ReviewOutcome::Reviewed => {
            let (mut text, tone) = comments_summary(review.important, review.minor);
            let reviewer = review.reviewer.trim();
            if !reviewer.is_empty() {
                text.push_str(&format!(" · {reviewer}"));
            }
            append_commit(&mut text, head);
            if is_outdated(head, tree) {
                text.push_str(" · desactualizada: hay cambios posteriores");
            }
            VerifyLine { text, tone }
        }
        ReviewOutcome::Failed => {
            let reason = review.reason.trim();
            let text = if reason.is_empty() {
                "Sin revisión automática".to_string()
            } else {
                format!("Sin revisión automática: {reason}")
            };
            VerifyLine {
                text,
                tone: VerifyTone::Bad,
            }
        }
        ReviewOutcome::SameModel => VerifyLine {
            text: "Sin revisión automática: el revisor usa el mismo agente y modelo que programó"
                .to_string(),
            tone: VerifyTone::Dim,
        },
        ReviewOutcome::Cancelled => {
            let mut text = "Revisión cancelada".to_string();
            append_commit(&mut text, head);
            VerifyLine {
                text,
                tone: VerifyTone::Dim,
            }
        }
    }
}

fn comments_summary(important: u32, minor: u32) -> (String, VerifyTone) {
    if important == 0 && minor == 0 {
        return ("Sin comentarios".to_string(), VerifyTone::Good);
    }
    let mut parts = Vec::new();
    if important == 1 {
        parts.push("1 importante".to_string());
    } else if important > 1 {
        parts.push(format!("{important} importantes"));
    }
    if minor == 1 {
        parts.push("1 menor".to_string());
    } else if minor > 1 {
        parts.push(format!("{minor} menores"));
    }
    (parts.join(", "), VerifyTone::Normal)
}

fn append_commit(text: &mut String, head: Option<&str>) {
    if let Some(commit) = head {
        let short: String = commit.chars().take(7).collect();
        text.push_str(&format!(" · commit {short}"));
    }
}

fn criterion_line(criterion: &CriterionReport) -> VerifyLine {
    let reason = criterion.reason.trim();
    match criterion.result {
        CriterionResult::Met => VerifyLine {
            text: format!("✓ {}", criterion.text),
            tone: VerifyTone::Good,
        },
        CriterionResult::Unmet => VerifyLine {
            text: format_criterion_with_reason('✗', &criterion.text, reason),
            tone: VerifyTone::Bad,
        },
        CriterionResult::Unknown => VerifyLine {
            text: format_criterion_with_reason('?', &criterion.text, reason),
            tone: VerifyTone::Dim,
        },
    }
}

fn format_criterion_with_reason(mark: char, text: &str, reason: &str) -> String {
    if reason.is_empty() {
        format!("{mark} {text}")
    } else {
        format!("{mark} {text} — {reason}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Case<'a> {
        name: &'a str,
        input: ReviewerInput<'a>,
        badge: Option<VerifyBadge>,
        lines: Vec<(&'a str, VerifyTone)>,
        actions: ReviewerActions,
    }

    fn assert_cases(cases: &[Case<'_>]) {
        for case in cases {
            assert_eq!(
                reviewer_badge(&case.input),
                case.badge,
                "badge en {}",
                case.name
            );
            let lines = reviewer_lines(&case.input);
            let actual: Vec<(&str, VerifyTone)> =
                lines.iter().map(|l| (l.text.as_str(), l.tone)).collect();
            assert_eq!(actual, case.lines, "líneas en {}", case.name);
            assert_eq!(
                reviewer_actions(&case.input),
                case.actions,
                "acciones en {}",
                case.name
            );
        }
    }

    fn review(outcome: ReviewOutcome) -> AgentReview {
        AgentReview {
            outcome,
            head: None,
            finished: 100,
            reviewer: String::new(),
            reason: String::new(),
            important: 0,
            minor: 0,
            criteria: Vec::new(),
        }
    }

    fn reviewed(
        important: u32,
        minor: u32,
        reviewer: &str,
        head: Option<&str>,
        criteria: Vec<CriterionReport>,
    ) -> AgentReview {
        AgentReview {
            outcome: ReviewOutcome::Reviewed,
            head: head.map(str::to_string),
            finished: 100,
            reviewer: reviewer.to_string(),
            reason: String::new(),
            important,
            minor,
            criteria,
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
        let one_important = reviewed(1, 0, "codex", Some("abc123456"), Vec::new());
        let three_important = reviewed(3, 2, "codex", Some("abc123456"), Vec::new());

        let cases = [
            Case {
                name: "revisando en marcha",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: Some("codex"),
                    holding: false,
                    review: Some(&one_important),
                    tree: None,
                    ready: false,
                    skip: false,
                },
                badge: Some(VerifyBadge::Reviewing),
                lines: vec![("Revisando · codex", VerifyTone::Normal)],
                actions: ReviewerActions {
                    run: false,
                    stop: true,
                    skip: None,
                },
            },
            Case {
                name: "revisando prevalece sobre holding",
                input: ReviewerInput {
                    on: false,
                    own_worktree: false,
                    running: Some("claude"),
                    holding: true,
                    review: Some(&three_important),
                    tree: None,
                    ready: true,
                    skip: true,
                },
                badge: Some(VerifyBadge::Reviewing),
                lines: vec![("Revisando · claude", VerifyTone::Normal)],
                actions: ReviewerActions {
                    run: false,
                    stop: true,
                    skip: None,
                },
            },
            Case {
                name: "holding con un comentario importante",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: true,
                    review: Some(&one_important),
                    tree: None,
                    ready: false,
                    skip: false,
                },
                badge: Some(VerifyBadge::Reviewing),
                lines: vec![(
                    "1 comentario importante espera a que el agente termine su turno",
                    VerifyTone::Normal,
                )],
                actions: ReviewerActions {
                    run: false,
                    stop: true,
                    skip: None,
                },
            },
            Case {
                name: "holding con varios comentarios importantes",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: true,
                    review: Some(&three_important),
                    tree: None,
                    ready: true,
                    skip: false,
                },
                badge: Some(VerifyBadge::Reviewing),
                lines: vec![(
                    "3 comentarios importantes esperan a que el agente termine su turno",
                    VerifyTone::Normal,
                )],
                actions: ReviewerActions {
                    run: false,
                    stop: true,
                    skip: None,
                },
            },
            Case {
                name: "sin perfil de revisor",
                input: ReviewerInput {
                    on: false,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: None,
                    tree: None,
                    ready: false,
                    skip: true,
                },
                badge: None,
                lines: vec![],
                actions: ReviewerActions {
                    run: false,
                    stop: false,
                    skip: None,
                },
            },
            Case {
                name: "sin worktree propio",
                input: ReviewerInput {
                    on: true,
                    own_worktree: false,
                    running: None,
                    holding: false,
                    review: None,
                    tree: None,
                    ready: false,
                    skip: false,
                },
                badge: None,
                lines: vec![],
                actions: ReviewerActions {
                    run: false,
                    stop: false,
                    skip: None,
                },
            },
            Case {
                name: "sin resultado ni omitida y no lista",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: None,
                    tree: None,
                    ready: false,
                    skip: false,
                },
                badge: None,
                lines: vec![],
                actions: ReviewerActions {
                    run: true,
                    stop: false,
                    skip: Some(true),
                },
            },
            Case {
                name: "sin resultado ni omitida y lista",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: None,
                    tree: None,
                    ready: true,
                    skip: false,
                },
                badge: None,
                lines: vec![],
                actions: ReviewerActions {
                    run: true,
                    stop: false,
                    skip: None,
                },
            },
            Case {
                name: "omitida sin resultado y no lista",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: None,
                    tree: None,
                    ready: false,
                    skip: true,
                },
                badge: None,
                lines: vec![("Omitida en esta tarea", VerifyTone::Dim)],
                actions: ReviewerActions {
                    run: true,
                    stop: false,
                    skip: Some(false),
                },
            },
            Case {
                name: "omitida sin resultado y lista",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: None,
                    tree: None,
                    ready: true,
                    skip: true,
                },
                badge: None,
                lines: vec![("Omitida en esta tarea", VerifyTone::Dim)],
                actions: ReviewerActions {
                    run: true,
                    stop: false,
                    skip: Some(false),
                },
            },
        ];

        assert_cases(&cases);
    }

    #[test]
    fn tabla_de_resultados_revisados() {
        let none_full = reviewed(0, 0, "codex", Some("abc123456789"), Vec::new());
        let none_minimal = reviewed(0, 0, "", None, Vec::new());
        let one_imp = reviewed(1, 0, "codex", Some("abc123456789"), Vec::new());
        let two_imp = reviewed(2, 0, "codex", Some("abc123456789"), Vec::new());
        let one_min = reviewed(0, 1, "codex", Some("abc123456789"), Vec::new());
        let two_min = reviewed(0, 2, "codex", Some("abc123456789"), Vec::new());
        let both_singular = reviewed(1, 1, "claude", Some("abc123456789"), Vec::new());
        let both_plural = reviewed(2, 3, "claude", Some("abc123456789"), Vec::new());
        let clean_same = tree(Some("abc123456789"), false);
        let dirty_same = tree(Some("abc123456789"), true);
        let clean_other = tree(Some("fff9999"), false);

        let ready_actions = ReviewerActions {
            run: true,
            stop: false,
            skip: None,
        };
        let not_ready_actions = ReviewerActions {
            run: true,
            stop: false,
            skip: Some(true),
        };

        let cases = [
            Case {
                name: "sin comentarios al dia",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&none_full),
                    tree: Some(&clean_same),
                    ready: true,
                    skip: false,
                },
                badge: None,
                lines: vec![("Sin comentarios · codex · commit abc1234", VerifyTone::Good)],
                actions: ready_actions,
            },
            Case {
                name: "sin comentarios sin revisor ni commit con arbol sucio",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&none_minimal),
                    tree: Some(&dirty_same),
                    ready: true,
                    skip: false,
                },
                badge: None,
                lines: vec![("Sin comentarios", VerifyTone::Good)],
                actions: ready_actions,
            },
            Case {
                name: "un comentario importante",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&one_imp),
                    tree: Some(&clean_same),
                    ready: false,
                    skip: false,
                },
                badge: None,
                lines: vec![("1 importante · codex · commit abc1234", VerifyTone::Normal)],
                actions: not_ready_actions,
            },
            Case {
                name: "dos comentarios importantes",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&two_imp),
                    tree: Some(&clean_same),
                    ready: false,
                    skip: false,
                },
                badge: None,
                lines: vec![("2 importantes · codex · commit abc1234", VerifyTone::Normal)],
                actions: not_ready_actions,
            },
            Case {
                name: "un comentario menor",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&one_min),
                    tree: Some(&clean_same),
                    ready: true,
                    skip: false,
                },
                badge: None,
                lines: vec![("1 menor · codex · commit abc1234", VerifyTone::Normal)],
                actions: ready_actions,
            },
            Case {
                name: "dos comentarios menores",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&two_min),
                    tree: Some(&clean_same),
                    ready: true,
                    skip: false,
                },
                badge: None,
                lines: vec![("2 menores · codex · commit abc1234", VerifyTone::Normal)],
                actions: ready_actions,
            },
            Case {
                name: "omitida despues de una revision",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&one_min),
                    tree: Some(&clean_same),
                    ready: false,
                    skip: true,
                },
                badge: None,
                lines: vec![
                    ("1 menor · codex · commit abc1234", VerifyTone::Normal),
                    ("Omitida en esta tarea", VerifyTone::Dim),
                ],
                actions: ReviewerActions {
                    run: true,
                    stop: false,
                    skip: Some(false),
                },
            },
            Case {
                name: "uno importante y uno menor",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&both_singular),
                    tree: Some(&clean_same),
                    ready: true,
                    skip: false,
                },
                badge: None,
                lines: vec![(
                    "1 importante, 1 menor · claude · commit abc1234",
                    VerifyTone::Normal,
                )],
                actions: ready_actions,
            },
            Case {
                name: "varios importantes y menores con cambios sin commitear",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&both_plural),
                    tree: Some(&dirty_same),
                    ready: true,
                    skip: false,
                },
                badge: None,
                lines: vec![(
                    "2 importantes, 3 menores · claude · commit abc1234 · desactualizada: hay cambios posteriores",
                    VerifyTone::Normal,
                )],
                actions: ready_actions,
            },
            Case {
                name: "resultado de un commit anterior",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&none_full),
                    tree: Some(&clean_other),
                    ready: false,
                    skip: false,
                },
                badge: None,
                lines: vec![(
                    "Sin comentarios · codex · commit abc1234 · desactualizada: hay cambios posteriores",
                    VerifyTone::Good,
                )],
                actions: not_ready_actions,
            },
        ];

        assert_cases(&cases);
    }

    #[test]
    fn tabla_de_fallos_mismo_modelo_y_cancelada() {
        let mut failed_reason = review(ReviewOutcome::Failed);
        failed_reason.reason = "tiempo agotado".to_string();
        let failed_empty = review(ReviewOutcome::Failed);
        let same_model = review(ReviewOutcome::SameModel);
        let mut cancelled_head = review(ReviewOutcome::Cancelled);
        cancelled_head.head = Some("deadbeef0123".to_string());
        let cancelled_no_head = review(ReviewOutcome::Cancelled);
        let dirty = tree(Some("deadbeef0123"), true);

        let cases = [
            Case {
                name: "fallo con razon y ready",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&failed_reason),
                    tree: None,
                    ready: true,
                    skip: false,
                },
                badge: Some(VerifyBadge::Unreviewed),
                lines: vec![("Sin revisión automática: tiempo agotado", VerifyTone::Bad)],
                actions: ReviewerActions {
                    run: true,
                    stop: false,
                    skip: None,
                },
            },
            Case {
                name: "fallo sin razon y no ready",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&failed_empty),
                    tree: None,
                    ready: false,
                    skip: false,
                },
                badge: None,
                lines: vec![("Sin revisión automática", VerifyTone::Bad)],
                actions: ReviewerActions {
                    run: true,
                    stop: false,
                    skip: Some(true),
                },
            },
            Case {
                name: "mismo modelo y ready",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&same_model),
                    tree: None,
                    ready: true,
                    skip: false,
                },
                badge: Some(VerifyBadge::Unreviewed),
                lines: vec![(
                    "Sin revisión automática: el revisor usa el mismo agente y modelo que programó",
                    VerifyTone::Dim,
                )],
                actions: ReviewerActions {
                    run: true,
                    stop: false,
                    skip: None,
                },
            },
            Case {
                name: "mismo modelo y no ready",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&same_model),
                    tree: None,
                    ready: false,
                    skip: false,
                },
                badge: None,
                lines: vec![(
                    "Sin revisión automática: el revisor usa el mismo agente y modelo que programó",
                    VerifyTone::Dim,
                )],
                actions: ReviewerActions {
                    run: true,
                    stop: false,
                    skip: Some(true),
                },
            },
            Case {
                name: "cancelada con commit y arbol sucio",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&cancelled_head),
                    tree: Some(&dirty),
                    ready: true,
                    skip: false,
                },
                badge: None,
                lines: vec![("Revisión cancelada · commit deadbee", VerifyTone::Dim)],
                actions: ReviewerActions {
                    run: true,
                    stop: false,
                    skip: None,
                },
            },
            Case {
                name: "cancelada sin commit",
                input: ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&cancelled_no_head),
                    tree: None,
                    ready: false,
                    skip: true,
                },
                badge: None,
                lines: vec![
                    ("Revisión cancelada", VerifyTone::Dim),
                    ("Omitida en esta tarea", VerifyTone::Dim),
                ],
                actions: ReviewerActions {
                    run: true,
                    stop: false,
                    skip: Some(false),
                },
            },
        ];

        assert_cases(&cases);
    }

    #[test]
    fn tabla_de_criterios() {
        let with_criteria = reviewed(
            1,
            0,
            "codex",
            Some("abc1234"),
            vec![
                CriterionReport {
                    text: "Cubre vacíos".to_string(),
                    result: CriterionResult::Met,
                    reason: "Probado en tests".to_string(),
                },
                CriterionReport {
                    text: "Valida errores".to_string(),
                    result: CriterionResult::Unmet,
                    reason: "Falta el caso nulo".to_string(),
                },
                CriterionReport {
                    text: "Maneja límites".to_string(),
                    result: CriterionResult::Unmet,
                    reason: String::new(),
                },
                CriterionReport {
                    text: "Funciona en GPU".to_string(),
                    result: CriterionResult::Unknown,
                    reason: "Sin hardware".to_string(),
                },
                CriterionReport {
                    text: "Sin regresiones".to_string(),
                    result: CriterionResult::Unknown,
                    reason: "   ".to_string(),
                },
            ],
        );
        let mut failed_with_criteria = review(ReviewOutcome::Failed);
        failed_with_criteria.criteria = with_criteria.criteria.clone();
        let mut cancelled_with_criteria = review(ReviewOutcome::Cancelled);
        cancelled_with_criteria.criteria = with_criteria.criteria.clone();

        let expected_lines = vec![
            ("✓ Cubre vacíos", VerifyTone::Good),
            ("✗ Valida errores — Falta el caso nulo", VerifyTone::Bad),
            ("✗ Maneja límites", VerifyTone::Bad),
            ("? Funciona en GPU — Sin hardware", VerifyTone::Dim),
            ("? Sin regresiones", VerifyTone::Dim),
        ];

        let cases = [
            (
                "revisada muestra todos los criterios",
                ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&with_criteria),
                    tree: None,
                    ready: true,
                    skip: false,
                },
                expected_lines.clone(),
            ),
            (
                "holding sigue mostrando criterios",
                ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: true,
                    review: Some(&with_criteria),
                    tree: None,
                    ready: false,
                    skip: false,
                },
                expected_lines,
            ),
            (
                "en marcha no muestra criterios",
                ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: Some("codex"),
                    holding: false,
                    review: Some(&with_criteria),
                    tree: None,
                    ready: false,
                    skip: false,
                },
                vec![],
            ),
            (
                "fallida no muestra criterios",
                ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&failed_with_criteria),
                    tree: None,
                    ready: true,
                    skip: false,
                },
                vec![],
            ),
            (
                "cancelada no muestra criterios",
                ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: Some(&cancelled_with_criteria),
                    tree: None,
                    ready: true,
                    skip: false,
                },
                vec![],
            ),
            (
                "sin resultado no muestra criterios",
                ReviewerInput {
                    on: true,
                    own_worktree: true,
                    running: None,
                    holding: false,
                    review: None,
                    tree: None,
                    ready: true,
                    skip: false,
                },
                vec![],
            ),
        ];

        for (name, input, expected) in cases {
            let lines = criteria_lines(&input);
            let actual: Vec<(&str, VerifyTone)> =
                lines.iter().map(|l| (l.text.as_str(), l.tone)).collect();
            assert_eq!(actual, expected, "criterios en {name}");
        }
    }

    #[test]
    fn tabla_de_todas_las_combinaciones_de_merge_badge() {
        use VerifyBadge::{Failed, Reviewing, Running, Unreviewed, Unverified};

        let cases = [
            (None, None, None),
            (None, Some(Reviewing), Some(Reviewing)),
            (None, Some(Unreviewed), Some(Unreviewed)),
            (Some(Running), None, Some(Running)),
            (Some(Running), Some(Reviewing), Some(Running)),
            (Some(Running), Some(Unreviewed), Some(Running)),
            (Some(Failed), None, Some(Failed)),
            (Some(Failed), Some(Reviewing), Some(Reviewing)),
            (Some(Failed), Some(Unreviewed), Some(Failed)),
            (Some(Unverified), None, Some(Unverified)),
            (Some(Unverified), Some(Reviewing), Some(Reviewing)),
            (Some(Unverified), Some(Unreviewed), Some(Unverified)),
        ];

        for (verify, reviewer, expected) in cases {
            assert_eq!(
                merge_badge(verify, reviewer),
                expected,
                "merge_badge({verify:?}, {reviewer:?})"
            );
        }
    }
}
