use std::collections::HashSet;
use std::fmt::Write;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const MAX_REVIEW_COMMENTS: usize = 50;

pub const REVIEW_SCHEMA: &str = r#"{"type":"object","additionalProperties":false,"required":["comments","criteria"],"properties":{"comments":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["file","line","importance","text"],"properties":{"file":{"type":"string"},"line":{"type":"integer"},"importance":{"type":"string","enum":["importante","menor"]},"text":{"type":"string"}}}},"criteria":{"type":"array","items":{"type":"object","additionalProperties":false,"required":["number","result","reason"],"properties":{"number":{"type":"integer"},"result":{"type":"string","enum":["cumplido","no cumplido","no comprobable"]},"reason":{"type":"string"}}}}}}"#;

pub const REVIEW_INSTRUCTIONS: &str = concat!(
    "Eres el revisor de una tarea de Heavyweight, la app desde la que la persona lanza agentes y revisa su trabajo. Otro agente hizo el cambio y los comandos de verificación del proyecto ya pasaron, así que no hace falta que los repitas. Tu trabajo es encontrar lo que ellos no ven: errores, casos borde sin cubrir y lo pedido que falta.\n\n",
    "Trabajas en una copia desechable del proyecto, en el commit exacto que se revisa y sin remoto. Lee lo que necesites y corre comandos si te ayudan a comprobar algo. Nadie responde permisos mientras revisas y pedir uno corta la revisión sin resultado: para ver el cambio y el historial usa los comandos de git, y no abras los archivos de la carpeta .git ni los de fuera de esta copia. No corrijas nada, no hagas commits y no escribas fuera de esta carpeta: tu única entrega es el resultado en el formato pedido.\n\n",
    "Comenta solo problemas reales de los archivos que cambiaron, cada uno con la ruta del archivo desde la raíz del proyecto y su línea en la versión nueva. Usa «importante» si hay que corregirlo antes de aceptar el cambio (un error, una pérdida de datos, un criterio que no se cumple) y «menor» para lo demás. Si no hay problemas, entrega la lista vacía. No comentes gustos de estilo. Para cada criterio de aceptación di si está cumplido, no cumplido o no comprobable, con una razón corta. Escribe en español.",
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Importance {
    Important,
    Minor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CriterionResult {
    Met,
    Unmet,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CriterionReport {
    pub text: String,
    pub result: CriterionResult,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewOutcome {
    Reviewed,
    Failed,
    SameModel,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentReview {
    pub outcome: ReviewOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default)]
    pub finished: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reviewer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(default)]
    pub important: u32,
    #[serde(default)]
    pub minor: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub criteria: Vec<CriterionReport>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewComment {
    pub file: String,
    pub line: u32,
    pub importance: Importance,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedReview {
    pub comments: Vec<ReviewComment>,
    pub criteria: Vec<CriterionReport>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedComment {
    pub path: String,
    pub line: u32,
    pub quote: String,
    pub importance: Importance,
    pub text: String,
}

pub fn acceptance_criteria(description: &str) -> Vec<String> {
    let mut lines = description.lines();
    if !lines.any(is_criteria_heading) {
        return Vec::new();
    }

    let mut items: Vec<String> = Vec::new();
    let mut base_indent: Option<usize> = None;

    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.starts_with('#') {
            break;
        }
        if let Some(rest) = strip_list_marker(trimmed) {
            let content = strip_checkbox(rest);
            match base_indent {
                None => {
                    base_indent = Some(indent);
                    items.push(content.to_string());
                }
                Some(base) if indent > base => {
                    if let Some(last) = items.last_mut() {
                        append_continuation(last, content);
                    }
                }
                Some(_) => {
                    items.push(content.to_string());
                }
            }
        } else if indent > 0 {
            let Some(last) = items.last_mut() else {
                break;
            };
            append_continuation(last, trimmed.trim_end());
        } else {
            break;
        }
    }

    items.retain(|item| !item.is_empty());
    items
}

pub fn review_prompt(
    title: &str,
    description: &str,
    criteria: &[String],
    base: &str,
    head: &str,
) -> String {
    let base = base.trim();
    let head = head.trim();
    let task = crate::git::task_prompt(title, description);
    let mut out = format!(
        "Revisa el cambio entre los commits {base} y {head} (git diff {base} {head}).\n\nLa tarea era:\n\n{task}\n\n"
    );
    if criteria.is_empty() {
        out.push_str(
            "La tarea no tiene criterios de aceptación: compara el cambio con el título y la descripción, y entrega «criteria» vacía.",
        );
    } else {
        out.push_str("Criterios de aceptación, con el número que debes usar en tu respuesta:");
        for (idx, criterion) in criteria.iter().enumerate() {
            let _ = write!(out, "\n{}. {}", idx + 1, criterion.trim());
        }
    }
    out
}

fn is_criteria_heading(line: &str) -> bool {
    let normalized = line
        .trim()
        .trim_start_matches(|c: char| c == '#' || c.is_whitespace())
        .trim_end_matches(':')
        .trim_matches(['*', '_'])
        .trim_end_matches(':')
        .trim()
        .to_lowercase();
    normalized == "criterios de aceptación" || normalized == "criterios de aceptacion"
}

fn strip_list_marker(trimmed: &str) -> Option<&str> {
    if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        return Some(rest);
    }
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
        let after_digits = &trimmed[digits..];
        if let Some(rest) = after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))
        {
            return Some(rest);
        }
    }
    None
}

fn strip_checkbox(text: &str) -> &str {
    let text = text.trim_start();
    for prefix in ["[ ]", "[x]", "[X]"] {
        if let Some(rest) = text.strip_prefix(prefix)
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            return rest.trim();
        }
    }
    text.trim()
}

fn append_continuation(target: &mut String, part: &str) {
    if part.is_empty() {
        return;
    }
    if !target.is_empty() {
        target.push(' ');
    }
    target.push_str(part);
}

const UNREADABLE_ERROR: &str = "el revisor no entregó un resultado legible";
const MISSING_RESULT_ERROR: &str = "el revisor terminó sin entregar su resultado";
const MISSING_CRITERION_REASON: &str = "el revisor no respondió por este criterio";
const MAX_ERROR_CHARS: usize = 200;

#[derive(Deserialize)]
struct RawReview {
    comments: Vec<RawComment>,
    criteria: Vec<RawCriterion>,
}

#[derive(Deserialize)]
struct RawComment {
    file: String,
    line: i64,
    importance: RawImportance,
    text: String,
}

#[derive(Deserialize)]
enum RawImportance {
    #[serde(rename = "importante")]
    Important,
    #[serde(rename = "menor")]
    Minor,
}

impl From<RawImportance> for Importance {
    fn from(value: RawImportance) -> Self {
        match value {
            RawImportance::Important => Self::Important,
            RawImportance::Minor => Self::Minor,
        }
    }
}

#[derive(Deserialize)]
struct RawCriterion {
    number: i64,
    result: RawCriterionResult,
    reason: String,
}

#[derive(Deserialize)]
enum RawCriterionResult {
    #[serde(rename = "cumplido")]
    Met,
    #[serde(rename = "no cumplido")]
    Unmet,
    #[serde(rename = "no comprobable")]
    Unknown,
}

impl From<RawCriterionResult> for CriterionResult {
    fn from(value: RawCriterionResult) -> Self {
        match value {
            RawCriterionResult::Met => Self::Met,
            RawCriterionResult::Unmet => Self::Unmet,
            RawCriterionResult::Unknown => Self::Unknown,
        }
    }
}

pub fn parse_review(
    stdout: &str,
    criteria: &[String],
    roots: &[&str],
) -> Result<ParsedReview, String> {
    let envelope = parse_envelope(stdout).ok_or_else(|| UNREADABLE_ERROR.to_string())?;
    let Some(raw) = extract_raw_review(&envelope) else {
        return Err(extract_error_message(&envelope));
    };

    let mut important = Vec::new();
    let mut minor = Vec::new();
    for item in raw.comments {
        let file = normalize_file(&item.file, roots);
        let text = item.text.trim();
        if file.is_empty() || text.is_empty() {
            continue;
        }
        let comment = ReviewComment {
            file: file.to_string(),
            line: item.line.clamp(1, i64::from(u32::MAX)) as u32,
            importance: item.importance.into(),
            text: text.to_string(),
        };
        match comment.importance {
            Importance::Important => important.push(comment),
            Importance::Minor => minor.push(comment),
        }
    }
    important.extend(minor);
    important.truncate(MAX_REVIEW_COMMENTS);

    let mut matched: Vec<Option<(CriterionResult, String)>> = vec![None; criteria.len()];
    for item in raw.criteria {
        let Ok(number) = usize::try_from(item.number) else {
            continue;
        };
        if number == 0 || number > criteria.len() {
            continue;
        }
        let slot = &mut matched[number - 1];
        if slot.is_none() {
            *slot = Some((item.result.into(), item.reason.trim().to_string()));
        }
    }

    let report = criteria
        .iter()
        .zip(matched)
        .map(|(text, found)| match found {
            Some((result, reason)) => CriterionReport {
                text: text.clone(),
                result,
                reason,
            },
            None => CriterionReport {
                text: text.clone(),
                result: CriterionResult::Unknown,
                reason: MISSING_CRITERION_REASON.to_string(),
            },
        })
        .collect();

    Ok(ParsedReview {
        comments: important,
        criteria: report,
    })
}

pub fn place_comments(
    comments: Vec<ReviewComment>,
    changed: &[String],
    quote: impl Fn(&str, u32) -> String,
) -> Vec<PlacedComment> {
    let Some(fallback) = changed.first() else {
        return Vec::new();
    };
    let changed_set: HashSet<&str> = changed.iter().map(String::as_str).collect();
    comments
        .into_iter()
        .map(|comment| {
            if changed_set.contains(comment.file.as_str()) {
                let quote_text = quote(&comment.file, comment.line);
                PlacedComment {
                    path: comment.file,
                    line: comment.line,
                    quote: quote_text,
                    importance: comment.importance,
                    text: comment.text,
                }
            } else {
                PlacedComment {
                    path: fallback.clone(),
                    line: 1,
                    quote: String::new(),
                    importance: comment.importance,
                    text: format!(
                        "En {}:{}, fuera de los archivos del cambio: {}",
                        comment.file, comment.line, comment.text
                    ),
                }
            }
        })
        .collect()
}

fn parse_json_object(input: &str) -> Option<Map<String, Value>> {
    match serde_json::from_str::<Value>(input).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn parse_envelope(stdout: &str) -> Option<Map<String, Value>> {
    parse_json_object(stdout).or_else(|| {
        stdout
            .lines()
            .rev()
            .filter(|line| !line.trim().is_empty())
            .find_map(parse_json_object)
    })
}

fn extract_raw_review(envelope: &Map<String, Value>) -> Option<RawReview> {
    let value = envelope.get("structured_output")?;
    if value.is_null() {
        return None;
    }
    serde_json::from_value(value.clone()).ok()
}

fn extract_error_message(envelope: &Map<String, Value>) -> String {
    let is_error = envelope
        .get("is_error")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if is_error
        && let Some(result) = envelope.get("result").and_then(Value::as_str)
        && let Some(line) = result.lines().map(str::trim).find(|line| !line.is_empty())
    {
        return line.chars().take(MAX_ERROR_CHARS).collect();
    }
    MISSING_RESULT_ERROR.to_string()
}

fn normalize_file<'a>(raw: &'a str, roots: &[&str]) -> &'a str {
    let mut file = raw.trim();
    for root in roots {
        let root = root.trim_end_matches('/');
        if !root.is_empty()
            && let Some(rest) = file.strip_prefix(root)
            && let Some(stripped) = rest.strip_prefix('/')
        {
            file = stripped;
            break;
        }
    }
    if let Some(stripped) = file.strip_prefix("./") {
        file = stripped;
    }
    file.trim()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::Proposal;

    #[test]
    fn el_esquema_es_json_valido() {
        let value: serde_json::Value = serde_json::from_str(REVIEW_SCHEMA).unwrap();
        assert_eq!(value["type"], "object");
        assert_eq!(value["additionalProperties"], false);
        assert_eq!(
            value["properties"]["comments"]["items"]["properties"]["importance"]["enum"],
            serde_json::json!(["importante", "menor"])
        );
        assert_eq!(
            value["properties"]["criteria"]["items"]["properties"]["result"]["enum"],
            serde_json::json!(["cumplido", "no cumplido", "no comprobable"])
        );
        assert_eq!(REVIEW_INSTRUCTIONS.split("\n\n").count(), 3);
    }

    #[test]
    fn acceptance_criteria_lee_la_salida_de_proposal_text() {
        let proposal = Proposal::new(
            "Agregar caché de sesiones",
            "Guardar en disco en formato JSON.",
            &[
                "Recupera sesiones tras reiniciar".into(),
                "Ignora archivos corruptos".into(),
            ],
            100,
        )
        .unwrap();

        assert_eq!(
            acceptance_criteria(&proposal.text()),
            vec![
                "Recupera sesiones tras reiniciar",
                "Ignora archivos corruptos",
            ]
        );
    }

    #[test]
    fn acceptance_criteria_reconoce_encabezado_markdown_y_negritas() {
        let con_hash = "\
Resumen de la tarea.

## Criterios de aceptación

- [x] Primer criterio
* [X] Segundo criterio
+ Tercer criterio
";
        assert_eq!(
            acceptance_criteria(con_hash),
            vec!["Primer criterio", "Segundo criterio", "Tercer criterio"]
        );

        let con_negrita = "\
Contexto inicial.

**Criterios de aceptación:**
- Uno
- Dos
";
        assert_eq!(acceptance_criteria(con_negrita), vec!["Uno", "Dos"]);

        let sin_tilde = "\
__Criterios de aceptacion__:
- Sin tilde
";
        assert_eq!(acceptance_criteria(sin_tilde), vec!["Sin tilde"]);
    }

    #[test]
    fn acceptance_criteria_lee_listas_numeradas() {
        let texto = "\
Criterios de aceptación:
1. Primero
2) Segundo
10. [ ] Décimo
";
        assert_eq!(
            acceptance_criteria(texto),
            vec!["Primero", "Segundo", "Décimo"]
        );
    }

    #[test]
    fn acceptance_criteria_une_continuaciones_y_sublistas() {
        let texto = "\
Criterios de aceptación:
- Validar entradas
  de múltiples líneas
  sin perder detalle
- Cubrir casos borde:
  - lista vacía
  - texto muy largo
- [ ]
- Mantener compatibilidad
";
        assert_eq!(
            acceptance_criteria(texto),
            vec![
                "Validar entradas de múltiples líneas sin perder detalle",
                "Cubrir casos borde: lista vacía texto muy largo",
                "Mantener compatibilidad",
            ]
        );
    }

    #[test]
    fn acceptance_criteria_termina_con_texto_o_titulo_despues_de_la_lista() {
        let con_parrafo = "\
Criterios de aceptación:
- Uno
- Dos

Notas fuera de la lista.
- No debe entrar
";
        assert_eq!(acceptance_criteria(con_parrafo), vec!["Uno", "Dos"]);

        let con_titulo = "\
Criterios de aceptación:
- Uno
## Notas
- Tampoco debe entrar
";
        assert_eq!(acceptance_criteria(con_titulo), vec!["Uno"]);
    }

    #[test]
    fn acceptance_criteria_devuelve_vacio_sin_titulo_o_sin_lista() {
        let sin_titulo = "\
Descripción normal.

- Elemento cualquiera
- Otro elemento
";
        assert!(acceptance_criteria(sin_titulo).is_empty());

        let sin_lista = "\
Criterios de aceptación:

Todavía por definir.
";
        assert!(acceptance_criteria(sin_lista).is_empty());

        assert!(acceptance_criteria("Criterios de aceptación:\n").is_empty());
    }

    #[test]
    fn review_prompt_exacto_con_y_sin_criterios_y_sin_descripcion() {
        let criterios = vec!["uno".to_string(), "dos".to_string()];

        let completo = review_prompt(
            "Arreglar foco",
            "Al cerrar una pestaña.",
            &criterios,
            "aaa",
            "bbb",
        );
        assert_eq!(
            completo,
            "\
Revisa el cambio entre los commits aaa y bbb (git diff aaa bbb).

La tarea era:

Arreglar foco

Al cerrar una pestaña.

Criterios de aceptación, con el número que debes usar en tu respuesta:
1. uno
2. dos"
        );

        let sin_criterios =
            review_prompt("Arreglar foco", "Al cerrar una pestaña.", &[], "aaa", "bbb");
        assert_eq!(
            sin_criterios,
            "\
Revisa el cambio entre los commits aaa y bbb (git diff aaa bbb).

La tarea era:

Arreglar foco

Al cerrar una pestaña.

La tarea no tiene criterios de aceptación: compara el cambio con el título y la descripción, y entrega «criteria» vacía."
        );

        let sin_descripcion = review_prompt("Arreglar foco", "   \n\t ", &criterios, "aaa", "bbb");
        assert_eq!(
            sin_descripcion,
            "\
Revisa el cambio entre los commits aaa y bbb (git diff aaa bbb).

La tarea era:

Arreglar foco

Criterios de aceptación, con el número que debes usar en tu respuesta:
1. uno
2. dos"
        );
    }

    #[test]
    fn serde_de_agent_review_ida_y_vuelta_y_minimo() {
        let review = AgentReview {
            outcome: ReviewOutcome::Reviewed,
            head: Some("0123456789abcdef".into()),
            finished: 1_700_000_000,
            reviewer: "claude".into(),
            reason: String::new(),
            important: 1,
            minor: 2,
            criteria: vec![
                CriterionReport {
                    text: "Cubre vacíos".into(),
                    result: CriterionResult::Met,
                    reason: "Verificado en tests".into(),
                },
                CriterionReport {
                    text: "Sin regresiones".into(),
                    result: CriterionResult::Unknown,
                    reason: String::new(),
                },
            ],
        };

        let json = serde_json::to_string(&review).unwrap();
        assert!(!json.contains("\"reason\":\"\""));
        let decoded: AgentReview = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, review);

        let failed: AgentReview = serde_json::from_str(r#"{"outcome":"failed"}"#).unwrap();
        assert_eq!(
            failed,
            AgentReview {
                outcome: ReviewOutcome::Failed,
                head: None,
                finished: 0,
                reviewer: String::new(),
                reason: String::new(),
                important: 0,
                minor: 0,
                criteria: Vec::new(),
            }
        );

        let minimal_json = serde_json::to_value(&failed).unwrap();
        assert_eq!(
            minimal_json,
            serde_json::json!({
                "outcome": "failed",
                "finished": 0,
                "important": 0,
                "minor": 0,
            })
        );
    }

    #[test]
    fn parse_review_salida_como_claude() {
        let stdout = serde_json::json!({
            "type": "result",
            "is_error": false,
            "result": "Revisión completada",
            "structured_output": {
                "comments": [
                    {
                        "file": "src/lib.rs",
                        "line": 12,
                        "importance": "importante",
                        "text": "  Falta validar nulos  "
                    },
                    {
                        "file": "src/main.rs",
                        "line": 4,
                        "importance": "menor",
                        "text": "Nombre confuso"
                    }
                ],
                "criteria": [
                    {
                        "number": 1,
                        "result": "cumplido",
                        "reason": "  Cubierto por tests  "
                    },
                    {
                        "number": 2,
                        "result": "no cumplido",
                        "reason": "Falta el caso vacío"
                    },
                    {
                        "number": 3,
                        "result": "no comprobable",
                        "reason": "Requiere hardware"
                    }
                ]
            }
        })
        .to_string();
        let criteria = vec![
            "Valida entradas".to_string(),
            "Maneja vacíos".to_string(),
            "Funciona en GPU".to_string(),
        ];

        let parsed = parse_review(&stdout, &criteria, &[]).unwrap();
        assert_eq!(
            parsed,
            ParsedReview {
                comments: vec![
                    ReviewComment {
                        file: "src/lib.rs".into(),
                        line: 12,
                        importance: Importance::Important,
                        text: "Falta validar nulos".into(),
                    },
                    ReviewComment {
                        file: "src/main.rs".into(),
                        line: 4,
                        importance: Importance::Minor,
                        text: "Nombre confuso".into(),
                    },
                ],
                criteria: vec![
                    CriterionReport {
                        text: "Valida entradas".into(),
                        result: CriterionResult::Met,
                        reason: "Cubierto por tests".into(),
                    },
                    CriterionReport {
                        text: "Maneja vacíos".into(),
                        result: CriterionResult::Unmet,
                        reason: "Falta el caso vacío".into(),
                    },
                    CriterionReport {
                        text: "Funciona en GPU".into(),
                        result: CriterionResult::Unknown,
                        reason: "Requiere hardware".into(),
                    },
                ],
            }
        );
    }

    #[test]
    fn parse_review_salida_como_antigravity() {
        let stdout = serde_json::json!({
            "status": "SUCCESS",
            "response": "Todo revisado",
            "structured_output": {
                "comments": [],
                "criteria": [
                    {
                        "number": 1,
                        "result": "cumplido",
                        "reason": "Verificado"
                    }
                ]
            }
        })
        .to_string();
        let criteria = vec!["Compila sin avisos".to_string()];

        let parsed = parse_review(&stdout, &criteria, &[]).unwrap();
        assert!(parsed.comments.is_empty());
        assert_eq!(
            parsed.criteria,
            vec![CriterionReport {
                text: "Compila sin avisos".into(),
                result: CriterionResult::Met,
                reason: "Verificado".into(),
            }]
        );
    }

    #[test]
    fn parse_review_con_linea_de_aviso_antes_del_json() {
        let json = serde_json::json!({
            "type": "result",
            "is_error": false,
            "structured_output": {
                "comments": [
                    {
                        "file": "a.rs",
                        "line": 7,
                        "importance": "menor",
                        "text": "Detalle"
                    }
                ],
                "criteria": []
            }
        })
        .to_string();
        let stdout = format!("AVISO: herramienta experimental\n{json}\n\n");

        let parsed = parse_review(&stdout, &[], &[]).unwrap();
        assert_eq!(parsed.comments.len(), 1);
        assert_eq!(parsed.comments[0].file, "a.rs");
        assert_eq!(parsed.comments[0].line, 7);
    }

    #[test]
    fn parse_review_sin_structured_output_o_invalido() {
        let sin_campo = r#"{"type":"result","is_error":false,"result":"listo"}"#;
        assert_eq!(
            parse_review(sin_campo, &[], &[]),
            Err("el revisor terminó sin entregar su resultado".into())
        );

        let nulo = r#"{"type":"result","is_error":false,"structured_output":null}"#;
        assert_eq!(
            parse_review(nulo, &[], &[]),
            Err("el revisor terminó sin entregar su resultado".into())
        );

        let forma_invalida =
            r#"{"type":"result","is_error":false,"structured_output":{"comments":"no"}}"#;
        assert_eq!(
            parse_review(forma_invalida, &[], &[]),
            Err("el revisor terminó sin entregar su resultado".into())
        );
    }

    #[test]
    fn parse_review_con_is_error() {
        let con_texto = serde_json::json!({
            "type": "result",
            "is_error": true,
            "result": "\n   \n  Falló la autenticación con el servidor  \nsegunda línea"
        })
        .to_string();
        assert_eq!(
            parse_review(&con_texto, &[], &[]),
            Err("Falló la autenticación con el servidor".into())
        );

        let largo = "é".repeat(250);
        let con_largo = serde_json::json!({
            "type": "result",
            "is_error": true,
            "result": largo
        })
        .to_string();
        let err = parse_review(&con_largo, &[], &[]).unwrap_err();
        assert_eq!(err.chars().count(), 200);
        assert_eq!(err, "é".repeat(200));

        let vacio = serde_json::json!({
            "type": "result",
            "is_error": true,
            "result": "   \n\t  "
        })
        .to_string();
        assert_eq!(
            parse_review(&vacio, &[], &[]),
            Err("el revisor terminó sin entregar su resultado".into())
        );
    }

    #[test]
    fn parse_review_con_texto_que_no_es_json() {
        assert_eq!(
            parse_review("error fatal sin formato", &[], &[]),
            Err("el revisor no entregó un resultado legible".into())
        );
        assert_eq!(
            parse_review("   \n\n", &[], &[]),
            Err("el revisor no entregó un resultado legible".into())
        );
        assert_eq!(
            parse_review("[1, 2, 3]", &[], &[]),
            Err("el revisor no entregó un resultado legible".into())
        );
    }

    #[test]
    fn parse_review_normaliza_rutas_y_descarta_vacios() {
        let stdout = serde_json::json!({
            "structured_output": {
                "comments": [
                    {
                        "file": "/tmp/wt/crates/hw-core/src/lib.rs",
                        "line": 10,
                        "importance": "importante",
                        "text": "Uno"
                    },
                    {
                        "file": "/private/tmp/wt/./src/main.rs",
                        "line": 20,
                        "importance": "menor",
                        "text": "Dos"
                    },
                    {
                        "file": "./README.md",
                        "line": 3,
                        "importance": "menor",
                        "text": "Tres"
                    },
                    {
                        "file": "/tmp/wt2/otro.rs",
                        "line": 5,
                        "importance": "menor",
                        "text": "Cuatro"
                    },
                    {
                        "file": "   ",
                        "line": 1,
                        "importance": "importante",
                        "text": "Sin archivo"
                    },
                    {
                        "file": "/tmp/wt/",
                        "line": 1,
                        "importance": "importante",
                        "text": "Solo raíz"
                    },
                    {
                        "file": "src/vacio.rs",
                        "line": 1,
                        "importance": "importante",
                        "text": "   \n  "
                    }
                ],
                "criteria": []
            }
        })
        .to_string();

        let parsed = parse_review(&stdout, &[], &["/tmp/wt", "/private/tmp/wt/"]).unwrap();
        let files: Vec<&str> = parsed.comments.iter().map(|c| c.file.as_str()).collect();
        assert_eq!(
            files,
            vec![
                "crates/hw-core/src/lib.rs",
                "src/main.rs",
                "README.md",
                "/tmp/wt2/otro.rs",
            ]
        );
    }

    #[test]
    fn parse_review_acota_lineas_cero_negativa_y_desbordada() {
        let stdout = serde_json::json!({
            "structured_output": {
                "comments": [
                    {
                        "file": "a.rs",
                        "line": 0,
                        "importance": "importante",
                        "text": "Cero"
                    },
                    {
                        "file": "b.rs",
                        "line": -15,
                        "importance": "importante",
                        "text": "Negativa"
                    },
                    {
                        "file": "c.rs",
                        "line": 5_000_000_000_i64,
                        "importance": "importante",
                        "text": "Enorme"
                    }
                ],
                "criteria": []
            }
        })
        .to_string();

        let parsed = parse_review(&stdout, &[], &[]).unwrap();
        let lines: Vec<u32> = parsed.comments.iter().map(|c| c.line).collect();
        assert_eq!(lines, vec![1, 1, u32::MAX]);
    }

    #[test]
    fn parse_review_ordena_por_importancia_y_respeta_tope_de_50() {
        let mut raw_comments = Vec::new();
        for i in 0..55 {
            raw_comments.push(serde_json::json!({
                "file": format!("menor_{i}.rs"),
                "line": i + 1,
                "importance": "menor",
                "text": format!("Menor {i}")
            }));
        }
        for i in 0..3 {
            raw_comments.push(serde_json::json!({
                "file": format!("imp_{i}.rs"),
                "line": i + 1,
                "importance": "importante",
                "text": format!("Importante {i}")
            }));
        }
        let stdout = serde_json::json!({
            "structured_output": {
                "comments": raw_comments,
                "criteria": []
            }
        })
        .to_string();

        let parsed = parse_review(&stdout, &[], &[]).unwrap();
        assert_eq!(parsed.comments.len(), MAX_REVIEW_COMMENTS);
        assert_eq!(parsed.comments[0].text, "Importante 0");
        assert_eq!(parsed.comments[1].text, "Importante 1");
        assert_eq!(parsed.comments[2].text, "Importante 2");
        assert_eq!(parsed.comments[3].text, "Menor 0");
        assert_eq!(parsed.comments[49].text, "Menor 46");
        assert!(
            parsed.comments[..3]
                .iter()
                .all(|c| c.importance == Importance::Important)
        );
        assert!(
            parsed.comments[3..]
                .iter()
                .all(|c| c.importance == Importance::Minor)
        );
    }

    #[test]
    fn parse_review_criterios_faltante_repetido_y_sobrantes() {
        let stdout = serde_json::json!({
            "structured_output": {
                "comments": [],
                "criteria": [
                    {
                        "number": 0,
                        "result": "cumplido",
                        "reason": "Inválido"
                    },
                    {
                        "number": -2,
                        "result": "cumplido",
                        "reason": "Negativo"
                    },
                    {
                        "number": 3,
                        "result": "no cumplido",
                        "reason": "  Primero gana  "
                    },
                    {
                        "number": 3,
                        "result": "cumplido",
                        "reason": "Segundo repetido"
                    },
                    {
                        "number": 1,
                        "result": "cumplido",
                        "reason": "Ok"
                    },
                    {
                        "number": 99,
                        "result": "cumplido",
                        "reason": "Sobrante"
                    }
                ]
            }
        })
        .to_string();
        let criteria = vec!["Uno".to_string(), "Dos".to_string(), "Tres".to_string()];

        let parsed = parse_review(&stdout, &criteria, &[]).unwrap();
        assert_eq!(
            parsed.criteria,
            vec![
                CriterionReport {
                    text: "Uno".into(),
                    result: CriterionResult::Met,
                    reason: "Ok".into(),
                },
                CriterionReport {
                    text: "Dos".into(),
                    result: CriterionResult::Unknown,
                    reason: "el revisor no respondió por este criterio".into(),
                },
                CriterionReport {
                    text: "Tres".into(),
                    result: CriterionResult::Unmet,
                    reason: "Primero gana".into(),
                },
            ]
        );
    }

    #[test]
    fn place_comments_en_y_fuera_de_changed_y_con_changed_vacio() {
        let comments = vec![
            ReviewComment {
                file: "src/b.rs".into(),
                line: 25,
                importance: Importance::Important,
                text: "Desbordamiento".into(),
            },
            ReviewComment {
                file: "src/otro.rs".into(),
                line: 9,
                importance: Importance::Minor,
                text: "Llamada afectada".into(),
            },
        ];
        let changed = vec!["src/a.rs".to_string(), "src/b.rs".to_string()];

        let placed = place_comments(comments.clone(), &changed, |file, line| {
            format!("{file}@{line}")
        });
        assert_eq!(
            placed,
            vec![
                PlacedComment {
                    path: "src/b.rs".into(),
                    line: 25,
                    quote: "src/b.rs@25".into(),
                    importance: Importance::Important,
                    text: "Desbordamiento".into(),
                },
                PlacedComment {
                    path: "src/a.rs".into(),
                    line: 1,
                    quote: String::new(),
                    importance: Importance::Minor,
                    text: "En src/otro.rs:9, fuera de los archivos del cambio: Llamada afectada"
                        .into(),
                },
            ]
        );

        let sin_cambios = place_comments(comments, &[], |_, _| panic!("no debe pedir cita"));
        assert!(sin_cambios.is_empty());
    }
}
