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
    #[serde(default)]
    pub model: Vec<String>,
    #[serde(default)]
    pub effort: Vec<String>,
    #[serde(default)]
    pub efforts: Vec<String>,
    pub prompt: Vec<String>,
    #[serde(default)]
    pub resume: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LaunchArgs<'a> {
    pub model: &'a str,
    pub effort: &'a str,
    pub extra: &'a str,
    pub instructions: Option<&'a str>,
    pub allow_task_commands: bool,
    pub prompt: Option<&'a str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SplitArgs {
    pub model: String,
    pub effort: String,
    pub rest: String,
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
        if !self.model.is_empty() && !self.model.iter().any(|arg| arg.contains("{model}")) {
            return Err("launch.model debe incluir {model}".into());
        }
        if !self.effort.is_empty() && !self.effort.iter().any(|arg| arg.contains("{effort}")) {
            return Err("launch.effort debe incluir {effort}".into());
        }
        if !self.efforts.is_empty() && self.effort.is_empty() {
            return Err("launch.efforts necesita launch.effort".into());
        }
        if !self.resume.is_empty() && !self.resume.iter().any(|arg| arg.contains("{session}")) {
            return Err("launch.resume debe incluir {session}".into());
        }
        Ok(())
    }

    pub fn can_resume(&self) -> bool {
        !self.resume.is_empty()
    }

    pub fn start_command(&self, args: &LaunchArgs) -> String {
        let mut cmd = self.command.trim().to_string();
        let inst = args.instructions.filter(|s| !s.trim().is_empty());
        self.push_instructions(&mut cmd, inst, args.allow_task_commands);
        self.push_option(&mut cmd, &self.model, "{model}", args.model);
        self.push_option(&mut cmd, &self.effort, "{effort}", args.effort);
        push_extra(&mut cmd, args.extra);
        if let Some(prompt_text) = args.prompt {
            let combined;
            let text = if self.instructions.is_empty()
                && let Some(inst) = inst
            {
                combined = format!("{inst}\n\n{prompt_text}");
                combined.as_str()
            } else {
                prompt_text
            };
            for arg in &self.prompt {
                push_arg(&mut cmd, arg, Some(("{prompt}", text, true)));
            }
        }
        cmd
    }

    pub fn resume_command(&self, session: &str, args: &LaunchArgs) -> Option<String> {
        if !self.can_resume() || !crate::resume::is_session_id(session) {
            return None;
        }
        let mut cmd = self.command.trim().to_string();
        for arg in &self.resume {
            push_arg(&mut cmd, arg, Some(("{session}", session, false)));
        }
        let inst = args.instructions.filter(|s| !s.trim().is_empty());
        self.push_instructions(&mut cmd, inst, args.allow_task_commands);
        self.push_option(&mut cmd, &self.model, "{model}", args.model);
        self.push_option(&mut cmd, &self.effort, "{effort}", args.effort);
        push_extra(&mut cmd, args.extra);
        Some(cmd)
    }

    pub fn split_args(&self, text: &str) -> SplitArgs {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return SplitArgs::default();
        }
        if has_shell_syntax(text) {
            return SplitArgs {
                rest: trimmed.to_string(),
                ..SplitArgs::default()
            };
        }
        let model_flag = flag_for(&self.model, "{model}");
        let effort_flag = flag_for(&self.effort, "{effort}");
        let tokens: Vec<&str> = trimmed.split_whitespace().collect();
        let mut model: Option<&str> = None;
        let mut effort: Option<&str> = None;
        let mut rest: Vec<&str> = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            if let Some(flag) = model_flag
                && let Some((value, step)) = match_flag(flag, &tokens, i)
            {
                if model.is_some() {
                    return SplitArgs {
                        rest: trimmed.to_string(),
                        ..SplitArgs::default()
                    };
                }
                model = Some(value);
                i += step;
                continue;
            }
            if let Some(flag) = effort_flag
                && let Some((value, step)) = match_flag(flag, &tokens, i)
            {
                if effort.is_some() {
                    return SplitArgs {
                        rest: trimmed.to_string(),
                        ..SplitArgs::default()
                    };
                }
                effort = Some(value);
                i += step;
                continue;
            }
            rest.push(tokens[i]);
            i += 1;
        }
        SplitArgs {
            model: model.unwrap_or_default().to_string(),
            effort: effort.unwrap_or_default().to_string(),
            rest: rest.join(" "),
        }
    }

    fn push_instructions(
        &self,
        cmd: &mut String,
        instructions: Option<&str>,
        allow_task_commands: bool,
    ) {
        let Some(inst) = instructions else {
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

    fn push_option(&self, cmd: &mut String, template: &[String], placeholder: &str, value: &str) {
        let value = value.trim();
        if value.is_empty() || template.is_empty() {
            return;
        }
        for arg in template {
            push_arg(cmd, arg, Some((placeholder, value, false)));
        }
    }
}

fn push_extra(cmd: &mut String, extra: &str) {
    let extra = extra.trim();
    if !extra.is_empty() {
        cmd.push(' ');
        cmd.push_str(extra);
    }
}

fn has_shell_syntax(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c,
            '\'' | '"'
                | '\\'
                | '$'
                | '`'
                | ';'
                | '&'
                | '|'
                | '<'
                | '>'
                | '('
                | ')'
                | '*'
                | '?'
                | '~'
                | '#'
                | '\n'
                | '\r'
        )
    })
}

fn flag_for<'a>(template: &'a [String], placeholder: &str) -> Option<&'a str> {
    match template {
        [flag, value] if value == placeholder && !flag.is_empty() => Some(flag.as_str()),
        _ => None,
    }
}

fn match_flag<'a>(flag: &str, tokens: &[&'a str], index: usize) -> Option<(&'a str, usize)> {
    let token = tokens[index];
    if token == flag {
        let value = *tokens.get(index + 1)?;
        if !value.is_empty() && !value.starts_with('-') {
            return Some((value, 2));
        }
        return None;
    }
    let rest = token.strip_prefix(flag)?.strip_prefix('=')?;
    if !rest.is_empty() && !rest.starts_with('-') {
        return Some((rest, 1));
    }
    None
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
            model: vec!["--model".into(), "{model}".into()],
            effort: vec!["--effort".into(), "{effort}".into()],
            efforts: vec!["low".into(), "high".into()],
            prompt: vec!["{prompt}".into()],
            resume: vec!["--resume".into(), "{session}".into()],
        }
    }

    fn args<'a>(
        extra: &'a str,
        instructions: Option<&'a str>,
        allow_task_commands: bool,
        prompt: Option<&'a str>,
    ) -> LaunchArgs<'a> {
        LaunchArgs {
            extra,
            instructions,
            allow_task_commands,
            prompt,
            ..LaunchArgs::default()
        }
    }

    #[test]
    fn arma_comando_de_inicio_con_y_sin_instrucciones() {
        let spec = claude_spec();

        assert_eq!(
            spec.start_command(&args("--model opus", None, true, Some("Arreglar bug"))),
            "claude --model opus 'Arreglar bug'"
        );
        assert_eq!(
            spec.start_command(&args(
                "   ",
                None,
                true,
                Some("it's $(rm -rf /); echo ok\nlinea 2")
            )),
            "claude 'it'\\''s $(rm -rf /); echo ok\nlinea 2'"
        );
        assert_eq!(spec.start_command(&args("", None, true, None)), "claude");
        assert_eq!(
            spec.start_command(&args(
                "--model opus",
                Some("   "),
                true,
                Some("Arreglar bug")
            )),
            "claude --model opus 'Arreglar bug'"
        );
        assert_eq!(
            spec.start_command(&args(
                "--model opus",
                Some("Regla"),
                true,
                Some("Arreglar bug")
            )),
            "claude --allowedTools 'Bash(hw task pr:*)' 'Bash(hw task done:*)' --append-system-prompt 'Regla' --model opus 'Arreglar bug'"
        );
        assert_eq!(
            spec.start_command(&args(
                "--model opus",
                Some("Regla"),
                false,
                Some("Arreglar bug")
            )),
            "claude --append-system-prompt 'Regla' --model opus 'Arreglar bug'"
        );
    }

    #[test]
    fn arma_comando_de_reanudacion() {
        let spec = claude_spec();
        assert!(spec.can_resume());

        assert_eq!(
            spec.resume_command(VALID_ID, &args("", None, true, None))
                .as_deref(),
            Some("claude --resume 550e8400-e29b-41d4-a716-446655440000")
        );
        assert_eq!(
            spec.resume_command(VALID_ID, &args("", Some("Regla"), true, None))
                .as_deref(),
            Some(
                "claude --resume 550e8400-e29b-41d4-a716-446655440000 --allowedTools 'Bash(hw task pr:*)' 'Bash(hw task done:*)' --append-system-prompt 'Regla'"
            )
        );
        assert_eq!(
            spec.resume_command("abc; rm -rf /", &args("", None, true, None)),
            None
        );

        let sin_resume = LaunchSpec {
            resume: Vec::new(),
            ..spec
        };
        assert!(!sin_resume.can_resume());
        assert_eq!(
            sin_resume.resume_command(VALID_ID, &args("", None, true, None)),
            None
        );
    }

    #[test]
    fn agente_con_bandera_de_prompt_y_sin_instrucciones() {
        let spec = LaunchSpec {
            command: "gemini".into(),
            allow: Vec::new(),
            instructions: Vec::new(),
            model: Vec::new(),
            effort: Vec::new(),
            efforts: Vec::new(),
            prompt: vec!["-i".into(), "{prompt}".into()],
            resume: Vec::new(),
        };
        assert_eq!(spec.validate(), Ok(()));
        assert_eq!(
            spec.start_command(&args("", Some("Regla"), true, Some("Hola mundo"))),
            "gemini -i 'Regla\n\nHola mundo'"
        );
        assert_eq!(
            spec.start_command(&args("", None, true, Some("Hola mundo"))),
            "gemini -i 'Hola mundo'"
        );
        assert_eq!(spec.start_command(&args("", None, true, None)), "gemini");
        assert_eq!(
            spec.start_command(&args("", Some("Regla"), true, None)),
            "gemini"
        );
        assert_eq!(
            spec.start_command(&LaunchArgs {
                model: "pro",
                effort: "high",
                ..LaunchArgs::default()
            }),
            "gemini"
        );
    }

    #[test]
    fn modelo_y_esfuerzo_van_antes_de_los_argumentos_extra() {
        let spec = claude_spec();
        let perfil = LaunchArgs {
            model: " opus ",
            effort: "high",
            extra: "--verbose",
            instructions: Some("Regla"),
            allow_task_commands: false,
            prompt: Some("Arreglar bug"),
        };
        assert_eq!(
            spec.start_command(&perfil),
            "claude --append-system-prompt 'Regla' --model opus --effort high --verbose 'Arreglar bug'"
        );
        assert_eq!(
            spec.resume_command(VALID_ID, &perfil).as_deref(),
            Some(
                "claude --resume 550e8400-e29b-41d4-a716-446655440000 --append-system-prompt 'Regla' --model opus --effort high --verbose"
            )
        );
        assert_eq!(
            spec.start_command(&LaunchArgs {
                model: "a b'c; rm -rf /",
                ..LaunchArgs::default()
            }),
            "claude --model 'a b'\\''c; rm -rf /'"
        );
    }

    #[test]
    fn separa_modelo_y_esfuerzo_de_los_argumentos() {
        let spec = claude_spec();
        let separado = |model: &str, effort: &str, rest: &str| SplitArgs {
            model: model.into(),
            effort: effort.into(),
            rest: rest.into(),
        };
        assert_eq!(
            spec.split_args("--model opus --effort xhigh"),
            separado("opus", "xhigh", "")
        );
        assert_eq!(
            spec.split_args(" --verbose  --model=sonnet --add-dir /x "),
            separado("sonnet", "", "--verbose --add-dir /x")
        );
        assert_eq!(spec.split_args("   "), SplitArgs::default());
        for intacto in [
            "--model",
            "--model --verbose",
            "--model=",
            "--model 'a b'",
            "--model opus --model haiku",
            "--add-dir $HOME --model opus",
            "--modelo opus",
        ] {
            assert_eq!(spec.split_args(intacto), separado("", "", intacto));
        }

        let sin_opciones = LaunchSpec {
            model: Vec::new(),
            effort: Vec::new(),
            efforts: Vec::new(),
            ..spec
        };
        assert_eq!(
            sin_opciones.split_args("--model opus"),
            separado("", "", "--model opus")
        );
    }

    #[test]
    fn sustitucion_en_una_sola_pasada() {
        let spec = claude_spec();
        assert_eq!(
            spec.start_command(&args(
                "",
                None,
                true,
                Some("literal {session} y {prompt} y {instructions}")
            )),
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

        let sin_modelo = LaunchSpec {
            model: vec!["--model".into()],
            ..base.clone()
        };
        assert_eq!(
            sin_modelo.validate().unwrap_err(),
            "launch.model debe incluir {model}"
        );

        let sin_esfuerzo = LaunchSpec {
            effort: vec!["--effort".into()],
            ..base.clone()
        };
        assert_eq!(
            sin_esfuerzo.validate().unwrap_err(),
            "launch.effort debe incluir {effort}"
        );

        let esfuerzos_sueltos = LaunchSpec {
            effort: Vec::new(),
            ..base.clone()
        };
        assert_eq!(
            esfuerzos_sueltos.validate().unwrap_err(),
            "launch.efforts necesita launch.effort"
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
