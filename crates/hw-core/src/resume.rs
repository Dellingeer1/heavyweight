//! Información para reanudar conversaciones de agentes al abrir Heavyweight.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Lo necesario para reanudar el chat de un agente en un pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeInfo {
    pub agent: String,
    /// Identificador de la conversación
    pub session: String,
    /// carpeta donde corría el agente
    pub cwd: PathBuf,
}

/// Valida un identificador de conversación: de 8 a 128 caracteres ASCII
/// `[A-Za-z0-9_-]`, sin empezar por `-`.
pub fn is_session_id(s: &str) -> bool {
    let b = s.as_bytes();
    (8..=128).contains(&b.len())
        && b[0] != b'-'
        && b.iter()
            .all(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

impl ResumeInfo {
    /// Crea un `ResumeInfo` solo si el agente no está vacío, el id de
    /// conversación es válido y la carpeta es absoluta.
    pub fn new(agent: &str, session: &str, cwd: PathBuf) -> Option<Self> {
        if !agent.is_empty() && is_session_id(session) && cwd.is_absolute() {
            Some(Self {
                agent: agent.to_string(),
                session: session.to_string(),
                cwd,
            })
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_ID: &str = "550e8400-e29b-41d4-a716-446655440000";

    #[test]
    fn valida_id_de_sesion() {
        assert!(is_session_id(VALID_ID));
        assert!(is_session_id("550E8400-E29B-41D4-A716-446655440000"));
        assert!(is_session_id("ses_01a2B3c4D5e6F7g8H9"));
        assert!(is_session_id("12345678"));
        assert!(is_session_id(&"a".repeat(128)));

        let demasiado_largo = "a".repeat(129);
        for malo in [
            "",
            "1234567",
            "-12345678",
            "ses_1234 5678",
            "ses_1234;5678",
            "ses_1234/5678",
            "ses_1234'5678",
            "ses_1234\"5678",
            "ses_1234\n5678",
            "ses_1234567á",
            demasiado_largo.as_str(),
        ] {
            assert!(!is_session_id(malo), "debía rechazar {malo:?}");
        }
    }

    #[test]
    fn construye_resume_info_solo_si_es_valido() {
        let info = ResumeInfo::new("claude", VALID_ID, PathBuf::from("/tmp/proyecto")).unwrap();
        assert_eq!(info.agent, "claude");
        assert_eq!(info.session, VALID_ID);
        assert_eq!(info.cwd, PathBuf::from("/tmp/proyecto"));

        assert!(
            ResumeInfo::new(
                "opencode",
                "ses_01a2B3c4D5e6F7g8H9",
                PathBuf::from("/tmp/proyecto")
            )
            .is_some()
        );
        assert!(ResumeInfo::new("codex", VALID_ID, PathBuf::from("/tmp/proyecto")).is_some());
        assert!(ResumeInfo::new("", VALID_ID, PathBuf::from("/tmp/proyecto")).is_none());
        assert!(ResumeInfo::new("claude", "corto", PathBuf::from("/tmp/proyecto")).is_none());
        assert!(ResumeInfo::new("claude", VALID_ID, PathBuf::from("relativa/carpeta")).is_none());
    }
}
