//! Detección de agentes: por proceso en primer plano y por reglas sobre la
//! pantalla (manifests TOML). Los hooks/autorreportes tienen prioridad y se
//! gestionan en el reactor.

use std::path::Path;

use gt_core::AgentState;
use regex_lite::Regex;
use serde::Deserialize;

use crate::proc;

#[derive(Debug, Deserialize)]
struct RawManifest {
    name: String,
    #[serde(default)]
    process: Vec<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    working: Vec<String>,
    #[serde(default)]
    blocked: Vec<String>,
    #[serde(default = "default_lines")]
    lines: usize,
}

fn default_lines() -> usize {
    25
}

#[derive(Debug)]
pub struct Manifest {
    pub name: String,
    process: Vec<String>,
    args: Vec<String>,
    working: Vec<Regex>,
    blocked: Vec<Regex>,
    pub lines: usize,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        let raw: RawManifest = toml::from_str(text).map_err(|e| e.to_string())?;
        let compile = |v: &[String]| -> Result<Vec<Regex>, String> {
            v.iter()
                .map(|r| Regex::new(r).map_err(|e| format!("regex {r:?}: {e}")))
                .collect()
        };
        Ok(Self {
            working: compile(&raw.working)?,
            blocked: compile(&raw.blocked)?,
            name: raw.name,
            process: raw.process,
            args: raw.args,
            lines: raw.lines.clamp(1, 200),
        })
    }

    /// Estado según el texto de las últimas líneas de la pantalla.
    /// `blocked` es estricto: solo si coincide una regla conocida.
    pub fn classify(&self, screen: &str) -> AgentState {
        if self.blocked.iter().any(|r| r.is_match(screen)) {
            AgentState::Blocked
        } else if self.working.iter().any(|r| r.is_match(screen)) {
            AgentState::Working
        } else {
            AgentState::Idle
        }
    }

    fn matches(&self, exe: &str, args: &[String]) -> bool {
        let base = proc::basename(exe);
        if self.process.iter().any(|p| p == base) {
            return true;
        }
        // argv[0] puede diferir del ejecutable (wrappers, `exec -a`).
        if let Some(a0) = args.first()
            && self.process.iter().any(|p| p == proc::basename(a0))
        {
            return true;
        }
        // Agentes que corren sobre node/bun/python: buscar en los argumentos.
        !self.args.is_empty()
            && args
                .iter()
                .skip(1)
                .take(4)
                .any(|a| self.args.iter().any(|needle| a.contains(needle.as_str())))
    }
}

const BUNDLED: &[&str] = &[
    include_str!("../../../assets/manifests/claude.toml"),
    include_str!("../../../assets/manifests/codex.toml"),
    include_str!("../../../assets/manifests/opencode.toml"),
    include_str!("../../../assets/manifests/gemini.toml"),
    include_str!("../../../assets/manifests/cursor-agent.toml"),
    include_str!("../../../assets/manifests/amp.toml"),
    include_str!("../../../assets/manifests/aider.toml"),
    include_str!("../../../assets/manifests/copilot.toml"),
];

pub struct Registry {
    manifests: Vec<Manifest>,
}

impl Registry {
    /// Carga los manifests incluidos y los del usuario (que tienen prioridad).
    pub fn load(user_dir: &Path) -> Self {
        let mut manifests: Vec<Manifest> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(user_dir) {
            for e in entries.flatten() {
                let path = e.path();
                if path.extension().is_some_and(|x| x == "toml") {
                    match std::fs::read_to_string(&path)
                        .map_err(|e| e.to_string())
                        .and_then(|t| Manifest::parse(&t))
                    {
                        Ok(m) => manifests.push(m),
                        Err(err) => log::warn!("manifest {}: {err}", path.display()),
                    }
                }
            }
        }
        for text in BUNDLED {
            match Manifest::parse(text) {
                Ok(m) if !manifests.iter().any(|u| u.name == m.name) => manifests.push(m),
                Ok(_) => {}
                Err(err) => log::error!("manifest incluido inválido: {err}"),
            }
        }
        Self { manifests }
    }

    pub fn bundled() -> Self {
        Self::load(Path::new("/nonexistent"))
    }

    pub fn by_name(&self, name: &str) -> Option<&Manifest> {
        self.manifests.iter().find(|m| m.name == name)
    }

    /// Identifica el agente del proceso `pid`, si es uno conocido.
    pub fn identify(&self, pid: i32) -> Option<&Manifest> {
        let exe = proc::exe_path(pid)?;
        let base = proc::basename(&exe);
        // Evita la llamada a sysctl en el caso común (shell en primer plano).
        if matches!(
            base,
            "zsh" | "bash" | "fish" | "sh" | "login" | "tmux" | "vim" | "nvim" | "less" | "git"
        ) {
            return None;
        }
        let (args, env) = proc::args_and_env(pid);
        // Pista explícita (como HERDR_AGENT): `GERTERM_AGENT=claude mi-wrapper`.
        if let Some(name) = env.iter().find_map(|e| e.strip_prefix("GERTERM_AGENT="))
            && let Some(m) = self.by_name(name.trim())
        {
            return Some(m);
        }
        self.manifests.iter().find(|m| m.matches(&exe, &args))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name);
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    #[test]
    fn bundled_manifests_compile() {
        let r = Registry::bundled();
        assert!(r.manifests.len() >= 8);
        assert!(r.by_name("claude").is_some());
    }

    #[test]
    fn claude_states() {
        let r = Registry::bundled();
        let m = r.by_name("claude").unwrap();
        assert_eq!(
            m.classify(&fixture("claude_working.txt")),
            AgentState::Working
        );
        assert_eq!(
            m.classify(&fixture("claude_blocked.txt")),
            AgentState::Blocked
        );
        assert_eq!(m.classify(&fixture("claude_idle.txt")), AgentState::Idle);
    }

    #[test]
    fn codex_states() {
        let r = Registry::bundled();
        let m = r.by_name("codex").unwrap();
        assert_eq!(
            m.classify(&fixture("codex_working.txt")),
            AgentState::Working
        );
        assert_eq!(
            m.classify(&fixture("codex_blocked.txt")),
            AgentState::Blocked
        );
        assert_eq!(m.classify(&fixture("codex_idle.txt")), AgentState::Idle);
    }

    #[test]
    fn process_matching() {
        let r = Registry::bundled();
        let m = r.by_name("claude").unwrap();
        assert!(m.matches("/Users/x/.local/bin/claude", &["claude".into()]));
        assert!(m.matches(
            "/opt/homebrew/bin/node",
            &[
                "node".into(),
                "/opt/homebrew/lib/node_modules/@anthropic-ai/claude-code/cli.js".into()
            ]
        ));
        assert!(!m.matches("/bin/zsh", &["-zsh".into()]));
    }
}
