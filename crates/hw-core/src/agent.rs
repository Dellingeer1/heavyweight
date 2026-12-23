use serde::{Deserialize, Serialize};

/// Estado de un agente dentro de un pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    /// Procesando una tarea.
    Working,
    /// Esperando una respuesta del usuario (permiso, pregunta).
    Blocked,
    /// Listo para un nuevo prompt.
    Idle,
}

impl AgentState {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "working" | "busy" | "running" => Some(Self::Working),
            "blocked" | "waiting" | "permission" | "attention" => Some(Self::Blocked),
            "idle" | "done" | "ready" | "stopped" => Some(Self::Idle),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Blocked => "blocked",
            Self::Idle => "idle",
        }
    }

    /// Prioridad para agregar el estado de varios agentes (mayor = más urgente).
    pub fn priority(self) -> u8 {
        match self {
            Self::Blocked => 3,
            Self::Working => 2,
            Self::Idle => 1,
        }
    }
}

/// Estado agregado que muestra la UI (incluye "terminó y no lo viste").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Working,
    Blocked,
    Idle,
    DoneUnseen,
}

impl AgentStatus {
    pub fn priority(self) -> u8 {
        match self {
            Self::Blocked => 4,
            Self::DoneUnseen => 3,
            Self::Working => 2,
            Self::Idle => 1,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Blocked => "blocked",
            Self::Idle => "idle",
            Self::DoneUnseen => "listo",
        }
    }

    pub fn needs_attention(self) -> bool {
        matches!(self, Self::Blocked | Self::DoneUnseen)
    }
}

/// Nombre legible de un agente conocido.
pub fn display_name(kind: &str) -> String {
    match kind {
        "claude" => "Claude".into(),
        "codex" => "Codex".into(),
        "opencode" => "OpenCode".into(),
        "pi" => "Pi".into(),
        "antigravity" | "agy" => "Antigravity".into(),
        "cursor-agent" | "cursor" => "Cursor".into(),
        "amp" => "Amp".into(),
        "aider" => "Aider".into(),
        "copilot" => "Copilot".into(),
        other => {
            let mut c = other.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_states() {
        assert_eq!(AgentState::parse("Working"), Some(AgentState::Working));
        assert_eq!(AgentState::parse("permission"), Some(AgentState::Blocked));
        assert_eq!(AgentState::parse("done"), Some(AgentState::Idle));
        assert_eq!(AgentState::parse("x"), None);
    }

    #[test]
    fn names() {
        assert_eq!(display_name("claude"), "Claude");
        assert_eq!(display_name("pi"), "Pi");
        assert_eq!(display_name("foo"), "Foo");
    }
}
