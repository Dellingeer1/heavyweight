//! Detección de agentes: por proceso en primer plano y por reglas sobre la
//! pantalla (manifests TOML). Los hooks/autorreportes tienen prioridad y se
//! gestionan en el reactor.

use std::path::Path;

use hw_core::AgentState;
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
        let a0_base = args.first().map(|a| proc::basename(a));
        if let Some(a0) = a0_base
            && self.process.iter().any(|p| p == a0)
        {
            return true;
        }
        let wrapper = is_wrapper_exe(base) || a0_base.is_some_and(is_wrapper_exe);
        // Saltar flags (`--max-old-space-size=...`, `-e`, etc.) y asignaciones `VAR=val`
        // (como en `env FOO=1 claude`) para encontrar el script o binario real.
        let non_flags = args
            .iter()
            .skip(1)
            .filter(|a| !a.starts_with('-') && !is_env_assignment(a))
            .take(8);
        for a in non_flags {
            if wrapper && self.process.iter().any(|p| p == proc::basename(a)) {
                return true;
            }
            if !self.args.is_empty() && self.args.iter().any(|needle| a.contains(needle.as_str())) {
                return true;
            }
        }
        false
    }
}

fn is_env_assignment(arg: &str) -> bool {
    let Some((k, _)) = arg.split_once('=') else {
        return false;
    };
    !k.is_empty() && !k.contains('/') && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn is_wrapper_exe(base: &str) -> bool {
    matches!(
        base,
        "node"
            | "bun"
            | "deno"
            | "python"
            | "python3"
            | "ruby"
            | "perl"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "env"
            | "npx"
            | "npm"
            | "pnpm"
            | "pnpx"
            | "yarn"
            | "bunx"
            | "tsx"
            | "uv"
            | "uvx"
            | "mise"
            | "asdf"
            | "direnv"
            | "caffeinate"
            | "time"
            | "nice"
            | "nohup"
            | "timeout"
            | "script"
            | "rlwrap"
    ) || base.starts_with("python3.")
}

const BUNDLED: &[&str] = &[
    include_str!("../../../assets/manifests/claude.toml"),
    include_str!("../../../assets/manifests/antigravity.toml"),
    include_str!("../../../assets/manifests/codex.toml"),
    include_str!("../../../assets/manifests/opencode.toml"),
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

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.manifests.iter().map(|m| m.name.as_str())
    }

    /// Identifica el agente del proceso `pid`, si es uno conocido.
    pub fn identify(&self, pid: i32) -> Option<&Manifest> {
        let exe = proc::exe_path(pid)?;
        self.identify_with_exe(pid, &exe)
    }

    /// Igual que [`Self::identify`], reutilizando `exe` ya consultado.
    pub fn identify_with_exe(&self, pid: i32, exe: &str) -> Option<&Manifest> {
        if exe.is_empty() {
            return None;
        }
        let base = proc::basename(exe);
        // Evita la llamada a sysctl en procesos comunes que nunca son agentes.
        if matches!(base, "login" | "tmux" | "vim" | "nvim" | "less" | "git") {
            return None;
        }
        let (args, env) = proc::args_and_env(pid);
        // Pista explícita (como HERDR_AGENT): `HEAVYWEIGHT_AGENT=claude
        // mi-wrapper` (o `VORD_AGENT`).
        if let Some(name) = hw_core::env::lookup_in("AGENT", &env)
            && let Some(m) = self.by_name(name.trim())
        {
            return Some(m);
        }
        self.manifests.iter().find(|m| m.matches(exe, &args))
    }

    /// Identifica un agente en el grupo de procesos en primer plano: primero
    /// revisa el líder (`pgid`) y, si es un wrapper o ya salió, busca en los
    /// demás miembros del grupo (`pgrp`). Devuelve `(manifest, pid_detectado)`.
    pub fn identify_group(
        &self,
        pgid: i32,
        shell_pid: i32,
        exe: &str,
        pgrp: &[i32],
    ) -> Option<(&Manifest, i32)> {
        // Caso común: shell interactivo en primer plano sin exec de agente.
        if pgid == shell_pid && matches!(proc::basename(exe), "zsh" | "bash" | "fish" | "sh") {
            return None;
        }
        if let Some(m) = self.identify_with_exe(pgid, exe) {
            return Some((m, pgid));
        }
        if pgid == shell_pid {
            return None;
        }
        for &pid in pgrp {
            if pid == pgid || pid == shell_pid {
                continue;
            }
            if let Some(m) = self.identify(pid) {
                return Some((m, pid));
            }
        }
        None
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
        assert!(r.by_name("antigravity").is_some());
        assert!(r.by_name("gemini").is_none());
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
    fn claude_pantalla_confianza_y_pie_confirmacion() {
        let r = Registry::bundled();
        let m = r.by_name("claude").unwrap();
        assert_eq!(
            m.classify(&fixture("claude_trust.txt")),
            AgentState::Blocked
        );
        assert_eq!(
            m.classify(" enter to confirm · esc to cancel"),
            AgentState::Blocked
        );
        assert_eq!(
            m.classify("El diálogo dice: enter to confirm · esc to cancel"),
            AgentState::Idle
        );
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
        let claude = r.by_name("claude").unwrap();
        assert!(claude.matches("/Users/x/.local/bin/claude", &["claude".into()]));
        assert!(claude.matches(
            "/opt/homebrew/bin/node",
            &[
                "node".into(),
                "--max-old-space-size=8192".into(),
                "--no-warnings".into(),
                "/opt/homebrew/bin/claude".into(),
            ]
        ));
        assert!(claude.matches(
            "/usr/bin/env",
            &["env".into(), "FOO=1".into(), "claude".into()]
        ));
        assert!(!claude.matches("/bin/zsh", &["-zsh".into()]));
        assert!(!claude.matches("/bin/cat", &["cat".into(), "claude".into()]));

        let agy = r.by_name("antigravity").unwrap();
        assert!(agy.matches("/Users/x/.local/bin/agy", &["agy".into()]));
        assert!(agy.matches(
            "/usr/bin/caffeinate",
            &[
                "caffeinate".into(),
                "-i".into(),
                "/Users/x/.local/bin/agy".into()
            ]
        ));
        assert!(!agy.matches("/bin/zsh", &["-zsh".into()]));
    }
}
