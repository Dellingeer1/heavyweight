//! Detección de agentes: por proceso en primer plano y por reglas sobre la
//! pantalla (manifests TOML). Los hooks/autorreportes tienen prioridad y se
//! gestionan en el reactor.

use std::path::Path;

use hw_core::{AgentState, LaunchSpec, LaunchSpecs};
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
    #[serde(default)]
    prompts: Vec<String>,
    #[serde(default)]
    interrupted: Vec<String>,
    #[serde(default = "default_lines")]
    lines: usize,
    #[serde(default)]
    launch: Option<LaunchSpec>,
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
    prompts: Vec<Regex>,
    interrupted: Vec<Regex>,
    pub lines: usize,
    pub launch: Option<LaunchSpec>,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        let raw: RawManifest = toml::from_str(text).map_err(|e| e.to_string())?;
        if let Some(launch) = &raw.launch {
            launch.validate()?;
        }
        let compile = |v: &[String]| -> Result<Vec<Regex>, String> {
            v.iter()
                .map(|r| Regex::new(r).map_err(|e| format!("regex {r:?}: {e}")))
                .collect()
        };
        Ok(Self {
            working: compile(&raw.working)?,
            blocked: compile(&raw.blocked)?,
            prompts: compile(&raw.prompts)?,
            interrupted: compile(&raw.interrupted)?,
            name: raw.name,
            process: raw.process,
            args: raw.args,
            lines: raw.lines.clamp(1, 200),
            launch: raw.launch,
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

    pub fn has_prompts(&self) -> bool {
        !self.prompts.is_empty()
    }

    pub fn shows_prompt(&self, screen: &str) -> bool {
        self.prompts.iter().any(|r| r.is_match(screen))
    }

    pub fn has_interrupted(&self) -> bool {
        !self.interrupted.is_empty()
    }

    pub fn was_interrupted(&self, screen: &str) -> bool {
        self.interrupted.iter().any(|r| r.is_match(screen))
            && !self.working.iter().any(|r| r.is_match(screen))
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
    include_str!("../../../assets/manifests/pi.toml"),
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
                Ok(m) => {
                    if let Some(user) = manifests.iter_mut().find(|u| u.name == m.name) {
                        if user.launch.is_none() {
                            user.launch = m.launch;
                        }
                    } else {
                        manifests.push(m);
                    }
                }
                Err(err) => log::error!("manifest incluido inválido: {err}"),
            }
        }
        Self { manifests }
    }

    pub fn bundled() -> Self {
        Self::load(Path::new("/nonexistent"))
    }

    pub fn launch_specs(&self) -> LaunchSpecs {
        self.manifests
            .iter()
            .filter_map(|m| Some((m.name.clone(), m.launch.clone()?)))
            .collect()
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
        assert!(r.manifests.len() >= 9);
        assert!(r.by_name("claude").is_some());
        assert!(r.by_name("antigravity").is_some());
        assert!(r.by_name("pi").is_some());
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
        assert_eq!(
            m.classify("Do you trust this folder?\n› 1. Yes, continue"),
            AgentState::Blocked
        );
        assert_eq!(
            m.classify("Hooks need review before continuing"),
            AgentState::Blocked
        );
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

        let pi = r.by_name("pi").unwrap();
        assert!(pi.matches("pi", &["pi".into()]));
        assert!(pi.matches("/opt/homebrew/bin/pi", &["/opt/homebrew/bin/pi".into()]));
        assert!(pi.matches(
            "/opt/homebrew/bin/node",
            &["node".into(), "/x/pi-coding-agent/dist/cli.js".into()]
        ));
        assert!(!pi.matches(
            "/usr/bin/python3",
            &["python3".into(), "/ruta/pi_calculo.py".into()]
        ));
        assert!(!pi.matches("/usr/bin/vim", &["vim".into(), "pi".into()]));
    }

    struct CarpetaTemporal(std::path::PathBuf);

    impl CarpetaTemporal {
        fn nueva(etiqueta: &str) -> Self {
            let ruta = std::env::temp_dir()
                .join(format!("hw-term-agents-{}-{etiqueta}", std::process::id()));
            let _ = std::fs::remove_dir_all(&ruta);
            std::fs::create_dir_all(&ruta).unwrap();
            Self(ruta)
        }

        fn escribir(&self, nombre: &str, contenido: &str) {
            std::fs::write(self.0.join(nombre), contenido).unwrap();
        }
    }

    impl Drop for CarpetaTemporal {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn launch_specs_incluidos_contiene_antigravity_claude_codex_opencode_y_pi() {
        let specs = Registry::bundled().launch_specs();
        let claves: Vec<&str> = specs.keys().map(String::as_str).collect();
        assert_eq!(
            claves,
            vec!["antigravity", "claude", "codex", "opencode", "pi"]
        );
    }

    #[test]
    fn launch_de_antigravity_arma_comandos_completos() {
        let specs = Registry::bundled().launch_specs();
        let agy = specs.get("antigravity").unwrap();
        let nota = agy.note.as_str();

        assert_eq!(
            agy.efforts,
            vec!["none", "low", "medium", "high", "xhigh", "max"]
        );
        let permisos = agy.permissions.as_ref().unwrap();
        assert_eq!(permisos.file, "~/.gemini/antigravity-cli/settings.json");
        assert!(
            !permisos
                .allow
                .iter()
                .any(|regla| regla.contains("hw task new"))
        );

        assert_eq!(
            agy.start_command(&hw_core::LaunchArgs {
                model: "gemini-3-pro",
                effort: "high",
                instructions: Some("Regla"),
                allow_task_commands: true,
                permissions: Some("/tmp/agy-perms.json"),
                prompt: Some("Arreglar bug"),
                hw: "/Applications/Heavyweight.app/Contents/MacOS/heavyweight",
                ..hw_core::LaunchArgs::default()
            }),
            format!(
                "agy --settings /tmp/agy-perms.json --model gemini-3-pro --effort high -i 'Regla\n\n{nota}\n\nArreglar bug'"
            )
        );
        assert_eq!(
            agy.start_command(&hw_core::LaunchArgs {
                model: "gemini-3-pro",
                effort: "high",
                instructions: Some("Regla"),
                allow_task_commands: true,
                permissions: None,
                prompt: Some("Arreglar bug"),
                ..hw_core::LaunchArgs::default()
            }),
            format!("agy --model gemini-3-pro --effort high -i 'Regla\n\n{nota}\n\nArreglar bug'")
        );
        assert_eq!(
            agy.start_command(&hw_core::LaunchArgs {
                model: "gemini-3-pro",
                effort: "medium",
                instructions: Some("Regla"),
                allow_task_commands: true,
                permissions: Some("/tmp/agy-perms.json"),
                prompt: None,
                ..hw_core::LaunchArgs::default()
            }),
            "agy --settings /tmp/agy-perms.json --model gemini-3-pro --effort medium"
        );
        assert_eq!(
            agy.resume_command(
                "550e8400-e29b-41d4-a716-446655440000",
                &hw_core::LaunchArgs {
                    model: "gemini-3-pro",
                    effort: "xhigh",
                    instructions: Some("Regla"),
                    allow_task_commands: true,
                    permissions: Some("/tmp/agy-perms.json"),
                    ..hw_core::LaunchArgs::default()
                },
            )
            .as_deref(),
            Some(
                "agy --conversation 550e8400-e29b-41d4-a716-446655440000 --settings /tmp/agy-perms.json --model gemini-3-pro --effort xhigh"
            )
        );
    }

    #[test]
    fn launch_de_claude_arma_comandos_y_no_permite_task_new() {
        let specs = Registry::bundled().launch_specs();
        let claude = specs.get("claude").unwrap();

        assert_eq!(
            claude.efforts,
            vec!["low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            claude.start_command(&hw_core::LaunchArgs {
                extra: "--model opus",
                instructions: Some("Regla"),
                allow_task_commands: true,
                prompt: Some("Arreglar bug"),
                ..hw_core::LaunchArgs::default()
            }),
            "claude --allowedTools 'Bash(hw task pr:*)' 'Bash(hw task done:*)' 'Bash(hw task list:*)' 'Bash(hw task show:*)' 'Bash(hw task wait:*)' --append-system-prompt 'Regla' --model opus 'Arreglar bug'"
        );
        assert_eq!(
            claude.start_command(&hw_core::LaunchArgs {
                model: "opus",
                effort: "xhigh",
                instructions: Some("Regla"),
                allow_task_commands: true,
                prompt: Some("Arreglar bug"),
                hw: "/Applications/Heavyweight.app/Contents/MacOS/heavyweight",
                ..hw_core::LaunchArgs::default()
            }),
            "claude --allowedTools 'Bash(hw task pr:*)' 'Bash(hw task done:*)' 'Bash(hw task list:*)' 'Bash(hw task show:*)' 'Bash(hw task wait:*)' --append-system-prompt 'Regla' --model opus --effort xhigh 'Arreglar bug'"
        );
        assert_eq!(
            claude
                .resume_command(
                    "550e8400-e29b-41d4-a716-446655440000",
                    &hw_core::LaunchArgs {
                        instructions: Some("Regla"),
                        allow_task_commands: true,
                        ..hw_core::LaunchArgs::default()
                    },
                )
                .as_deref(),
            Some(
                "claude --resume 550e8400-e29b-41d4-a716-446655440000 --allowedTools 'Bash(hw task pr:*)' 'Bash(hw task done:*)' 'Bash(hw task list:*)' 'Bash(hw task show:*)' 'Bash(hw task wait:*)' --append-system-prompt 'Regla'"
            )
        );
        assert!(
            !claude
                .allow
                .iter()
                .any(|regla| regla.contains("hw task new"))
        );
    }

    #[test]
    fn launch_de_codex_arma_comandos_completos() {
        let specs = Registry::bundled().launch_specs();
        let codex = specs.get("codex").unwrap();
        let hw = "/Applications/Heavyweight.app/Contents/MacOS/heavyweight";

        assert_eq!(
            codex.efforts,
            vec!["minimal", "low", "medium", "high", "xhigh"]
        );
        assert_eq!(
            codex.start_command(&hw_core::LaunchArgs {
                model: "gpt-5.4",
                effort: "high",
                instructions: Some("Regla"),
                allow_task_commands: true,
                prompt: Some("Arreglar bug"),
                hw,
                ..hw_core::LaunchArgs::default()
            }),
            "codex --no-daemon -c 'hooks.SessionStart=[{hooks=[{type=\"command\",command=\"/Applications/Heavyweight.app/Contents/MacOS/heavyweight hook start --agent codex\"}]}]' -c 'hooks.UserPromptSubmit=[{hooks=[{type=\"command\",command=\"/Applications/Heavyweight.app/Contents/MacOS/heavyweight hook prompt --agent codex\"}]}]' -c 'hooks.Stop=[{hooks=[{type=\"command\",command=\"/Applications/Heavyweight.app/Contents/MacOS/heavyweight hook stop --agent codex\"}]}]' -c 'developer_instructions=Regla\n\nLos comandos hw task hablan con Heavyweight por un socket que tu sandbox bloquea: ejecútalos pidiendo permiso para correr fuera del sandbox, cada uno en su propia llamada.' --model gpt-5.4 -c 'model_reasoning_effort=high' 'Arreglar bug'"
        );
        assert_eq!(
            codex
                .resume_command(
                    "550e8400-e29b-41d4-a716-446655440000",
                    &hw_core::LaunchArgs {
                        model: "gpt-5.4",
                        effort: "xhigh",
                        instructions: Some("Regla"),
                        allow_task_commands: true,
                        hw,
                        ..hw_core::LaunchArgs::default()
                    },
                )
                .as_deref(),
            Some(
                "codex resume 550e8400-e29b-41d4-a716-446655440000 --no-daemon -c 'hooks.SessionStart=[{hooks=[{type=\"command\",command=\"/Applications/Heavyweight.app/Contents/MacOS/heavyweight hook start --agent codex\"}]}]' -c 'hooks.UserPromptSubmit=[{hooks=[{type=\"command\",command=\"/Applications/Heavyweight.app/Contents/MacOS/heavyweight hook prompt --agent codex\"}]}]' -c 'hooks.Stop=[{hooks=[{type=\"command\",command=\"/Applications/Heavyweight.app/Contents/MacOS/heavyweight hook stop --agent codex\"}]}]' -c 'developer_instructions=Regla\n\nLos comandos hw task hablan con Heavyweight por un socket que tu sandbox bloquea: ejecútalos pidiendo permiso para correr fuera del sandbox, cada uno en su propia llamada.' --model gpt-5.4 -c 'model_reasoning_effort=xhigh'"
            )
        );
        assert_eq!(
            codex.start_command(&hw_core::LaunchArgs::default()),
            "codex --no-daemon -c 'hooks.SessionStart=[{hooks=[{type=\"command\",command=\"hw hook start --agent codex\"}]}]' -c 'hooks.UserPromptSubmit=[{hooks=[{type=\"command\",command=\"hw hook prompt --agent codex\"}]}]' -c 'hooks.Stop=[{hooks=[{type=\"command\",command=\"hw hook stop --agent codex\"}]}]'"
        );
    }

    #[test]
    fn launch_de_opencode_arma_comandos_completos() {
        let specs = Registry::bundled().launch_specs();
        let opencode = specs.get("opencode").unwrap();
        let hw = "/Applications/Heavyweight.app/Contents/MacOS/heavyweight";
        let plugin = "/tmp/integrations/opencode.js";
        let session = "ses_01a2B3c4D5e6F7g8H9";

        assert_eq!(
            opencode.start_command(&hw_core::LaunchArgs {
                model: "anthropic/claude-sonnet-4-5",
                instructions: Some("Regla"),
                integration: Some(plugin),
                prompt: Some("Arreglar bug"),
                hw,
                ..hw_core::LaunchArgs::default()
            }),
            "env HEAVYWEIGHT_BIN='/Applications/Heavyweight.app/Contents/MacOS/heavyweight' HEAVYWEIGHT_INSTRUCTIONS='Regla' OPENCODE_CONFIG_CONTENT='{\"plugin\":[\"file:///tmp/integrations/opencode.js\"]}' opencode --model anthropic/claude-sonnet-4-5 --prompt 'Arreglar bug'"
        );

        assert_eq!(
            opencode.start_command(&hw_core::LaunchArgs {
                model: "anthropic/claude-sonnet-4-5",
                instructions: None,
                integration: Some(plugin),
                prompt: Some("Arreglar bug"),
                hw,
                ..hw_core::LaunchArgs::default()
            }),
            "env HEAVYWEIGHT_BIN='/Applications/Heavyweight.app/Contents/MacOS/heavyweight' OPENCODE_CONFIG_CONTENT='{\"plugin\":[\"file:///tmp/integrations/opencode.js\"]}' opencode --model anthropic/claude-sonnet-4-5 --prompt 'Arreglar bug'"
        );

        assert_eq!(
            opencode.start_command(&hw_core::LaunchArgs {
                instructions: Some("Regla"),
                integration: None,
                prompt: Some("Arreglar bug"),
                hw,
                ..hw_core::LaunchArgs::default()
            }),
            "env HEAVYWEIGHT_BIN='/Applications/Heavyweight.app/Contents/MacOS/heavyweight' HEAVYWEIGHT_INSTRUCTIONS='Regla' opencode --prompt 'Arreglar bug'"
        );

        assert_eq!(
            opencode.start_command(&hw_core::LaunchArgs {
                prompt: Some("Arreglar bug"),
                ..hw_core::LaunchArgs::default()
            }),
            "opencode --prompt 'Arreglar bug'"
        );

        assert_eq!(
            opencode
                .resume_command(
                    session,
                    &hw_core::LaunchArgs {
                        model: "anthropic/claude-sonnet-4-5",
                        instructions: Some("Regla"),
                        integration: Some(plugin),
                        hw,
                        ..hw_core::LaunchArgs::default()
                    },
                )
                .as_deref(),
            Some(
                "env HEAVYWEIGHT_BIN='/Applications/Heavyweight.app/Contents/MacOS/heavyweight' HEAVYWEIGHT_INSTRUCTIONS='Regla' OPENCODE_CONFIG_CONTENT='{\"plugin\":[\"file:///tmp/integrations/opencode.js\"]}' opencode --session ses_01a2B3c4D5e6F7g8H9 --model anthropic/claude-sonnet-4-5"
            )
        );

        assert_eq!(
            opencode
                .resume_command(
                    session,
                    &hw_core::LaunchArgs {
                        instructions: None,
                        integration: None,
                        hw,
                        ..hw_core::LaunchArgs::default()
                    },
                )
                .as_deref(),
            Some(
                "env HEAVYWEIGHT_BIN='/Applications/Heavyweight.app/Contents/MacOS/heavyweight' opencode --session ses_01a2B3c4D5e6F7g8H9"
            )
        );

        assert_eq!(
            opencode.start_command(&hw_core::LaunchArgs {
                instructions: Some("Usa {hw} y {integration}"),
                integration: Some(plugin),
                prompt: Some("Mantener {hw} y {integration}"),
                hw,
                ..hw_core::LaunchArgs::default()
            }),
            "env HEAVYWEIGHT_BIN='/Applications/Heavyweight.app/Contents/MacOS/heavyweight' HEAVYWEIGHT_INSTRUCTIONS='Usa {hw} y {integration}' OPENCODE_CONFIG_CONTENT='{\"plugin\":[\"file:///tmp/integrations/opencode.js\"]}' opencode --prompt 'Mantener {hw} y {integration}'"
        );
    }

    #[test]
    fn launch_de_pi_arma_comandos_completos_y_expone_aviso() {
        let specs = Registry::bundled().launch_specs();
        let pi = specs.get("pi").unwrap();
        let hw = "/Applications/Heavyweight.app/Contents/MacOS/heavyweight";
        let extension = "/tmp/integrations/pi.ts";
        let session = "550e8400-e29b-41d4-a716-446655440000";

        assert_eq!(
            pi.efforts,
            vec!["off", "minimal", "low", "medium", "high", "xhigh", "max"]
        );
        assert_eq!(
            hw_core::agent_warning(&specs, "pi"),
            Some("Pi no pide permiso para ejecutar comandos ni editar archivos")
        );
        assert_eq!(hw_core::agent_warning(&specs, "claude"), None);
        assert_eq!(hw_core::agent_warning(&specs, "desconocido"), None);

        assert_eq!(
            pi.start_command(&hw_core::LaunchArgs {
                model: "anthropic/claude-sonnet-4-5",
                effort: "high",
                instructions: Some("Regla"),
                integration: Some(extension),
                prompt: Some("Arreglar bug"),
                hw,
                ..hw_core::LaunchArgs::default()
            }),
            "env HEAVYWEIGHT_BIN='/Applications/Heavyweight.app/Contents/MacOS/heavyweight' pi -e /tmp/integrations/pi.ts --append-system-prompt 'Regla' --model anthropic/claude-sonnet-4-5 --thinking high 'Arreglar bug'"
        );

        assert_eq!(
            pi.start_command(&hw_core::LaunchArgs {
                model: "anthropic/claude-sonnet-4-5",
                effort: "high",
                instructions: Some("Regla"),
                integration: None,
                prompt: Some("Arreglar bug"),
                hw,
                ..hw_core::LaunchArgs::default()
            }),
            "env HEAVYWEIGHT_BIN='/Applications/Heavyweight.app/Contents/MacOS/heavyweight' pi --append-system-prompt 'Regla' --model anthropic/claude-sonnet-4-5 --thinking high 'Arreglar bug'"
        );

        assert_eq!(
            pi.resume_command(
                session,
                &hw_core::LaunchArgs {
                    model: "anthropic/claude-sonnet-4-5",
                    effort: "xhigh",
                    instructions: Some("Regla"),
                    integration: Some(extension),
                    hw,
                    ..hw_core::LaunchArgs::default()
                },
            )
            .as_deref(),
            Some(
                "env HEAVYWEIGHT_BIN='/Applications/Heavyweight.app/Contents/MacOS/heavyweight' pi --session 550e8400-e29b-41d4-a716-446655440000 -e /tmp/integrations/pi.ts --append-system-prompt 'Regla' --model anthropic/claude-sonnet-4-5 --thinking xhigh"
            )
        );

        assert_eq!(
            pi.resume_command(
                session,
                &hw_core::LaunchArgs {
                    model: "anthropic/claude-sonnet-4-5",
                    effort: "low",
                    instructions: None,
                    integration: None,
                    hw,
                    ..hw_core::LaunchArgs::default()
                },
            )
            .as_deref(),
            Some(
                "env HEAVYWEIGHT_BIN='/Applications/Heavyweight.app/Contents/MacOS/heavyweight' pi --session 550e8400-e29b-41d4-a716-446655440000 --model anthropic/claude-sonnet-4-5 --thinking low"
            )
        );
    }

    #[test]
    fn load_hereda_launch_incluido_y_conserva_process_del_usuario() {
        let dir = CarpetaTemporal::nueva("hereda");
        dir.escribir(
            "claude.toml",
            r#"
name = "claude"
process = ["mi-claude"]
"#,
        );

        let reg = Registry::load(&dir.0);
        let incluido = Registry::bundled();
        let claude = reg.by_name("claude").unwrap();
        assert_eq!(claude.process, vec!["mi-claude"]);
        assert_eq!(claude.launch, incluido.by_name("claude").unwrap().launch);
        assert_eq!(
            reg.launch_specs().get("claude"),
            incluido.launch_specs().get("claude")
        );
    }

    #[test]
    fn load_respeta_launch_propio_agrega_nuevo_y_descarta_invalido() {
        let dir = CarpetaTemporal::nueva("propios-e-invalido");
        dir.escribir(
            "claude.toml",
            r#"
name = "claude"
process = ["mi-claude"]

[launch]
command = "mi-claude"
prompt = ["-p", "{prompt}"]
"#,
        );
        dir.escribir(
            "propio.toml",
            r#"
name = "propio"
process = ["propio"]

[launch]
command = "propio"
prompt = ["{prompt}"]
"#,
        );
        dir.escribir(
            "invalido.toml",
            r#"
name = "invalido"
process = ["invalido"]

[launch]
command = "invalido"
prompt = ["--sin-marcador"]
"#,
        );

        let reg = Registry::load(&dir.0);
        let specs = reg.launch_specs();

        let claude = specs.get("claude").unwrap();
        assert_eq!(claude.command, "mi-claude");
        assert_eq!(claude.prompt, vec!["-p", "{prompt}"]);

        let propio = specs.get("propio").unwrap();
        assert_eq!(propio.command, "propio");
        assert_eq!(propio.prompt, vec!["{prompt}"]);

        assert!(reg.by_name("invalido").is_none());
        assert!(!specs.contains_key("invalido"));
    }

    #[test]
    fn antigravity_shows_prompt_detecta_cuadro_de_permiso() {
        let reg = Registry::bundled();
        let agy = reg.by_name("antigravity").unwrap();
        let claude = reg.by_name("claude").unwrap();

        let pantalla_permiso = "\
    Requesting permission for:
       hw task list --json; touch marca-cadena

    Run this command?
    > 1. Yes, run command
      2. Yes, and always allow in this conversation for commands that start with 'touch'
      4. No, cancel
";
        assert!(agy.has_prompts());
        assert!(agy.shows_prompt(pantalla_permiso));
        assert!(!agy.shows_prompt(
            "El agente escribió sobre Requesting permission for: pero no muestra opciones.\n"
        ));
        assert!(!claude.has_prompts());
        assert!(!claude.shows_prompt(pantalla_permiso));
    }

    #[test]
    fn antigravity_was_interrupted_detecta_interrupcion_sin_falsos_positivos() {
        let reg = Registry::bundled();
        let agy = reg.by_name("antigravity").unwrap();
        let claude = reg.by_name("claude").unwrap();

        let pantalla_interrumpida = "\
    > Ejecuta el comando

    ● Ran (hw task list) (ctrl+o to expand)

      ⎿  Interrupted · What should Antigravity CLI do instead?
    ──────────────────────────────
    >
    ──────────────────────────────
";
        let pantalla_siguiente_turno = "\
      ⎿  Interrupted · What should Antigravity CLI do instead?
    ──────────────
    > otra pregunta

      Respuesta del agente
";
        let pantalla_con_pista = pantalla_interrumpida.replace(
            "    >\n",
            "    > Accept-edits mode: file edits auto-approved (shift+tab to cycle)\n",
        );
        let pantalla_con_working = format!("{pantalla_interrumpida}    esc to cancel\n");

        assert!(agy.has_interrupted());
        assert!(agy.was_interrupted(pantalla_interrumpida));
        assert_ne!(pantalla_con_pista, pantalla_interrumpida);
        assert!(agy.was_interrupted(&pantalla_con_pista));
        assert!(!agy.was_interrupted(pantalla_siguiente_turno));
        assert!(!agy.was_interrupted(&pantalla_con_working));
        assert!(!claude.has_interrupted());
        assert!(!claude.was_interrupted(pantalla_interrumpida));
    }

    #[test]
    fn codex_shows_prompt_detecta_cuadro_de_permiso() {
        let reg = Registry::bundled();
        let codex = reg.by_name("codex").unwrap();

        let pantalla_permiso = "\
  Would you like to run the following command?

  $ touch /tmp/x

› 1. Yes, proceed (y)
  2. Yes, and don't ask again for commands that start with `touch` (p)
  3. No, and tell Codex what to do differently (esc)
";
        assert!(codex.has_prompts());
        assert!(codex.shows_prompt(pantalla_permiso));
        assert!(!codex.shows_prompt(
            "El agente mencionó Would you like to run the following command? sin opciones.\n"
        ));
    }

    #[test]
    fn codex_was_interrupted_detecta_interrupcion_sin_falsos_positivos() {
        let reg = Registry::bundled();
        let codex = reg.by_name("codex").unwrap();

        let pantalla_interrumpida = "\
■ Conversation interrupted - tell the model what to do differently.

› Improve documentation in @filename

  gpt-5.4 high · ~/proyecto
";
        let pantalla_siguiente_turno = "\
■ Conversation interrupted - tell the model what to do differently.

› sigue con otra cosa

• Listo, terminé el cambio.

› Improve documentation in @filename

  gpt-5.4 high · ~/proyecto
";
        let pantalla_con_working = format!("{pantalla_interrumpida}  esc to interrupt\n");

        assert!(codex.has_interrupted());
        assert!(codex.was_interrupted(pantalla_interrumpida));
        assert!(!codex.was_interrupted(pantalla_siguiente_turno));
        assert!(!codex.was_interrupted(&pantalla_con_working));
    }

    #[test]
    fn solo_antigravity_y_claude_pueden_revisar() {
        let specs = Registry::bundled().launch_specs();
        let revisores: Vec<&str> = specs
            .iter()
            .filter(|(_, spec)| spec.can_review())
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(revisores, vec!["antigravity", "claude"]);

        let args = hw_core::ReviewArgs {
            instructions: "Revisa",
            prompt: "Diff",
            schema: "{}",
            permissions: r#"{"allow":[]}"#,
            ..hw_core::ReviewArgs::default()
        };
        assert_eq!(specs["antigravity"].review_command(&args).unwrap().0, "agy");
        assert_eq!(specs["claude"].review_command(&args).unwrap().0, "claude");
    }
}
