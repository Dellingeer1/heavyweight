//! Protocolo IPC: una petición JSON por línea, una respuesta JSON por línea.
//!
//! Lo usan el CLI (`vord report …`), los hooks de los agentes y, en el
//! futuro, la comunicación entre la UI y el daemon.

use serde::{Deserialize, Serialize};

use crate::agent::{AgentState, AgentStatus};
use crate::task::TaskKind;

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// Un agente reporta su estado (hooks / autorreporte).
    Report {
        pane: u64,
        state: AgentState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
        /// Id de la conversación del agente, para reanudarla.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        /// Carpeta del agente según el hook.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
    },
    /// Deja de considerar el pane como agente reportado (vuelve a heurística).
    Clear {
        pane: u64,
    },
    ListAgents,
    ListPanes,
    /// Escribe texto en un pane (como si se tecleara).
    SendText {
        pane: u64,
        text: String,
    },
    /// Abre un tab nuevo en el proyecto activo, opcionalmente con un comando.
    NewTab {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<String>,
    },
    Focus {
        pane: u64,
    },
    /// Renombra el tab que contiene `pane` (o el tab activo si se omite).
    /// `name: None` o vacío vuelve al título automático.
    RenameTab {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Diagnóstico: contadores de render, reactor, atlas y panes. Con `reset`,
    /// después de responder pone en cero los máximos y las muestras de latencia
    /// (los contadores acumulados no cambian). Sin `reset` se serializa igual que
    /// antes (`{"cmd":"stats"}`), así que sigue siendo compatible.
    Stats {
        #[serde(default, skip_serializing_if = "is_false")]
        reset: bool,
    },
    /// Trae la ventana al frente y la activa.
    Raise,
    /// Abre una carpeta como proyecto (o activa el existente) y trae la ventana
    /// al frente. Ningún hook la usa: la app anterior responde "petición inválida".
    OpenProject {
        path: String,
    },
    /// Depuración: guarda un PNG de la ventana (render fuera de pantalla).
    Snapshot {
        path: String,
    },
    /// Depuración/automatización: teclas separadas por espacios ("cmd+t cmd+d").
    /// Se enrutan como el teclado: con un campo de texto abierto (renombre de
    /// un tab) las teclas de edición (`enter`, `escape`, `backspace`, letras…)
    /// van al campo; si no, solo cuentan los atajos de la app. Nunca llegan al
    /// pane.
    Key {
        keys: String,
    },
    /// Pruebas: escribe `text` en el campo de texto abierto. Sin campo abierto
    /// no hace nada (no escribe en el pane). Ningún hook la usa: la app
    /// anterior la responde con "petición inválida".
    Type {
        text: String,
    },
    /// Depuración: mueve el puntero virtual (puntos) para ver hovers/tooltips.
    /// Con `cmd_held`, como si se mantuviera `⌘` (destino de los hipervínculos).
    /// No se llama `cmd`: ese es el nombre de la etiqueta de la petición.
    Mouse {
        x: f32,
        y: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        cmd_held: bool,
    },
    UpdateStatus {
        state: String,
        current: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        latest: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes_url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    TaskPr {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
    },
    TaskDone {
        pane: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
    TaskPropose {
        pane: u64,
        what: String,
        #[serde(default)]
        how: String,
        #[serde(default)]
        criteria: Vec<String>,
    },
    Subagent {
        pane: u64,
        id: String,
        active: bool,
    },
    TaskNew {
        pane: u64,
        title: String,
        #[serde(default)]
        description: String,
        #[serde(default)]
        launch: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worktree: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<TaskKind>,
    },
    TaskList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pane: Option<u64>,
        #[serde(default, skip_serializing_if = "is_false")]
        all: bool,
    },
    TaskShow {
        id: u64,
    },
    TaskWait {
        id: u64,
    },
    Ping,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentEntry {
    pub pane: u64,
    pub agent: String,
    pub status: AgentStatus,
    pub workspace: String,
    pub tab: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaneEntry {
    pub pane: u64,
    pub workspace: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub tab: usize,
    pub cwd: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// Pane enfocado del tab activo del proyecto activo.
    #[serde(default)]
    pub focused: bool,
    /// Se está mostrando (tab activo del proyecto activo).
    #[serde(default)]
    pub visible: bool,
    /// El proceso ya fue lanzado (los panes restaurados se lanzan al verse).
    #[serde(default)]
    pub spawned: bool,
    /// Área del texto en la ventana, en puntos: x, y, ancho y alto. Solo en los
    /// panes visibles; sirve para ubicar el mouse en pruebas (`vord mouse`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<[f32; 4]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskEntry {
    pub id: u64,
    pub project: String,
    pub title: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub by_agent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<TaskKind>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Response {
    Agents {
        agents: Vec<AgentEntry>,
    },
    Panes {
        panes: Vec<PaneEntry>,
    },
    /// Debe ir antes de `Ok`: con `untagged` gana la primera variante que encaje.
    Stats {
        ok: bool,
        stats: serde_json::Map<String, serde_json::Value>,
    },
    Pr {
        ok: bool,
        number: u64,
        url: String,
        #[serde(default, skip_serializing_if = "is_false")]
        updated: bool,
    },
    Task {
        ok: bool,
        task: Box<TaskEntry>,
    },
    Tasks {
        ok: bool,
        tasks: Vec<TaskEntry>,
    },
    Pane {
        ok: bool,
        pane: u64,
    },
    /// Debe ir antes de `Ok`: `{"ok":false,"error":...}` encajaría en `Ok` si fuera después.
    Error {
        ok: bool,
        error: String,
    },
    Ok {
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
}

impl Response {
    pub fn ok() -> Self {
        Self::Ok {
            ok: true,
            message: None,
        }
    }

    pub fn ok_with(message: impl Into<String>) -> Self {
        Self::Ok {
            ok: true,
            message: Some(message.into()),
        }
    }

    pub fn error(msg: impl Into<String>) -> Self {
        Self::Error {
            ok: false,
            error: msg.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_json() {
        let r: Request =
            serde_json::from_str(r#"{"cmd":"report","pane":3,"state":"blocked","agent":"claude"}"#)
                .unwrap();
        assert_eq!(
            r,
            Request::Report {
                pane: 3,
                state: AgentState::Blocked,
                agent: Some("claude".into()),
                summary: None,
                session: None,
                cwd: None,
            }
        );
        let s = serde_json::to_string(&Request::ListAgents).unwrap();
        assert_eq!(s, r#"{"cmd":"list_agents"}"#);
    }

    #[test]
    fn report_session_y_cwd_son_compatibles() {
        let old: Request =
            serde_json::from_str(r#"{"cmd":"report","pane":1,"state":"idle"}"#).unwrap();
        assert_eq!(
            old,
            Request::Report {
                pane: 1,
                state: AgentState::Idle,
                agent: None,
                summary: None,
                session: None,
                cwd: None,
            }
        );
        let serialized_old = serde_json::to_string(&old).unwrap();
        assert!(!serialized_old.contains("\"session\""));
        assert!(!serialized_old.contains("\"cwd\""));

        let full = Request::Report {
            pane: 1,
            state: AgentState::Working,
            agent: Some("claude".into()),
            summary: None,
            session: Some("550e8400-e29b-41d4-a716-446655440000".into()),
            cwd: Some("/tmp/proyecto".into()),
        };
        let s = serde_json::to_string(&full).unwrap();
        let back: Request = serde_json::from_str(&s).unwrap();
        assert_eq!(back, full);
    }

    #[test]
    fn stats_reset_is_backward_compatible() {
        // Sin reset se serializa como la variante unitaria anterior.
        let s = serde_json::to_string(&Request::Stats { reset: false }).unwrap();
        assert_eq!(s, r#"{"cmd":"stats"}"#);
        let r: Request = serde_json::from_str(r#"{"cmd":"stats"}"#).unwrap();
        assert_eq!(r, Request::Stats { reset: false });
        let r: Request = serde_json::from_str(r#"{"cmd":"stats","reset":true}"#).unwrap();
        assert_eq!(r, Request::Stats { reset: true });
    }

    #[test]
    fn mouse_cmd_held_is_backward_compatible() {
        let r: Request = serde_json::from_str(r#"{"cmd":"mouse","x":1.0,"y":2.0}"#).unwrap();
        assert_eq!(
            r,
            Request::Mouse {
                x: 1.0,
                y: 2.0,
                cmd_held: false
            }
        );
        let s = serde_json::to_string(&Request::Mouse {
            x: 1.0,
            y: 2.0,
            cmd_held: true,
        })
        .unwrap();
        assert_eq!(s, r#"{"cmd":"mouse","x":1.0,"y":2.0,"cmd_held":true}"#);
    }

    #[test]
    fn type_request() {
        let r: Request = serde_json::from_str(r#"{"cmd":"type","text":"x"}"#).unwrap();
        assert_eq!(r, Request::Type { text: "x".into() });
        let s = serde_json::to_string(&Request::Type { text: "API".into() }).unwrap();
        assert_eq!(s, r#"{"cmd":"type","text":"API"}"#);
    }

    #[test]
    fn open_project_request() {
        let req = Request::OpenProject {
            path: "/tmp/mi-proyecto".into(),
        };
        let json = r#"{"cmd":"open_project","path":"/tmp/mi-proyecto"}"#;
        assert_eq!(serde_json::to_string(&req).unwrap(), json);
        assert_eq!(serde_json::from_str::<Request>(json).unwrap(), req);
    }

    #[test]
    fn existing_requests_serialize_as_before() {
        let cases = [
            (
                Request::Key {
                    keys: "cmd+t".into(),
                },
                r#"{"cmd":"key","keys":"cmd+t"}"#,
            ),
            (Request::ListPanes, r#"{"cmd":"list_panes"}"#),
            (Request::Ping, r#"{"cmd":"ping"}"#),
            (Request::Raise, r#"{"cmd":"raise"}"#),
            (Request::Clear { pane: 3 }, r#"{"cmd":"clear","pane":3}"#),
            (
                Request::SendText {
                    pane: 3,
                    text: "ls".into(),
                },
                r#"{"cmd":"send_text","pane":3,"text":"ls"}"#,
            ),
            (
                Request::RenameTab {
                    pane: Some(3),
                    name: Some("API".into()),
                },
                r#"{"cmd":"rename_tab","pane":3,"name":"API"}"#,
            ),
            (
                Request::NewTab {
                    cwd: None,
                    command: None,
                },
                r#"{"cmd":"new_tab"}"#,
            ),
            (Request::Focus { pane: 3 }, r#"{"cmd":"focus","pane":3}"#),
            (
                Request::Snapshot {
                    path: "/tmp/a.png".into(),
                },
                r#"{"cmd":"snapshot","path":"/tmp/a.png"}"#,
            ),
            (
                Request::UpdateStatus {
                    state: "available".into(),
                    current: "1.1.0".into(),
                    latest: Some("1.2.0".into()),
                    notes_url: Some("https://example.invalid/v1.2.0".into()),
                    message: Some("Actualización disponible".into()),
                },
                r#"{"cmd":"update_status","state":"available","current":"1.1.0","latest":"1.2.0","notes_url":"https://example.invalid/v1.2.0","message":"Actualización disponible"}"#,
            ),
            (
                Request::UpdateStatus {
                    state: "up_to_date".into(),
                    current: "1.1.0".into(),
                    latest: None,
                    notes_url: None,
                    message: None,
                },
                r#"{"cmd":"update_status","state":"up_to_date","current":"1.1.0"}"#,
            ),
        ];
        for (req, json) in cases {
            assert_eq!(serde_json::to_string(&req).unwrap(), json);
            assert_eq!(serde_json::from_str::<Request>(json).unwrap(), req);
        }
    }

    #[test]
    fn response_json_roundtrip() {
        let err = Response::error("pane inexistente");
        let s = serde_json::to_string(&err).unwrap();
        let back: Response = serde_json::from_str(&s).unwrap();
        assert_eq!(back, err);

        let ok = Response::ok();
        let s = serde_json::to_string(&ok).unwrap();
        let back: Response = serde_json::from_str(&s).unwrap();
        assert_eq!(back, ok);

        let pane = Response::Pane { ok: true, pane: 42 };
        let s = serde_json::to_string(&pane).unwrap();
        let back: Response = serde_json::from_str(&s).unwrap();
        assert_eq!(back, pane);

        let stats = Response::Stats {
            ok: true,
            stats: serde_json::Map::new(),
        };
        let s = serde_json::to_string(&stats).unwrap();
        let back: Response = serde_json::from_str(&s).unwrap();
        assert_eq!(back, stats);
    }

    #[test]
    fn pane_entry_task_es_compatible() {
        let old = r#"{"pane":1,"workspace":"repo","tab":1,"cwd":"/tmp/repo","title":"zsh"}"#;
        let entry: PaneEntry = serde_json::from_str(old).unwrap();
        assert_eq!(entry.task, None);
        let serialized = serde_json::to_string(&entry).unwrap();
        assert!(!serialized.contains("\"task\""));

        let with_task = PaneEntry {
            task: Some("mi tarea".into()),
            ..entry
        };
        let s = serde_json::to_string(&with_task).unwrap();
        assert!(s.contains("\"task\":\"mi tarea\""));
        let back: PaneEntry = serde_json::from_str(&s).unwrap();
        assert_eq!(back, with_task);
    }

    #[test]
    fn task_pr_y_task_done_ida_y_vuelta() {
        let min_pr = Request::TaskPr {
            pane: 3,
            title: None,
            body: None,
        };
        let min_pr_json = r#"{"cmd":"task_pr","pane":3}"#;
        assert_eq!(serde_json::to_string(&min_pr).unwrap(), min_pr_json);
        assert_eq!(
            serde_json::from_str::<Request>(min_pr_json).unwrap(),
            min_pr
        );

        let full_pr = Request::TaskPr {
            pane: 3,
            title: Some("Título".into()),
            body: Some("Cuerpo".into()),
        };
        let full_pr_json = serde_json::to_string(&full_pr).unwrap();
        assert_eq!(
            serde_json::from_str::<Request>(&full_pr_json).unwrap(),
            full_pr
        );

        let min_done = Request::TaskDone {
            pane: 3,
            summary: None,
        };
        let min_done_json = r#"{"cmd":"task_done","pane":3}"#;
        assert_eq!(serde_json::to_string(&min_done).unwrap(), min_done_json);
        assert_eq!(
            serde_json::from_str::<Request>(min_done_json).unwrap(),
            min_done
        );

        let full_done = Request::TaskDone {
            pane: 3,
            summary: Some("Listo para revisar".into()),
        };
        let full_done_json = serde_json::to_string(&full_done).unwrap();
        assert_eq!(
            serde_json::from_str::<Request>(&full_done_json).unwrap(),
            full_done
        );
    }

    #[test]
    fn propuesta_del_refinador_completa_y_solo_con_que_hacer() {
        let minimal: Request =
            serde_json::from_str(r#"{"cmd":"task_propose","pane":3,"what":"Agregar X"}"#).unwrap();
        assert_eq!(
            minimal,
            Request::TaskPropose {
                pane: 3,
                what: "Agregar X".into(),
                how: String::new(),
                criteria: Vec::new(),
            }
        );

        let full = Request::TaskPropose {
            pane: 3,
            what: "Agregar X".into(),
            how: "en a.rs\ny b.rs".into(),
            criteria: vec!["uno".into(), "dos".into()],
        };
        let json = r#"{"cmd":"task_propose","pane":3,"what":"Agregar X","how":"en a.rs\ny b.rs","criteria":["uno","dos"]}"#;
        assert_eq!(serde_json::to_string(&full).unwrap(), json);
        assert_eq!(serde_json::from_str::<Request>(json).unwrap(), full);
    }

    #[test]
    fn response_pr_y_desambiguacion_untagged() {
        let created = Response::Pr {
            ok: true,
            number: 12,
            url: "https://example.invalid/pr/12".into(),
            updated: false,
        };
        let created_json = serde_json::to_string(&created).unwrap();
        assert!(!created_json.contains("updated"));
        assert_eq!(
            serde_json::from_str::<Response>(&created_json).unwrap(),
            created
        );

        let updated = Response::Pr {
            ok: true,
            number: 12,
            url: "https://example.invalid/pr/12".into(),
            updated: true,
        };
        let updated_json = serde_json::to_string(&updated).unwrap();
        assert!(updated_json.contains(r#""updated":true"#));
        assert_eq!(
            serde_json::from_str::<Response>(&updated_json).unwrap(),
            updated
        );

        assert_eq!(
            serde_json::from_str::<Response>(r#"{"ok":true}"#).unwrap(),
            Response::Ok {
                ok: true,
                message: None,
            }
        );
        assert_eq!(
            serde_json::from_str::<Response>(r#"{"ok":false,"error":"x"}"#).unwrap(),
            Response::Error {
                ok: false,
                error: "x".into(),
            }
        );
        assert_eq!(
            serde_json::from_str::<Response>(r#"{"ok":true,"pane":4}"#).unwrap(),
            Response::Pane { ok: true, pane: 4 }
        );
    }

    #[test]
    fn subagent_request_ida_y_vuelta() {
        let start = Request::Subagent {
            pane: 3,
            id: "a4f4".into(),
            active: true,
        };
        let start_json = r#"{"cmd":"subagent","pane":3,"id":"a4f4","active":true}"#;
        assert_eq!(serde_json::to_string(&start).unwrap(), start_json);
        assert_eq!(serde_json::from_str::<Request>(start_json).unwrap(), start);

        let stop = Request::Subagent {
            pane: 3,
            id: "a4f4".into(),
            active: false,
        };
        let stop_json = r#"{"cmd":"subagent","pane":3,"id":"a4f4","active":false}"#;
        assert_eq!(serde_json::to_string(&stop).unwrap(), stop_json);
        assert_eq!(serde_json::from_str::<Request>(stop_json).unwrap(), stop);
    }

    #[test]
    fn task_requests_ida_y_vuelta() {
        let min_new = Request::TaskNew {
            pane: 3,
            title: "Arreglar bug".into(),
            description: String::new(),
            launch: false,
            worktree: None,
            link: None,
            profile: None,
            kind: None,
        };
        assert_eq!(
            serde_json::from_str::<Request>(
                r#"{"cmd":"task_new","pane":3,"title":"Arreglar bug"}"#
            )
            .unwrap(),
            min_new
        );
        let min_new_json =
            r#"{"cmd":"task_new","pane":3,"title":"Arreglar bug","description":"","launch":false}"#;
        assert_eq!(serde_json::to_string(&min_new).unwrap(), min_new_json);
        assert_eq!(
            serde_json::from_str::<Request>(min_new_json).unwrap(),
            min_new
        );

        let full_new = Request::TaskNew {
            pane: 3,
            title: "Arreglar bug".into(),
            description: "Detalle".into(),
            launch: true,
            worktree: Some(false),
            link: Some("https://example.invalid/1".into()),
            profile: None,
            kind: None,
        };
        let full_new_json = r#"{"cmd":"task_new","pane":3,"title":"Arreglar bug","description":"Detalle","launch":true,"worktree":false,"link":"https://example.invalid/1"}"#;
        assert_eq!(serde_json::to_string(&full_new).unwrap(), full_new_json);
        assert_eq!(
            serde_json::from_str::<Request>(full_new_json).unwrap(),
            full_new
        );

        let with_profile_new = Request::TaskNew {
            pane: 3,
            title: "Arreglar bug".into(),
            description: "Detalle".into(),
            launch: true,
            worktree: Some(false),
            link: Some("https://example.invalid/1".into()),
            profile: Some("rapido".into()),
            kind: None,
        };
        let with_profile_new_json = r#"{"cmd":"task_new","pane":3,"title":"Arreglar bug","description":"Detalle","launch":true,"worktree":false,"link":"https://example.invalid/1","profile":"rapido"}"#;
        assert_eq!(
            serde_json::to_string(&with_profile_new).unwrap(),
            with_profile_new_json
        );
        assert_eq!(
            serde_json::from_str::<Request>(with_profile_new_json).unwrap(),
            with_profile_new
        );

        let min_list = Request::TaskList {
            pane: None,
            all: false,
        };
        let min_list_json = r#"{"cmd":"task_list"}"#;
        assert_eq!(serde_json::to_string(&min_list).unwrap(), min_list_json);
        assert_eq!(
            serde_json::from_str::<Request>(min_list_json).unwrap(),
            min_list
        );

        let full_list = Request::TaskList {
            pane: Some(7),
            all: true,
        };
        let full_list_json = r#"{"cmd":"task_list","pane":7,"all":true}"#;
        assert_eq!(serde_json::to_string(&full_list).unwrap(), full_list_json);
        assert_eq!(
            serde_json::from_str::<Request>(full_list_json).unwrap(),
            full_list
        );

        let show = Request::TaskShow { id: 9 };
        let show_json = r#"{"cmd":"task_show","id":9}"#;
        assert_eq!(serde_json::to_string(&show).unwrap(), show_json);
        assert_eq!(serde_json::from_str::<Request>(show_json).unwrap(), show);

        let wait = Request::TaskWait { id: 9 };
        let wait_json = r#"{"cmd":"task_wait","id":9}"#;
        assert_eq!(serde_json::to_string(&wait).unwrap(), wait_json);
        assert_eq!(serde_json::from_str::<Request>(wait_json).unwrap(), wait);
    }

    #[test]
    fn el_tipo_de_la_tarea_es_opcional_en_el_ipc() {
        for (kind, id) in [
            (TaskKind::Idea, "idea"),
            (TaskKind::Feature, "feature"),
            (TaskKind::Fix, "fix"),
        ] {
            let json = format!(
                r#"{{"cmd":"task_new","pane":3,"title":"A","description":"","launch":false,"kind":"{id}"}}"#
            );
            let request = Request::TaskNew {
                pane: 3,
                title: "A".into(),
                description: String::new(),
                launch: false,
                worktree: None,
                link: None,
                profile: None,
                kind: Some(kind),
            };
            assert_eq!(serde_json::to_string(&request).unwrap(), json);
            assert_eq!(serde_json::from_str::<Request>(&json).unwrap(), request);
        }

        let old_json = r#"{"id":1,"project":"hw","title":"A","state":"pendiente"}"#;
        let old: TaskEntry = serde_json::from_str(old_json).unwrap();
        assert_eq!(old.kind, None);
        assert_eq!(serde_json::to_string(&old).unwrap(), old_json);

        let typed_json = r#"{"id":1,"project":"hw","title":"A","state":"pendiente","kind":"fix"}"#;
        let typed: TaskEntry = serde_json::from_str(typed_json).unwrap();
        assert_eq!(typed.kind, Some(TaskKind::Fix));
        assert_eq!(serde_json::to_string(&typed).unwrap(), typed_json);
    }

    #[test]
    fn response_task_y_tasks_y_compatibilidad_untagged() {
        let min_entry = TaskEntry {
            id: 1,
            project: "heavyweight".into(),
            title: "Tarea".into(),
            state: "pending".into(),
            description: String::new(),
            branch: None,
            worktree: None,
            pr: None,
            pr_url: None,
            summary: None,
            link: None,
            by_agent: false,
            profile: None,
            kind: None,
        };
        let min_resp = Response::Task {
            ok: true,
            task: Box::new(min_entry.clone()),
        };
        let min_json = r#"{"ok":true,"task":{"id":1,"project":"heavyweight","title":"Tarea","state":"pending"}}"#;
        assert_eq!(serde_json::to_string(&min_resp).unwrap(), min_json);
        assert_eq!(
            serde_json::from_str::<Response>(min_json).unwrap(),
            min_resp
        );

        let full_entry = TaskEntry {
            id: 2,
            project: "heavyweight".into(),
            title: "Otra".into(),
            state: "with_pr".into(),
            description: "Descripción".into(),
            branch: Some("feat/otra".into()),
            worktree: Some("/tmp/wt/otra".into()),
            pr: Some(42),
            pr_url: Some("https://example.invalid/pr/42".into()),
            summary: Some("Listo".into()),
            link: Some("https://example.invalid/issues/2".into()),
            by_agent: true,
            profile: None,
            kind: None,
        };
        let profile_entry = TaskEntry {
            profile: Some("rapido".into()),
            ..full_entry.clone()
        };
        let profile_resp = Response::Task {
            ok: true,
            task: Box::new(profile_entry.clone()),
        };
        let profile_json = serde_json::to_string(&profile_resp).unwrap();
        assert!(profile_json.contains(r#""profile":"rapido""#));
        assert_eq!(
            serde_json::from_str::<Response>(&profile_json).unwrap(),
            profile_resp
        );

        let list_resp = Response::Tasks {
            ok: true,
            tasks: vec![min_entry, full_entry, profile_entry],
        };
        let list_json = serde_json::to_string(&list_resp).unwrap();
        assert_eq!(
            serde_json::from_str::<Response>(&list_json).unwrap(),
            list_resp
        );

        assert_eq!(
            serde_json::from_str::<Response>(r#"{"ok":true}"#).unwrap(),
            Response::Ok {
                ok: true,
                message: None,
            }
        );
        assert_eq!(
            serde_json::from_str::<Response>(r#"{"ok":false,"error":"x"}"#).unwrap(),
            Response::Error {
                ok: false,
                error: "x".into(),
            }
        );
        assert_eq!(
            serde_json::from_str::<Response>(r#"{"ok":true,"pane":4}"#).unwrap(),
            Response::Pane { ok: true, pane: 4 }
        );
        assert_eq!(
            serde_json::from_str::<Response>(
                r#"{"ok":true,"number":12,"url":"https://example.invalid/pr/12"}"#
            )
            .unwrap(),
            Response::Pr {
                ok: true,
                number: 12,
                url: "https://example.invalid/pr/12".into(),
                updated: false,
            }
        );
    }

    #[test]
    fn response_ok_con_y_sin_message() {
        let plain = Response::ok();
        let plain_json = serde_json::to_string(&plain).unwrap();
        assert_eq!(plain_json, r#"{"ok":true}"#);
        assert_eq!(
            serde_json::from_str::<Response>(&plain_json).unwrap(),
            Response::Ok {
                ok: true,
                message: None,
            }
        );

        let with_msg = Response::ok_with("El cambio quedó en revisión");
        let with_msg_json = serde_json::to_string(&with_msg).unwrap();
        assert_eq!(
            with_msg_json,
            r#"{"ok":true,"message":"El cambio quedó en revisión"}"#
        );
        assert_eq!(
            serde_json::from_str::<Response>(&with_msg_json).unwrap(),
            Response::Ok {
                ok: true,
                message: Some("El cambio quedó en revisión".into()),
            }
        );

        assert_eq!(
            serde_json::from_str::<Response>(r#"{"ok":false,"error":"x"}"#).unwrap(),
            Response::Error {
                ok: false,
                error: "x".into(),
            }
        );

        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(untagged)]
        enum LegacyResponse {
            Error { ok: bool, error: String },
            Ok { ok: bool },
        }

        assert_eq!(
            serde_json::from_str::<LegacyResponse>(&with_msg_json).unwrap(),
            LegacyResponse::Ok { ok: true }
        );
    }
}
