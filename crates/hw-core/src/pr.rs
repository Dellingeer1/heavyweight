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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrStatus {
    pub phase: PrPhase,
    pub draft: bool,
    pub checks: PrChecks,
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

fn parse_checks(value: Option<&Value>) -> PrChecks {
    let Some(items) = value.and_then(Value::as_array) else {
        return PrChecks::None;
    };
    if items.is_empty() {
        return PrChecks::None;
    }
    let mut latest: HashMap<(&str, &str), (&str, &Value)> = HashMap::new();
    let mut ungrouped: Vec<&Value> = Vec::new();
    for item in items {
        let is_check_run = matches!(
            item.get("__typename").and_then(Value::as_str),
            None | Some("CheckRun")
        );
        if is_check_run
            && let Some(name) = item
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
            ungrouped.push(item);
        }
    }
    let mut pending = false;
    for item in ungrouped
        .into_iter()
        .chain(latest.into_values().map(|(_, v)| v))
    {
        let conclusion = item.get("conclusion").and_then(Value::as_str);
        let status = item.get("status").and_then(Value::as_str);
        let state = item.get("state").and_then(Value::as_str);
        let failed = matches!(
            conclusion,
            Some("FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE")
        ) || matches!(state, Some("FAILURE" | "ERROR"));
        if failed {
            return PrChecks::Failed;
        }
        let is_pending = status.is_some_and(|s| s != "COMPLETED")
            || matches!(state, Some("PENDING" | "EXPECTED"));
        if is_pending {
            pending = true;
        }
    }
    if pending {
        PrChecks::Pending
    } else {
        PrChecks::Passed
    }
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
    let checks = parse_checks(value.get("statusCheckRollup"));
    Some(PrStatus {
        phase,
        draft,
        checks,
        changes_requested,
        approved,
        conflict,
        head,
    })
}

impl PrStatus {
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
}
