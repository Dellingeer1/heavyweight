use std::collections::BTreeMap;

use serde::Deserialize;

pub type LaunchSpecs = BTreeMap<String, LaunchSpec>;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LaunchSpec {
    pub command: String,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub instructions: Vec<String>,
    pub prompt: Vec<String>,
    #[serde(default)]
    pub resume: Vec<String>,
}

impl LaunchSpec {
    pub fn validate(&self) -> Result<(), String> {
        if self.command.trim().is_empty() {
            return Err("launch.command no puede estar vacío".into());
        }
        if self.command.chars().any(char::is_control) {
            return Err("launch.command no puede contener caracteres de control".into());
        }
        if !self.prompt.iter().any(|arg| arg.contains("{prompt}")) {
            return Err("launch.prompt debe incluir {prompt}".into());
        }
        if !self.instructions.is_empty()
            && !self
                .instructions
                .iter()
                .any(|arg| arg.contains("{instructions}"))
        {
            return Err("launch.instructions debe incluir {instructions}".into());
        }
        if !self.resume.is_empty() && !self.resume.iter().any(|arg| arg.contains("{session}")) {
            return Err("launch.resume debe incluir {session}".into());
        }
        Ok(())
    }

    pub fn can_resume(&self) -> bool {
        !self.resume.is_empty()
    }

    pub fn start_command(
        &self,
        extra_args: &str,
        instructions: Option<&str>,
        allow_task_commands: bool,
        prompt: Option<&str>,
    ) -> String {
        let mut cmd = self.command.trim().to_string();
        self.push_instructions(&mut cmd, instructions, allow_task_commands);
        let extra = extra_args.trim();
        if !extra.is_empty() {
            cmd.push(' ');
            cmd.push_str(extra);
        }
        if let Some(prompt_text) = prompt {
            for arg in &self.prompt {
                push_arg(&mut cmd, arg, Some(("{prompt}", prompt_text, true)));
            }
        }
        cmd
    }

    pub fn resume_command(
        &self,
        session: &str,
        instructions: Option<&str>,
        allow_task_commands: bool,
    ) -> Option<String> {
        if !self.can_resume() || !crate::resume::is_session_id(session) {
            return None;
        }
        let mut cmd = self.command.trim().to_string();
        for arg in &self.resume {
            push_arg(&mut cmd, arg, Some(("{session}", session, false)));
        }
        self.push_instructions(&mut cmd, instructions, allow_task_commands);
        Some(cmd)
    }

    fn push_instructions(
        &self,
        cmd: &mut String,
        instructions: Option<&str>,
        allow_task_commands: bool,
    ) {
        let Some(inst) = instructions.filter(|s| !s.trim().is_empty()) else {
            return;
        };
        if allow_task_commands {
            for arg in &self.allow {
                push_arg(cmd, arg, None);
            }
        }
        for arg in &self.instructions {
            push_arg(cmd, arg, Some(("{instructions}", inst, true)));
        }
    }
}

fn push_arg(cmd: &mut String, arg: &str, substitution: Option<(&str, &str, bool)>) {
    cmd.push(' ');
    if let Some((placeholder, value, always_quote)) = substitution
        && arg.contains(placeholder)
    {
        let replaced = arg.replace(placeholder, value);
        if always_quote || needs_quote(&replaced) {
            cmd.push_str(&crate::git::shell_quote(&replaced));
        } else {
            cmd.push_str(&replaced);
        }
        return;
    }
    if needs_quote(arg) {
        cmd.push_str(&crate::git::shell_quote(arg));
    } else {
        cmd.push_str(arg);
    }
}

fn needs_quote(s: &str) -> bool {
    s.is_empty()
        || !s.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':' | ',' | '@')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_ID: &str = "550e8400-e29b-41d4-a716-446655440000";

    fn claude_spec() -> LaunchSpec {
        LaunchSpec {
            command: "claude".into(),
            allow: vec![
                "--allowedTools".into(),
                "Bash(hw task pr:*)".into(),
                "Bash(hw task done:*)".into(),
            ],
            instructions: vec!["--append-system-prompt".into(), "{instructions}".into()],
            prompt: vec!["{prompt}".into()],
            resume: vec!["--resume".into(), "{session}".into()],
        }
    }

    #[test]
    fn arma_comando_de_inicio_con_y_sin_instrucciones() {
        let spec = claude_spec();

        assert_eq!(
            spec.start_command("--model opus", None, true, Some("Arreglar bug")),
            "claude --model opus 'Arreglar bug'"
        );
        assert_eq!(
            spec.start_command(
                "   ",
                None,
                true,
                Some("it's $(rm -rf /); echo ok\nlinea 2")
            ),
            "claude 'it'\\''s $(rm -rf /); echo ok\nlinea 2'"
        );
        assert_eq!(spec.start_command("", None, true, None), "claude");
        assert_eq!(
            spec.start_command("--model opus", Some("   "), true, Some("Arreglar bug")),
            "claude --model opus 'Arreglar bug'"
        );
        assert_eq!(
            spec.start_command("--model opus", Some("Regla"), true, Some("Arreglar bug")),
            "claude --allowedTools 'Bash(hw task pr:*)' 'Bash(hw task done:*)' --append-system-prompt 'Regla' --model opus 'Arreglar bug'"
        );
        assert_eq!(
            spec.start_command("--model opus", Some("Regla"), false, Some("Arreglar bug")),
            "claude --append-system-prompt 'Regla' --model opus 'Arreglar bug'"
        );
    }

    #[test]
    fn arma_comando_de_reanudacion() {
        let spec = claude_spec();
        assert!(spec.can_resume());

        assert_eq!(
            spec.resume_command(VALID_ID, None, true).as_deref(),
            Some("claude --resume 550e8400-e29b-41d4-a716-446655440000")
        );
        assert_eq!(
            spec.resume_command(VALID_ID, Some("Regla"), true)
                .as_deref(),
            Some(
                "claude --resume 550e8400-e29b-41d4-a716-446655440000 --allowedTools 'Bash(hw task pr:*)' 'Bash(hw task done:*)' --append-system-prompt 'Regla'"
            )
        );
        assert_eq!(spec.resume_command("abc; rm -rf /", None, true), None);

        let sin_resume = LaunchSpec {
            resume: Vec::new(),
            ..spec
        };
        assert!(!sin_resume.can_resume());
        assert_eq!(sin_resume.resume_command(VALID_ID, None, true), None);
    }

    #[test]
    fn agente_con_bandera_de_prompt_y_sin_instrucciones() {
        let spec = LaunchSpec {
            command: "gemini".into(),
            allow: Vec::new(),
            instructions: Vec::new(),
            prompt: vec!["-i".into(), "{prompt}".into()],
            resume: Vec::new(),
        };
        assert_eq!(spec.validate(), Ok(()));
        assert_eq!(
            spec.start_command("", Some("Regla"), true, Some("Hola mundo")),
            "gemini -i 'Hola mundo'"
        );
        assert_eq!(spec.start_command("", None, true, None), "gemini");
    }

    #[test]
    fn sustitucion_en_una_sola_pasada() {
        let spec = claude_spec();
        assert_eq!(
            spec.start_command(
                "",
                None,
                true,
                Some("literal {session} y {prompt} y {instructions}")
            ),
            "claude 'literal {session} y {prompt} y {instructions}'"
        );
    }

    #[test]
    fn valida_errores_de_especificacion() {
        let base = claude_spec();
        assert_eq!(base.validate(), Ok(()));

        let cmd_vacio = LaunchSpec {
            command: "   ".into(),
            ..base.clone()
        };
        assert!(cmd_vacio.validate().unwrap_err().contains("launch.command"));

        let cmd_control = LaunchSpec {
            command: "claude\n".into(),
            ..base.clone()
        };
        assert!(
            cmd_control
                .validate()
                .unwrap_err()
                .contains("launch.command")
        );

        let sin_prompt = LaunchSpec {
            prompt: vec!["-p".into()],
            ..base.clone()
        };
        assert!(sin_prompt.validate().unwrap_err().contains("launch.prompt"));

        let prompt_vacio = LaunchSpec {
            prompt: Vec::new(),
            ..base.clone()
        };
        assert!(
            prompt_vacio
                .validate()
                .unwrap_err()
                .contains("launch.prompt")
        );

        let sin_instrucciones = LaunchSpec {
            instructions: vec!["--append-system-prompt".into()],
            ..base.clone()
        };
        assert!(
            sin_instrucciones
                .validate()
                .unwrap_err()
                .contains("launch.instructions")
        );

        let sin_sesion = LaunchSpec {
            resume: vec!["--resume".into()],
            ..base
        };
        assert!(sin_sesion.validate().unwrap_err().contains("launch.resume"));
    }

    #[test]
    fn deserializa_desde_toml() {
        let minimo: LaunchSpec = toml::from_str(
            r#"
command = "codex"
prompt = ["{prompt}"]
"#,
        )
        .unwrap();
        assert_eq!(minimo.command, "codex");
        assert!(minimo.allow.is_empty());
        assert!(minimo.instructions.is_empty());
        assert_eq!(minimo.prompt, vec!["{prompt}"]);
        assert!(minimo.resume.is_empty());

        let sin_prompt = toml::from_str::<LaunchSpec>(
            r#"
command = "codex"
"#,
        );
        assert!(sin_prompt.is_err());
    }
}
