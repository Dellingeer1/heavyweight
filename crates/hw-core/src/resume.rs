//! Información para reanudar conversaciones de agentes al abrir Heavyweight.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Lo necesario para reanudar el chat de un agente en un pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeInfo {
    /// por ahora solo "claude"
    pub agent: String,
    /// UUID de la conversación
    pub session: String,
    /// carpeta donde corría el agente
    pub cwd: PathBuf,
}

/// Valida un UUID con forma `8-4-4-4-12`: 36 caracteres ASCII con `-` en las
/// posiciones 8, 13, 18 y 23 y dígitos hexadecimales en el resto.
pub fn is_session_id(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 36 {
        return false;
    }
    b.iter().enumerate().all(|(i, &c)| match i {
        8 | 13 | 18 | 23 => c == b'-',
        _ => c.is_ascii_hexdigit(),
    })
}

impl ResumeInfo {
    /// Crea un `ResumeInfo` solo si el agente está soportado (`"claude"`), el
    /// id de conversación es un UUID válido y la carpeta es absoluta.
    pub fn new(agent: &str, session: &str, cwd: PathBuf) -> Option<Self> {
        if agent == "claude" && is_session_id(session) && cwd.is_absolute() {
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

/// Arma el comando para reanudar el chat descrito por `info`.
pub fn command(
    info: &ResumeInfo,
    instructions: Option<&str>,
    allowed_tools: &[&str],
) -> Option<String> {
    if info.agent != "claude" || !is_session_id(&info.session) {
        return None;
    }
    let mut cmd = format!("claude --resume {}", info.session);
    if let Some(inst) = instructions
        && !inst.trim().is_empty()
    {
        crate::git::push_allowed_tools(&mut cmd, allowed_tools);
        cmd.push_str(" --append-system-prompt ");
        cmd.push_str(&crate::git::shell_quote(inst));
    }
    Some(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_ID: &str = "550e8400-e29b-41d4-a716-446655440000";

    #[test]
    fn valida_uuid_de_sesion() {
        assert!(is_session_id(VALID_ID));
        assert!(is_session_id("550E8400-E29B-41D4-A716-446655440000"));
        assert!(is_session_id("aAbBcCdD-0123-4567-89ef-0123456789AB"));

        for malo in [
            "",
            "550e8400-e29b-41d4-a716-44665544000",   // 35 chars
            "550e8400-e29b-41d4-a716-4466554400000", // 37 chars
            "550e8400e29b-41d4-a716-446655440000",   // sin guion en 8
            "550e8400_e29b_41d4_a716_446655440000",  // guiones bajos
            "550e8400-e29b-41d4-a716-44665544000g",  // no hex
            "550e8400-e29b-41d4-a716-44665544000;",  // inyección
            "550e8400-e29b-41d4-a716-446655440000; echo x",
            "550e8400-e29b-41d4-a716-44665544000á", // no ASCII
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

        assert!(ResumeInfo::new("codex", VALID_ID, PathBuf::from("/tmp/proyecto")).is_none());
        assert!(ResumeInfo::new("claude", "no-es-uuid", PathBuf::from("/tmp/proyecto")).is_none());
        assert!(ResumeInfo::new("claude", VALID_ID, PathBuf::from("relativa/carpeta")).is_none());
    }

    #[test]
    fn arma_comando_de_reanudacion() {
        let info = ResumeInfo::new("claude", VALID_ID, PathBuf::from("/tmp/proyecto")).unwrap();
        assert_eq!(
            command(&info, None, &[]).as_deref(),
            Some("claude --resume 550e8400-e29b-41d4-a716-446655440000")
        );
        assert_eq!(
            command(&info, Some(""), &[]).as_deref(),
            Some("claude --resume 550e8400-e29b-41d4-a716-446655440000")
        );
        assert_eq!(
            command(&info, Some("Usa 'hw task done'\nal terminar"), &[]).as_deref(),
            Some(
                "claude --resume 550e8400-e29b-41d4-a716-446655440000 --append-system-prompt 'Usa '\\''hw task done'\\''\nal terminar'"
            )
        );
        assert_eq!(
            command(&info, Some("Regla"), &["Bash(hw task pr:*)"]).as_deref(),
            Some(
                "claude --resume 550e8400-e29b-41d4-a716-446655440000 --allowedTools 'Bash(hw task pr:*)' --append-system-prompt 'Regla'"
            )
        );
        assert_eq!(
            command(&info, None, &["Bash(hw task pr:*)"]).as_deref(),
            Some("claude --resume 550e8400-e29b-41d4-a716-446655440000")
        );

        let otro_agente = ResumeInfo {
            agent: "agy".into(),
            session: VALID_ID.into(),
            cwd: PathBuf::from("/tmp/proyecto"),
        };
        assert_eq!(command(&otro_agente, None, &[]), None);
        assert_eq!(command(&otro_agente, Some("Regla"), &[]), None);

        let id_invalido = ResumeInfo {
            agent: "claude".into(),
            session: "abc; rm -rf /".into(),
            cwd: PathBuf::from("/tmp/proyecto"),
        };
        assert_eq!(command(&id_invalido, None, &[]), None);
        assert_eq!(command(&id_invalido, Some("Regla"), &[]), None);
    }
}
