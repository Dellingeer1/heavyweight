use std::collections::HashMap;
use std::collections::hash_map::Entry;

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrPhase {
    Open,
    Closed,
    Merged,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PrChecks {
    #[default]
    None,
    Pending,
    Passed,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CheckState {
    Failed,
    ActionRequired,
    Cancelled,
    Running,
    Passed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrCheck {
    pub name: String,
    pub workflow: String,
    pub state: CheckState,
    pub url: String,
    pub external: bool,
}

impl PrCheck {
    pub fn label(&self) -> String {
        if self.workflow.is_empty() {
            self.name.clone()
        } else {
            format!("{} / {}", self.workflow, self.name)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrStatus {
    pub phase: PrPhase,
    pub draft: bool,
    pub checks: PrChecks,
    pub list: Vec<PrCheck>,
    pub changes_requested: bool,
    pub approved: bool,
    pub conflict: bool,
    pub head: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrNeed {
    ChecksFailed,
    ChangesRequested,
    Conflict,
    Merged,
}

pub fn view_args(url: &str) -> Vec<String> {
    vec![
        "pr".into(),
        "view".into(),
        url.into(),
        "--json".into(),
        "state,isDraft,reviewDecision,mergeable,statusCheckRollup,headRefOid".into(),
    ]
}

pub fn ready_args(url: &str) -> Vec<String> {
    vec!["pr".into(), "ready".into(), url.into()]
}

pub fn merge_args(url: &str, head: &str) -> Vec<String> {
    vec![
        "pr".into(),
        "merge".into(),
        url.into(),
        "--squash".into(),
        "--match-head-commit".into(),
        head.into(),
    ]
}

fn clean_name(raw: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in raw.chars() {
        if c.is_whitespace() {
            if !out.is_empty() {
                space = true;
            }
        } else if !c.is_control() {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    out.chars().take(120).collect()
}

fn clean_url(raw: &str) -> String {
    if raw.starts_with("https://") && !raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        raw.to_string()
    } else {
        String::new()
    }
}

fn check_run(item: &Value) -> PrCheck {
    let name = item
        .get("name")
        .and_then(Value::as_str)
        .map(clean_name)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "check".into());
    let workflow = item
        .get("workflowName")
        .and_then(Value::as_str)
        .map(clean_name)
        .unwrap_or_default();
    let url = item
        .get("detailsUrl")
        .and_then(Value::as_str)
        .map(clean_url)
        .unwrap_or_default();
    let conclusion = item.get("conclusion").and_then(Value::as_str);
    let status = item.get("status").and_then(Value::as_str);
    let state = match conclusion {
        Some("FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE") => CheckState::Failed,
        Some("CANCELLED") => CheckState::Cancelled,
        Some("ACTION_REQUIRED") => CheckState::ActionRequired,
        _ if status.is_some_and(|s| s != "COMPLETED") => CheckState::Running,
        Some("SUCCESS") => CheckState::Passed,
        _ => CheckState::Skipped,
    };
    PrCheck {
        name,
        workflow,
        state,
        url,
        external: false,
    }
}

fn status_context(item: &Value) -> PrCheck {
    let name = item
        .get("context")
        .and_then(Value::as_str)
        .map(clean_name)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "check".into());
    let url = item
        .get("targetUrl")
        .and_then(Value::as_str)
        .map(clean_url)
        .unwrap_or_default();
    let state = match item.get("state").and_then(Value::as_str) {
        Some("SUCCESS") => CheckState::Passed,
        Some("FAILURE" | "ERROR") => CheckState::Failed,
        Some("PENDING" | "EXPECTED") => CheckState::Running,
        _ => CheckState::Skipped,
    };
    PrCheck {
        name,
        workflow: String::new(),
        state,
        url,
        external: true,
    }
}

fn parse_list(value: Option<&Value>) -> Vec<PrCheck> {
    let Some(items) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    if items.is_empty() {
        return Vec::new();
    }
    let mut latest: HashMap<(&str, &str), (&str, &Value)> = HashMap::new();
    let mut list: Vec<PrCheck> = Vec::new();
    for item in items {
        let is_check_run = matches!(
            item.get("__typename").and_then(Value::as_str),
            None | Some("CheckRun")
        );
        if is_check_run {
            if let Some(name) = item
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                let workflow = item
                    .get("workflowName")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let started = item.get("startedAt").and_then(Value::as_str).unwrap_or("");
                match latest.entry((workflow, name)) {
                    Entry::Vacant(e) => {
                        e.insert((started, item));
                    }
                    Entry::Occupied(mut e) => {
                        if started >= e.get().0 {
                            e.insert((started, item));
                        }
                    }
                }
            } else {
                list.push(check_run(item));
            }
        } else {
            list.push(status_context(item));
        }
    }
    for (_, item) in latest.into_values() {
        list.push(check_run(item));
    }
    list.sort_by_cached_key(|c| (c.state, c.label()));
    list
}

fn summary(list: &[PrCheck]) -> PrChecks {
    if list.is_empty() {
        return PrChecks::None;
    }
    if list.iter().any(|c| {
        matches!(
            c.state,
            CheckState::Failed | CheckState::Cancelled | CheckState::ActionRequired
        )
    }) {
        return PrChecks::Failed;
    }
    if list.iter().any(|c| c.state == CheckState::Running) {
        return PrChecks::Pending;
    }
    PrChecks::Passed
}

pub fn parse_status(json: &str) -> Option<PrStatus> {
    let value: Value = serde_json::from_str(json).ok()?;
    let phase = match value.get("state").and_then(Value::as_str)? {
        "OPEN" => PrPhase::Open,
        "CLOSED" => PrPhase::Closed,
        "MERGED" => PrPhase::Merged,
        _ => return None,
    };
    let draft = value
        .get("isDraft")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let review = value.get("reviewDecision").and_then(Value::as_str);
    let changes_requested = review == Some("CHANGES_REQUESTED");
    let approved = review == Some("APPROVED");
    let conflict = value.get("mergeable").and_then(Value::as_str) == Some("CONFLICTING");
    let head = value
        .get("headRefOid")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let list = parse_list(value.get("statusCheckRollup"));
    let checks = summary(&list);
    Some(PrStatus {
        phase,
        draft,
        checks,
        list,
        changes_requested,
        approved,
        conflict,
        head,
    })
}

impl PrStatus {
    pub fn is_running(&self) -> bool {
        self.list.iter().any(|c| c.state == CheckState::Running)
    }

    pub fn waits_on_external(&self) -> bool {
        self.list
            .iter()
            .any(|c| c.state == CheckState::Running && c.external)
    }

    pub fn failed_checks(&self) -> impl Iterator<Item = &PrCheck> {
        self.list.iter().filter(|c| c.state == CheckState::Failed)
    }

    pub fn need(&self) -> Option<PrNeed> {
        match self.phase {
            PrPhase::Merged => Some(PrNeed::Merged),
            PrPhase::Closed => None,
            PrPhase::Open => {
                if self.checks == PrChecks::Failed {
                    Some(PrNeed::ChecksFailed)
                } else if self.changes_requested {
                    Some(PrNeed::ChangesRequested)
                } else if self.conflict {
                    Some(PrNeed::Conflict)
                } else {
                    None
                }
            }
        }
    }

    pub fn merge_block(&self, local_head: &str, dirty: bool) -> Option<&'static str> {
        if self.phase == PrPhase::Merged {
            return Some("El PR ya está mergeado");
        }
        if self.phase == PrPhase::Closed {
            return Some("El PR está cerrado en GitHub");
        }
        if dirty {
            return Some("Hay cambios sin commitear: pide al agente que los suba al PR");
        }
        if self.head.is_empty() || self.head != local_head {
            return Some("La rama local y el PR no coinciden: pide al agente que suba sus commits");
        }
        if self.conflict {
            return Some("El PR tiene conflictos con la rama base");
        }
        if self.changes_requested {
            return Some("El PR tiene cambios pedidos en GitHub");
        }
        if self.checks == PrChecks::Failed {
            return Some("Las comprobaciones del PR fallaron");
        }
        if self.checks == PrChecks::Pending {
            return Some("Las comprobaciones del PR siguen en curso");
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr_abierto() -> PrStatus {
        PrStatus {
            phase: PrPhase::Open,
            draft: false,
            checks: PrChecks::Passed,
            list: Vec::new(),
            changes_requested: false,
            approved: true,
            conflict: false,
            head: "abc123".into(),
        }
    }

    #[test]
    fn argumentos_de_gh_para_pr() {
        let url = "https://github.com/org/repo/pull/42";
        assert_eq!(
            view_args(url),
            vec![
                "pr",
                "view",
                url,
                "--json",
                "state,isDraft,reviewDecision,mergeable,statusCheckRollup,headRefOid",
            ]
        );
        assert_eq!(ready_args(url), vec!["pr", "ready", url]);
        assert_eq!(
            merge_args(url, "deadbeef"),
            vec![
                "pr",
                "merge",
                url,
                "--squash",
                "--match-head-commit",
                "deadbeef",
            ]
        );
    }

    #[test]
    fn parse_status_con_check_run_aprobados_y_variantes() {
        let json = r#"{
            "state": "OPEN",
            "isDraft": false,
            "reviewDecision": "APPROVED",
            "mergeable": "MERGEABLE",
            "headRefOid": "a1b2c3d4",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "name": "test", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "NEUTRAL"},
                {"__typename": "CheckRun", "name": "docs", "status": "COMPLETED", "conclusion": "SKIPPED"},
                {"__typename": "CheckRun", "name": "old", "status": "COMPLETED", "conclusion": "STALE"}
            ]
        }"#;
        assert_eq!(
            parse_status(json),
            Some(PrStatus {
                phase: PrPhase::Open,
                draft: false,
                checks: PrChecks::Passed,
                list: vec![
                    PrCheck {
                        name: "test".into(),
                        workflow: String::new(),
                        state: CheckState::Passed,
                        url: String::new(),
                        external: false,
                    },
                    PrCheck {
                        name: "docs".into(),
                        workflow: String::new(),
                        state: CheckState::Skipped,
                        url: String::new(),
                        external: false,
                    },
                    PrCheck {
                        name: "lint".into(),
                        workflow: String::new(),
                        state: CheckState::Skipped,
                        url: String::new(),
                        external: false,
                    },
                    PrCheck {
                        name: "old".into(),
                        workflow: String::new(),
                        state: CheckState::Skipped,
                        url: String::new(),
                        external: false,
                    },
                ],
                changes_requested: false,
                approved: true,
                conflict: false,
                head: "a1b2c3d4".into(),
            })
        );
    }

    #[test]
    fn parse_status_con_check_run_pendiente_y_fallido() {
        let pendiente = r#"{
            "state": "OPEN",
            "isDraft": true,
            "reviewDecision": "REVIEW_REQUIRED",
            "mergeable": "CONFLICTING",
            "headRefOid": "1111",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "name": "build", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "name": "e2e", "status": "IN_PROGRESS", "conclusion": ""}
            ]
        }"#;
        assert_eq!(
            parse_status(pendiente),
            Some(PrStatus {
                phase: PrPhase::Open,
                draft: true,
                checks: PrChecks::Pending,
                list: vec![
                    PrCheck {
                        name: "e2e".into(),
                        workflow: String::new(),
                        state: CheckState::Running,
                        url: String::new(),
                        external: false,
                    },
                    PrCheck {
                        name: "build".into(),
                        workflow: String::new(),
                        state: CheckState::Passed,
                        url: String::new(),
                        external: false,
                    },
                ],
                changes_requested: false,
                approved: false,
                conflict: true,
                head: "1111".into(),
            })
        );

        for conclusion in [
            "FAILURE",
            "TIMED_OUT",
            "CANCELLED",
            "ACTION_REQUIRED",
            "STARTUP_FAILURE",
        ] {
            let fallido = format!(
                r#"{{
                    "state": "OPEN",
                    "statusCheckRollup": [
                        {{"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "{conclusion}"}}
                    ]
                }}"#
            );
            assert_eq!(parse_status(&fallido).unwrap().checks, PrChecks::Failed);
        }
    }

    #[test]
    fn parse_status_con_status_context() {
        let aprobado = r#"{
            "state": "OPEN",
            "reviewDecision": "CHANGES_REQUESTED",
            "statusCheckRollup": [
                {"__typename": "StatusContext", "context": "ci/build", "state": "SUCCESS"}
            ]
        }"#;
        let parsed = parse_status(aprobado).unwrap();
        assert_eq!(parsed.checks, PrChecks::Passed);
        assert!(parsed.changes_requested);
        assert!(!parsed.approved);

        for state in ["PENDING", "EXPECTED"] {
            let json = format!(
                r#"{{"state": "OPEN", "statusCheckRollup": [{{"__typename": "StatusContext", "state": "{state}"}}]}}"#
            );
            assert_eq!(parse_status(&json).unwrap().checks, PrChecks::Pending);
        }

        for state in ["FAILURE", "ERROR"] {
            let json = format!(
                r#"{{"state": "OPEN", "statusCheckRollup": [{{"__typename": "StatusContext", "state": "{state}"}}]}}"#
            );
            assert_eq!(parse_status(&json).unwrap().checks, PrChecks::Failed);
        }
    }

    #[test]
    fn parse_status_mezcla_check_run_y_status_context() {
        let mezcla_fallida = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "status": "QUEUED", "conclusion": null},
                {"__typename": "StatusContext", "state": "ERROR"},
                {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS"}
            ]
        }"#;
        assert_eq!(
            parse_status(mezcla_fallida).unwrap().checks,
            PrChecks::Failed
        );

        let mezcla_pendiente = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "StatusContext", "state": "PENDING"}
            ]
        }"#;
        assert_eq!(
            parse_status(mezcla_pendiente).unwrap().checks,
            PrChecks::Pending
        );
    }

    #[test]
    fn parse_status_con_campos_nulos_ausentes_y_fases() {
        let minimo = r#"{"state": "MERGED"}"#;
        assert_eq!(
            parse_status(minimo),
            Some(PrStatus {
                phase: PrPhase::Merged,
                draft: false,
                checks: PrChecks::None,
                list: Vec::new(),
                changes_requested: false,
                approved: false,
                conflict: false,
                head: String::new(),
            })
        );

        let nulos = r#"{
            "state": "CLOSED",
            "isDraft": null,
            "reviewDecision": null,
            "mergeable": null,
            "headRefOid": null,
            "statusCheckRollup": null
        }"#;
        assert_eq!(
            parse_status(nulos),
            Some(PrStatus {
                phase: PrPhase::Closed,
                draft: false,
                checks: PrChecks::None,
                list: Vec::new(),
                changes_requested: false,
                approved: false,
                conflict: false,
                head: String::new(),
            })
        );

        let lista_vacia = r#"{"state": "OPEN", "statusCheckRollup": []}"#;
        assert_eq!(parse_status(lista_vacia).unwrap().checks, PrChecks::None);
    }

    #[test]
    fn parse_status_rechaza_json_o_estado_invalido() {
        assert_eq!(parse_status("no es json"), None);
        assert_eq!(parse_status("{}"), None);
        assert_eq!(parse_status(r#"{"state": null}"#), None);
        assert_eq!(parse_status(r#"{"state": "DRAFT"}"#), None);
    }

    #[test]
    fn need_prioriza_estado_del_pr() {
        let mut pr = pr_abierto();
        assert_eq!(pr.need(), None);

        pr.conflict = true;
        assert_eq!(pr.need(), Some(PrNeed::Conflict));

        pr.changes_requested = true;
        assert_eq!(pr.need(), Some(PrNeed::ChangesRequested));

        pr.checks = PrChecks::Failed;
        assert_eq!(pr.need(), Some(PrNeed::ChecksFailed));

        pr.phase = PrPhase::Closed;
        assert_eq!(pr.need(), None);

        pr.phase = PrPhase::Merged;
        assert_eq!(pr.need(), Some(PrNeed::Merged));
    }

    #[test]
    fn merge_block_evalua_cada_motivo_en_orden_y_permite_borrador() {
        let mut pr = pr_abierto();
        pr.draft = true;
        assert_eq!(pr.merge_block("abc123", false), None);

        pr.checks = PrChecks::None;
        assert_eq!(pr.merge_block("abc123", false), None);

        pr.checks = PrChecks::Pending;
        assert_eq!(
            pr.merge_block("abc123", false),
            Some("Las comprobaciones del PR siguen en curso")
        );

        pr.checks = PrChecks::Failed;
        assert_eq!(
            pr.merge_block("abc123", false),
            Some("Las comprobaciones del PR fallaron")
        );

        pr.changes_requested = true;
        assert_eq!(
            pr.merge_block("abc123", false),
            Some("El PR tiene cambios pedidos en GitHub")
        );

        pr.conflict = true;
        assert_eq!(
            pr.merge_block("abc123", false),
            Some("El PR tiene conflictos con la rama base")
        );

        assert_eq!(
            pr.merge_block("otro", false),
            Some("La rama local y el PR no coinciden: pide al agente que suba sus commits")
        );

        pr.head.clear();
        assert_eq!(
            pr.merge_block("", false),
            Some("La rama local y el PR no coinciden: pide al agente que suba sus commits")
        );

        assert_eq!(
            pr.merge_block("", true),
            Some("Hay cambios sin commitear: pide al agente que los suba al PR")
        );

        pr.phase = PrPhase::Closed;
        assert_eq!(
            pr.merge_block("", true),
            Some("El PR está cerrado en GitHub")
        );

        pr.phase = PrPhase::Merged;
        assert_eq!(pr.merge_block("", true), Some("El PR ya está mergeado"));
    }

    #[test]
    fn parse_checks_toma_la_ejecucion_mas_reciente_por_workflow_y_nombre() {
        let fallo_viejo_exito_nuevo = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "workflowName": "CI", "name": "test", "startedAt": "2026-01-01T10:00:00Z", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "CheckRun", "workflowName": "CI", "name": "test", "startedAt": "2026-01-01T11:00:00Z", "status": "COMPLETED", "conclusion": "SUCCESS"}
            ]
        }"#;
        assert_eq!(
            parse_status(fallo_viejo_exito_nuevo).unwrap().checks,
            PrChecks::Passed
        );

        let fallo_viejo_despues_en_lista = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "workflowName": "CI", "name": "test", "startedAt": "2026-01-01T11:00:00Z", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "workflowName": "CI", "name": "test", "startedAt": "2026-01-01T10:00:00Z", "status": "COMPLETED", "conclusion": "FAILURE"}
            ]
        }"#;
        assert_eq!(
            parse_status(fallo_viejo_despues_en_lista).unwrap().checks,
            PrChecks::Passed
        );

        let exito_viejo_fallo_nuevo = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "workflowName": "CI", "name": "test", "startedAt": "2026-01-01T10:00:00Z", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "workflowName": "CI", "name": "test", "startedAt": "2026-01-01T11:00:00Z", "status": "COMPLETED", "conclusion": "FAILURE"}
            ]
        }"#;
        assert_eq!(
            parse_status(exito_viejo_fallo_nuevo).unwrap().checks,
            PrChecks::Failed
        );

        let workflows_distintos = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "workflowName": "CI", "name": "test", "startedAt": "2026-01-01T10:00:00Z", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "CheckRun", "workflowName": "Nightly", "name": "test", "startedAt": "2026-01-01T11:00:00Z", "status": "COMPLETED", "conclusion": "SUCCESS"}
            ]
        }"#;
        assert_eq!(
            parse_status(workflows_distintos).unwrap().checks,
            PrChecks::Failed
        );

        let sin_fecha_y_empate = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "workflowName": "CI", "name": "a", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "CheckRun", "workflowName": "CI", "name": "a", "startedAt": "2026-01-01T10:00:00Z", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "workflowName": "CI", "name": "b", "startedAt": "2026-01-01T10:00:00Z", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "CheckRun", "workflowName": "CI", "name": "b", "startedAt": "2026-01-01T10:00:00Z", "status": "COMPLETED", "conclusion": "SUCCESS"}
            ]
        }"#;
        assert_eq!(
            parse_status(sin_fecha_y_empate).unwrap().checks,
            PrChecks::Passed
        );

        let sin_nombre_no_agrupa = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "workflowName": "CI", "startedAt": "2026-01-01T10:00:00Z", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "CheckRun", "workflowName": "CI", "startedAt": "2026-01-01T11:00:00Z", "status": "COMPLETED", "conclusion": "SUCCESS"}
            ]
        }"#;
        assert_eq!(
            parse_status(sin_nombre_no_agrupa).unwrap().checks,
            PrChecks::Failed
        );

        let status_context_no_agrupa = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {"__typename": "StatusContext", "context": "ci/build", "state": "FAILURE"},
                {"__typename": "StatusContext", "context": "ci/build", "state": "SUCCESS"}
            ]
        }"#;
        assert_eq!(
            parse_status(status_context_no_agrupa).unwrap().checks,
            PrChecks::Failed
        );
    }

    #[test]
    fn lista_asigna_estado_de_cada_conclusion_y_status_context() {
        let casos_check_run = [
            ("COMPLETED", Some("SUCCESS"), CheckState::Passed),
            ("COMPLETED", Some("FAILURE"), CheckState::Failed),
            ("COMPLETED", Some("TIMED_OUT"), CheckState::Failed),
            ("COMPLETED", Some("STARTUP_FAILURE"), CheckState::Failed),
            ("COMPLETED", Some("CANCELLED"), CheckState::Cancelled),
            (
                "COMPLETED",
                Some("ACTION_REQUIRED"),
                CheckState::ActionRequired,
            ),
            ("COMPLETED", Some("NEUTRAL"), CheckState::Skipped),
            ("COMPLETED", Some("SKIPPED"), CheckState::Skipped),
            ("COMPLETED", Some("STALE"), CheckState::Skipped),
            ("COMPLETED", None, CheckState::Skipped),
            ("IN_PROGRESS", None, CheckState::Running),
            ("QUEUED", Some("SUCCESS"), CheckState::Running),
            ("IN_PROGRESS", Some("FAILURE"), CheckState::Failed),
            ("IN_PROGRESS", Some("TIMED_OUT"), CheckState::Failed),
            ("IN_PROGRESS", Some("STARTUP_FAILURE"), CheckState::Failed),
            ("IN_PROGRESS", Some("CANCELLED"), CheckState::Cancelled),
            (
                "IN_PROGRESS",
                Some("ACTION_REQUIRED"),
                CheckState::ActionRequired,
            ),
        ];

        for (status, conclusion, esperado) in casos_check_run {
            let conclusion_json = match conclusion {
                Some(c) => format!(r#""{c}""#),
                None => "null".to_string(),
            };
            let json = format!(
                r#"{{
                    "state": "OPEN",
                    "statusCheckRollup": [
                        {{
                            "__typename": "CheckRun",
                            "name": "ci",
                            "workflowName": "Build",
                            "detailsUrl": "https://github.com/org/repo/actions/runs/1",
                            "status": "{status}",
                            "conclusion": {conclusion_json}
                        }}
                    ]
                }}"#
            );
            let parsed = parse_status(&json).unwrap();
            assert_eq!(
                parsed.list,
                vec![PrCheck {
                    name: "ci".into(),
                    workflow: "Build".into(),
                    state: esperado,
                    url: "https://github.com/org/repo/actions/runs/1".into(),
                    external: false,
                }]
            );
        }

        let casos_status_context = [
            (Some("SUCCESS"), CheckState::Passed),
            (Some("FAILURE"), CheckState::Failed),
            (Some("ERROR"), CheckState::Failed),
            (Some("PENDING"), CheckState::Running),
            (Some("EXPECTED"), CheckState::Running),
            (Some("UNKNOWN"), CheckState::Skipped),
            (None, CheckState::Skipped),
        ];

        for (state, esperado) in casos_status_context {
            let state_json = match state {
                Some(s) => format!(r#""{s}""#),
                None => "null".to_string(),
            };
            let json = format!(
                r#"{{
                    "state": "OPEN",
                    "statusCheckRollup": [
                        {{
                            "__typename": "StatusContext",
                            "context": "vercel/preview",
                            "targetUrl": "https://vercel.com/preview/1",
                            "state": {state_json}
                        }}
                    ]
                }}"#
            );
            let parsed = parse_status(&json).unwrap();
            assert_eq!(
                parsed.list,
                vec![PrCheck {
                    name: "vercel/preview".into(),
                    workflow: String::new(),
                    state: esperado,
                    url: "https://vercel.com/preview/1".into(),
                    external: true,
                }]
            );
        }
    }

    #[test]
    fn lista_conserva_el_check_mas_reciente_del_mismo_nombre() {
        let json = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {
                    "__typename": "CheckRun",
                    "workflowName": "CI",
                    "name": "test",
                    "startedAt": "2026-01-01T10:00:00Z",
                    "detailsUrl": "https://github.com/org/repo/runs/1",
                    "status": "COMPLETED",
                    "conclusion": "FAILURE"
                },
                {
                    "__typename": "CheckRun",
                    "workflowName": "CI",
                    "name": "test",
                    "startedAt": "2026-01-01T12:00:00Z",
                    "detailsUrl": "https://github.com/org/repo/runs/2",
                    "status": "COMPLETED",
                    "conclusion": "SUCCESS"
                },
                {
                    "__typename": "CheckRun",
                    "workflowName": "Nightly",
                    "name": "test",
                    "startedAt": "2026-01-01T11:00:00Z",
                    "detailsUrl": "https://github.com/org/repo/runs/3",
                    "status": "COMPLETED",
                    "conclusion": "FAILURE"
                },
                {
                    "__typename": "StatusContext",
                    "context": "deploy/preview",
                    "targetUrl": "https://example.com/1",
                    "state": "FAILURE"
                },
                {
                    "__typename": "StatusContext",
                    "context": "deploy/preview",
                    "targetUrl": "https://example.com/2",
                    "state": "SUCCESS"
                }
            ]
        }"#;

        let parsed = parse_status(json).unwrap();
        assert_eq!(
            parsed.list,
            vec![
                PrCheck {
                    name: "test".into(),
                    workflow: "Nightly".into(),
                    state: CheckState::Failed,
                    url: "https://github.com/org/repo/runs/3".into(),
                    external: false,
                },
                PrCheck {
                    name: "deploy/preview".into(),
                    workflow: String::new(),
                    state: CheckState::Failed,
                    url: "https://example.com/1".into(),
                    external: true,
                },
                PrCheck {
                    name: "test".into(),
                    workflow: "CI".into(),
                    state: CheckState::Passed,
                    url: "https://github.com/org/repo/runs/2".into(),
                    external: false,
                },
                PrCheck {
                    name: "deploy/preview".into(),
                    workflow: String::new(),
                    state: CheckState::Passed,
                    url: "https://example.com/2".into(),
                    external: true,
                },
            ]
        );
    }

    #[test]
    fn lista_se_ordena_por_estado_y_etiqueta() {
        let json_a = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "name": "zebra", "status": "COMPLETED", "conclusion": "SKIPPED"},
                {"__typename": "CheckRun", "name": "beta", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "name": "alfa", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "name": "corriendo", "status": "IN_PROGRESS", "conclusion": null},
                {"__typename": "CheckRun", "name": "cancelado", "status": "COMPLETED", "conclusion": "CANCELLED"},
                {"__typename": "CheckRun", "name": "accion", "status": "COMPLETED", "conclusion": "ACTION_REQUIRED"},
                {"__typename": "CheckRun", "workflowName": "Zeta", "name": "fallo", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "CheckRun", "workflowName": "Alfa", "name": "fallo", "status": "COMPLETED", "conclusion": "FAILURE"}
            ]
        }"#;

        let json_b = r#"{
            "state": "OPEN",
            "statusCheckRollup": [
                {"__typename": "CheckRun", "workflowName": "Alfa", "name": "fallo", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "CheckRun", "workflowName": "Zeta", "name": "fallo", "status": "COMPLETED", "conclusion": "FAILURE"},
                {"__typename": "CheckRun", "name": "accion", "status": "COMPLETED", "conclusion": "ACTION_REQUIRED"},
                {"__typename": "CheckRun", "name": "cancelado", "status": "COMPLETED", "conclusion": "CANCELLED"},
                {"__typename": "CheckRun", "name": "corriendo", "status": "IN_PROGRESS", "conclusion": null},
                {"__typename": "CheckRun", "name": "alfa", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "name": "beta", "status": "COMPLETED", "conclusion": "SUCCESS"},
                {"__typename": "CheckRun", "name": "zebra", "status": "COMPLETED", "conclusion": "SKIPPED"}
            ]
        }"#;

        let lista_a = parse_status(json_a).unwrap().list;
        let lista_b = parse_status(json_b).unwrap().list;
        assert_eq!(lista_a, lista_b);

        let claves: Vec<(CheckState, String)> =
            lista_a.iter().map(|c| (c.state, c.label())).collect();
        assert_eq!(
            claves,
            vec![
                (CheckState::Failed, "Alfa / fallo".into()),
                (CheckState::Failed, "Zeta / fallo".into()),
                (CheckState::ActionRequired, "accion".into()),
                (CheckState::Cancelled, "cancelado".into()),
                (CheckState::Running, "corriendo".into()),
                (CheckState::Passed, "alfa".into()),
                (CheckState::Passed, "beta".into()),
                (CheckState::Skipped, "zebra".into()),
            ]
        );
    }

    #[test]
    fn etiqueta_incluye_workflow_solo_si_existe() {
        let sin_workflow = PrCheck {
            name: "clippy".into(),
            workflow: String::new(),
            state: CheckState::Passed,
            url: String::new(),
            external: false,
        };
        assert_eq!(sin_workflow.label(), "clippy");

        let con_workflow = PrCheck {
            name: "clippy".into(),
            workflow: "CI".into(),
            state: CheckState::Passed,
            url: String::new(),
            external: false,
        };
        assert_eq!(con_workflow.label(), "CI / clippy");
    }

    #[test]
    fn enlace_se_descarta_si_no_es_https_o_tiene_caracteres_invalidos() {
        let casos = [
            (
                "https://github.com/org/repo/runs/1",
                "https://github.com/org/repo/runs/1",
            ),
            ("http://github.com/org/repo/runs/1", ""),
            ("javascript:alert(1)", ""),
            ("file:///etc/passwd", ""),
            ("https://github.com/org/repo/runs/1 con espacio", ""),
            ("https://github.com/org/repo/runs/1\\nmal", ""),
            ("https://github.com/org/repo/runs/1\\u0007", ""),
            ("", ""),
        ];

        for (entrada, esperado) in casos {
            let json_run = format!(
                r#"{{
                    "state": "OPEN",
                    "statusCheckRollup": [
                        {{"__typename": "CheckRun", "name": "ci", "detailsUrl": "{entrada}", "status": "COMPLETED", "conclusion": "SUCCESS"}}
                    ]
                }}"#
            );
            assert_eq!(parse_status(&json_run).unwrap().list[0].url, esperado);

            let json_ctx = format!(
                r#"{{
                    "state": "OPEN",
                    "statusCheckRollup": [
                        {{"__typename": "StatusContext", "context": "ext", "targetUrl": "{entrada}", "state": "SUCCESS"}}
                    ]
                }}"#
            );
            assert_eq!(parse_status(&json_ctx).unwrap().list[0].url, esperado);
        }
    }

    #[test]
    fn nombre_y_workflow_limpian_saltos_control_y_recortan_a_120() {
        let largo = "á".repeat(130);
        let json = format!(
            r#"{{
                "state": "OPEN",
                "statusCheckRollup": [
                    {{
                        "__typename": "CheckRun",
                        "workflowName": "  CI\n\t  Principal\u0007  ",
                        "name": "\n  build\r\n\t\u001b[31m  macos   ",
                        "status": "COMPLETED",
                        "conclusion": "SUCCESS"
                    }},
                    {{
                        "__typename": "CheckRun",
                        "workflowName": "{largo}",
                        "name": "{largo}",
                        "status": "COMPLETED",
                        "conclusion": "FAILURE"
                    }},
                    {{
                        "__typename": "CheckRun",
                        "name": "  \n\t\u0000  ",
                        "status": "COMPLETED",
                        "conclusion": "SKIPPED"
                    }},
                    {{
                        "__typename": "StatusContext",
                        "context": "\t\n\u0007",
                        "state": "PENDING"
                    }}
                ]
            }}"#
        );

        let parsed = parse_status(&json).unwrap();
        let recortado = "á".repeat(120);
        assert_eq!(parsed.list.len(), 4);

        assert_eq!(parsed.list[0].state, CheckState::Failed);
        assert_eq!(parsed.list[0].name, recortado);
        assert_eq!(parsed.list[0].workflow, recortado);
        assert_eq!(parsed.list[0].name.chars().count(), 120);
        assert_eq!(parsed.list[0].workflow.chars().count(), 120);

        assert_eq!(parsed.list[1].state, CheckState::Running);
        assert_eq!(parsed.list[1].name, "check");
        assert!(parsed.list[1].external);

        assert_eq!(parsed.list[2].state, CheckState::Passed);
        assert_eq!(parsed.list[2].workflow, "CI Principal");
        assert_eq!(parsed.list[2].name, "build [31m macos");

        assert_eq!(parsed.list[3].state, CheckState::Skipped);
        assert_eq!(parsed.list[3].name, "check");
    }

    #[test]
    fn consultas_is_running_waits_on_external_y_failed_checks() {
        let sin_checks = pr_abierto();
        assert!(!sin_checks.is_running());
        assert!(!sin_checks.waits_on_external());
        assert_eq!(sin_checks.failed_checks().count(), 0);

        let solo_interno_corriendo = parse_status(
            r#"{
                "state": "OPEN",
                "statusCheckRollup": [
                    {"__typename": "CheckRun", "name": "build", "status": "IN_PROGRESS", "conclusion": null},
                    {"__typename": "StatusContext", "context": "ext/ok", "state": "SUCCESS"}
                ]
            }"#,
        )
        .unwrap();
        assert!(solo_interno_corriendo.is_running());
        assert!(!solo_interno_corriendo.waits_on_external());
        assert_eq!(solo_interno_corriendo.failed_checks().count(), 0);

        let mixto_con_fallos_y_externo_corriendo = parse_status(
            r#"{
                "state": "OPEN",
                "statusCheckRollup": [
                    {"__typename": "CheckRun", "workflowName": "CI", "name": "unit", "status": "COMPLETED", "conclusion": "FAILURE"},
                    {"__typename": "CheckRun", "name": "cancelado", "status": "COMPLETED", "conclusion": "CANCELLED"},
                    {"__typename": "CheckRun", "name": "requiere", "status": "COMPLETED", "conclusion": "ACTION_REQUIRED"},
                    {"__typename": "StatusContext", "context": "ext/error", "state": "ERROR"},
                    {"__typename": "StatusContext", "context": "ext/esperando", "state": "PENDING"},
                    {"__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "SUCCESS"}
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(
            mixto_con_fallos_y_externo_corriendo.checks,
            PrChecks::Failed
        );
        assert!(mixto_con_fallos_y_externo_corriendo.is_running());
        assert!(mixto_con_fallos_y_externo_corriendo.waits_on_external());

        let fallidos: Vec<String> = mixto_con_fallos_y_externo_corriendo
            .failed_checks()
            .map(PrCheck::label)
            .collect();
        assert_eq!(fallidos, vec!["CI / unit", "ext/error"]);
    }
}
