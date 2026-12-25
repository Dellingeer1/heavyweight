use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

pub type LaunchSpecs = BTreeMap<String, LaunchSpec>;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PermissionsSpec {
    pub file: String,
    pub allow: Vec<String>,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RefineSpec {
    pub args: Vec<String>,
    #[serde(default)]
    pub settings: String,
    #[serde(default)]
    pub allow: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReviewSpec {
    pub args: Vec<String>,
    #[serde(default)]
    pub settings: String,
    #[serde(default)]
    pub permissions: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LaunchSpec {
    pub command: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub integration: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub permissions: Option<PermissionsSpec>,
    #[serde(default)]
    pub instructions: Vec<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub model: Vec<String>,
    #[serde(default)]
    pub effort: Vec<String>,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub warning: String,
    pub prompt: Vec<String>,
    #[serde(default)]
    pub resume: Vec<String>,
    #[serde(default)]
    pub refine: Option<RefineSpec>,
    #[serde(default)]
    pub review: Option<ReviewSpec>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LaunchArgs<'a> {
    pub model: &'a str,
    pub effort: &'a str,
    pub extra: &'a str,
    pub instructions: Option<&'a str>,
    pub allow_task_commands: bool,
    pub permissions: Option<&'a str>,
    pub integration: Option<&'a str>,
    pub prompt: Option<&'a str>,
    pub hw: &'a str,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RefineArgs<'a> {
    pub protected: &'a [String],
    pub sockets: &'a [String],
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReviewArgs<'a> {
    pub model: &'a str,
    pub effort: &'a str,
    pub instructions: &'a str,
    pub prompt: &'a str,
    pub schema: &'a str,
    pub permissions: &'a str,
}

struct ReadOnlyMode<'a> {
    spec: &'a RefineSpec,
    settings: String,
}

pub fn integration_source(name: &str) -> Option<&'static str> {
    match name {
        "opencode.js" => Some(include_str!("../../../assets/integrations/opencode.js")),
        "pi.ts" => Some(include_str!("../../../assets/integrations/pi.ts")),
        _ => None,
    }
}

pub fn agent_warning<'a>(specs: &'a LaunchSpecs, agent: &str) -> Option<&'a str> {
    let warning = specs.get(agent)?.warning.trim();
    (!warning.is_empty()).then_some(warning)
}

pub fn hook_binary(path: &str) -> String {
    if path.is_empty() {
        return "hw".into();
    }
    if path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-'))
    {
        return path.to_string();
    }
    if path
        .chars()
        .any(|c| matches!(c, '\'' | '"' | '\\' | '$' | '`') || c.is_control())
    {
        return "hw".into();
    }
    format!("'{path}'")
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
        for name in self.env.keys() {
            if !is_env_name(name) {
                return Err(format!("launch.env: nombre inválido {name}"));
            }
        }
        if !self.integration.is_empty() && integration_source(&self.integration).is_none() {
            return Err(format!(
                "launch.integration no existe: {}",
                self.integration
            ));
        }
        let uses_integration = self.env.values().any(|v| v.contains("{integration}"))
            || self.args.iter().any(|a| a.contains("{integration}"));
        if uses_integration && self.integration.is_empty() {
            return Err("launch.integration falta".into());
        }
        if let Some(permissions) = &self.permissions {
            if permissions.file.trim().is_empty() {
                return Err("launch.permissions.file no puede estar vacío".into());
            }
            if permissions.allow.is_empty() {
                return Err("launch.permissions.allow no puede estar vacío".into());
            }
            if !permissions
                .args
                .iter()
                .any(|arg| arg.contains("{permissions}"))
            {
                return Err("launch.permissions.args debe incluir {permissions}".into());
            }
        }
        if let Some(refine) = &self.refine {
            refine.validate()?;
        }
        if let Some(review) = &self.review {
            review.validate()?;
        }
        Ok(())
    }

    pub fn can_resume(&self) -> bool {
        !self.resume.is_empty()
    }

    pub fn can_refine(&self) -> bool {
        self.refine.as_ref().is_some_and(|r| !r.args.is_empty())
    }

    pub fn can_review(&self) -> bool {
        self.review.as_ref().is_some_and(|r| !r.args.is_empty())
    }

    pub fn review_command(&self, args: &ReviewArgs) -> Option<(String, Vec<String>)> {
        let spec = self.review.as_ref().filter(|r| !r.args.is_empty())?;
        let program = self.command.trim();
        if program.is_empty() || program.chars().any(char::is_whitespace) {
            return None;
        }
        let settings = spec.expand_settings(args.permissions)?;
        let mut argv = Vec::new();
        push_raw_option(&mut argv, &self.model, "{model}", args.model);
        push_raw_option(&mut argv, &self.effort, "{effort}", args.effort);
        for arg in &spec.args {
            argv.push(expand_placeholders(
                arg,
                &[
                    ("{prompt}", Some(args.prompt)),
                    ("{instructions}", Some(args.instructions)),
                    ("{schema}", Some(args.schema)),
                    ("{settings}", Some(&settings)),
                ],
            )?);
        }
        Some((program.to_string(), argv))
    }

    pub fn start_command(&self, args: &LaunchArgs) -> String {
        self.build_start(args, None)
    }

    pub fn resume_command(&self, session: &str, args: &LaunchArgs) -> Option<String> {
        self.build_resume(session, args, None)
    }

    pub fn refine_command(&self, args: &LaunchArgs, refine: &RefineArgs) -> Option<String> {
        let mode = self.read_only_mode(refine)?;
        Some(self.build_start(args, Some(&mode)))
    }

    pub fn resume_refine_command(
        &self,
        session: &str,
        args: &LaunchArgs,
        refine: &RefineArgs,
    ) -> Option<String> {
        let mode = self.read_only_mode(refine)?;
        self.build_resume(session, args, Some(&mode))
    }

    fn read_only_mode(&self, refine: &RefineArgs) -> Option<ReadOnlyMode<'_>> {
        let spec = self.refine.as_ref().filter(|_| self.can_refine())?;
        Some(ReadOnlyMode {
            spec,
            settings: spec.expand_settings(refine)?,
        })
    }

    fn build_start(&self, args: &LaunchArgs, read_only: Option<&ReadOnlyMode>) -> String {
        let inst = self.effective_instructions(args.instructions);
        let integration = args.integration.filter(|s| !s.trim().is_empty());
        let mut cmd = self.build_prefix(inst.as_deref(), integration, args.hw, read_only.is_some());
        self.push_options(&mut cmd, inst.as_deref(), integration, args, read_only);
        if let Some(prompt_text) = args.prompt {
            let combined;
            let text = if !self.has_own_instructions()
                && let Some(inst) = inst.as_deref()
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

    fn build_resume(
        &self,
        session: &str,
        args: &LaunchArgs,
        read_only: Option<&ReadOnlyMode>,
    ) -> Option<String> {
        if !self.can_resume() || !crate::resume::is_session_id(session) {
            return None;
        }
        let inst = self.effective_instructions(args.instructions);
        let integration = args.integration.filter(|s| !s.trim().is_empty());
        let mut cmd = self.build_prefix(inst.as_deref(), integration, args.hw, read_only.is_some());
        for arg in &self.resume {
            push_arg(&mut cmd, arg, Some(("{session}", session, false)));
        }
        self.push_options(&mut cmd, inst.as_deref(), integration, args, read_only);
        Some(cmd)
    }

    fn push_options(
        &self,
        cmd: &mut String,
        instructions: Option<&str>,
        integration: Option<&str>,
        args: &LaunchArgs,
        read_only: Option<&ReadOnlyMode>,
    ) {
        self.push_args(cmd, args.hw, integration);
        if let Some(mode) = read_only {
            for arg in &mode.spec.args {
                push_arg(cmd, arg, Some(("{settings}", &mode.settings, true)));
            }
        }
        self.push_instructions(cmd, instructions, args, read_only);
        self.push_option(cmd, &self.model, "{model}", args.model);
        self.push_option(cmd, &self.effort, "{effort}", args.effort);
        if read_only.is_none() {
            push_extra(cmd, args.extra);
        }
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

    fn has_own_instructions(&self) -> bool {
        !self.instructions.is_empty() || self.env.values().any(|v| v.contains("{instructions}"))
    }

    fn build_prefix(
        &self,
        instructions: Option<&str>,
        integration: Option<&str>,
        hw: &str,
        skip_aliases: bool,
    ) -> String {
        let hw = (!hw.trim().is_empty()).then_some(hw);
        let mut cmd = String::new();
        for (name, template) in &self.env {
            let Some(value) = expand_env_value(template, instructions, integration, hw) else {
                continue;
            };
            if cmd.is_empty() {
                cmd.push_str("env");
            }
            cmd.push(' ');
            cmd.push_str(name);
            cmd.push('=');
            cmd.push_str(&crate::git::shell_quote(&value));
        }
        if !cmd.is_empty() {
            cmd.push(' ');
        } else if skip_aliases {
            cmd.push_str("command ");
        }
        cmd.push_str(self.command.trim());
        cmd
    }

    fn push_args(&self, cmd: &mut String, hw: &str, integration: Option<&str>) {
        if self.args.is_empty() {
            return;
        }
        if integration.is_none() && self.args.iter().any(|a| a.contains("{integration}")) {
            return;
        }
        let bin = hook_binary(hw);
        for arg in &self.args {
            let replaced = expand_arg(arg, &bin, integration);
            cmd.push(' ');
            if needs_quote(&replaced) {
                cmd.push_str(&crate::git::shell_quote(&replaced));
            } else {
                cmd.push_str(&replaced);
            }
        }
    }

    fn effective_instructions<'a>(&self, instructions: Option<&'a str>) -> Option<Cow<'a, str>> {
        let inst = instructions.filter(|s| !s.trim().is_empty())?;
        let note = self.note.trim();
        if note.is_empty() {
            Some(Cow::Borrowed(inst))
        } else {
            Some(Cow::Owned(format!("{inst}\n\n{note}")))
        }
    }

    fn push_instructions(
        &self,
        cmd: &mut String,
        instructions: Option<&str>,
        args: &LaunchArgs,
        read_only: Option<&ReadOnlyMode>,
    ) {
        let Some(inst) = instructions else {
            return;
        };
        if args.allow_task_commands {
            for arg in read_only.map_or(&self.allow, |mode| &mode.spec.allow) {
                push_arg(cmd, arg, None);
            }
            if read_only.is_none()
                && let Some(spec) = &self.permissions
                && let Some(path) = args.permissions.filter(|s| !s.trim().is_empty())
            {
                for arg in &spec.args {
                    push_arg(cmd, arg, Some(("{permissions}", path, false)));
                }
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

impl RefineSpec {
    fn validate(&self) -> Result<(), String> {
        if self.args.is_empty() {
            return Err("launch.refine.args no puede estar vacío".into());
        }
        let uses_settings = self.args.iter().any(|arg| arg.contains("{settings}"));
        if self.settings.trim().is_empty() {
            return if uses_settings {
                Err("launch.refine.settings no puede estar vacío".into())
            } else {
                Ok(())
            };
        }
        if !uses_settings {
            return Err("launch.refine.args debe incluir {settings}".into());
        }
        let settings = self.fill_settings("[]", "[]");
        serde_json::from_str::<Value>(&settings)
            .map_err(|e| format!("launch.refine.settings no es JSON válido: {e}"))?;
        Ok(())
    }

    fn expand_settings(&self, refine: &RefineArgs) -> Option<String> {
        if self.settings.trim().is_empty() {
            return Some(String::new());
        }
        if self.settings.contains("{protected}") && refine.protected.is_empty() {
            return None;
        }
        let protected = serde_json::to_string(refine.protected).ok()?;
        let sockets = serde_json::to_string(refine.sockets).ok()?;
        let settings = self.fill_settings(&protected, &sockets);
        serde_json::from_str::<Value>(&settings).ok()?;
        Some(settings)
    }

    fn fill_settings(&self, protected: &str, sockets: &str) -> String {
        expand_placeholders(
            &self.settings,
            &[
                ("{protected}", Some(protected)),
                ("{sockets}", Some(sockets)),
            ],
        )
        .unwrap_or_default()
    }
}

impl ReviewSpec {
    fn validate(&self) -> Result<(), String> {
        if self.args.is_empty() {
            return Err("launch.review.args no puede estar vacío".into());
        }
        for placeholder in ["{prompt}", "{instructions}", "{schema}"] {
            if !self.args.iter().any(|arg| arg.contains(placeholder)) {
                return Err(format!("launch.review.args debe incluir {placeholder}"));
            }
        }
        let uses_settings = self.args.iter().any(|arg| arg.contains("{settings}"));
        if self.settings.trim().is_empty() {
            return if uses_settings {
                Err("launch.review.settings no puede estar vacío".into())
            } else {
                Ok(())
            };
        }
        if !uses_settings {
            return Err("launch.review.args debe incluir {settings}".into());
        }
        let settings = self.fill_settings("{}");
        serde_json::from_str::<Value>(&settings)
            .map_err(|e| format!("launch.review.settings no es JSON válido: {e}"))?;
        if self.settings.contains("{permissions}") && self.permissions.trim().is_empty() {
            return Err("launch.review.permissions no puede estar vacío".into());
        }
        Ok(())
    }

    fn expand_settings(&self, permissions: &str) -> Option<String> {
        if self.settings.trim().is_empty() {
            return Some(String::new());
        }
        let settings = self.fill_settings(permissions);
        serde_json::from_str::<Value>(&settings).ok()?;
        Some(settings)
    }

    fn fill_settings(&self, permissions: &str) -> String {
        expand_placeholders(&self.settings, &[("{permissions}", Some(permissions))])
            .unwrap_or_default()
    }
}

fn extract_permissions(settings: Option<&str>) -> Option<Map<String, Value>> {
    match settings {
        None => Some(Map::new()),
        Some(text) => {
            let Value::Object(mut root) = serde_json::from_str::<Value>(text).ok()? else {
                return None;
            };
            match root.remove("permissions") {
                None => Some(Map::new()),
                Some(Value::Object(map)) => Some(map),
                Some(_) => None,
            }
        }
    }
}

pub fn merge_permissions(settings: Option<&str>, allow: &[String]) -> Option<String> {
    let mut perms = extract_permissions(settings)?;

    let mut allowed = match perms.remove("allow") {
        None => Vec::new(),
        Some(Value::Array(list)) => list,
        Some(_) => return None,
    };

    for rule in allow {
        if !allowed.iter().any(|v| v.as_str() == Some(rule.as_str())) {
            allowed.push(Value::String(rule.clone()));
        }
    }
    perms.insert("allow".into(), Value::Array(allowed));

    let mut out = Map::new();
    out.insert("permissions".into(), Value::Object(perms));
    serde_json::to_string(&Value::Object(out)).ok()
}

pub fn review_permissions(settings: Option<&str>) -> Option<String> {
    let mut perms = extract_permissions(settings)?;
    perms.insert("allow".into(), Value::Array(Vec::new()));
    serde_json::to_string(&Value::Object(perms)).ok()
}

fn push_raw_option(argv: &mut Vec<String>, template: &[String], placeholder: &str, value: &str) {
    let value = value.trim();
    if value.is_empty() || template.is_empty() {
        return;
    }
    for arg in template {
        argv.push(arg.replace(placeholder, value));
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

fn is_env_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && (b[0].is_ascii_uppercase() || b[0] == b'_')
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
}

fn expand_env_value(
    template: &str,
    instructions: Option<&str>,
    integration: Option<&str>,
    hw: Option<&str>,
) -> Option<String> {
    expand_placeholders(
        template,
        &[
            ("{instructions}", instructions),
            ("{integration}", integration),
            ("{hw}", hw),
        ],
    )
}

fn expand_placeholders(template: &str, values: &[(&str, Option<&str>)]) -> Option<String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(pos) = rest.find('{') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let matched = values.iter().find_map(|(placeholder, value)| {
            after.strip_prefix(placeholder).map(|tail| (*value, tail))
        });
        match matched {
            Some((Some(val), tail)) => {
                out.push_str(val);
                rest = tail;
            }
            Some((None, _)) => return None,
            None => {
                out.push('{');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    Some(out)
}

fn expand_arg(arg: &str, hw: &str, integration: Option<&str>) -> String {
    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some(pos) = rest.find('{') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        if let Some(tail) = after.strip_prefix("{hw}") {
            out.push_str(hw);
            rest = tail;
        } else if let Some(val) = integration
            && let Some(tail) = after.strip_prefix("{integration}")
        {
            out.push_str(val);
            rest = tail;
        } else {
            out.push('{');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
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
            env: BTreeMap::new(),
            integration: String::new(),
            args: Vec::new(),
            allow: vec![
                "--allowedTools".into(),
                "Bash(hw task pr:*)".into(),
                "Bash(hw task done:*)".into(),
            ],
            permissions: None,
            instructions: vec!["--append-system-prompt".into(), "{instructions}".into()],
            note: String::new(),
            model: vec!["--model".into(), "{model}".into()],
            effort: vec!["--effort".into(), "{effort}".into()],
            efforts: vec!["low".into(), "high".into()],
            warning: String::new(),
            prompt: vec!["{prompt}".into()],
            resume: vec!["--resume".into(), "{session}".into()],
            refine: None,
            review: None,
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
            env: BTreeMap::new(),
            integration: String::new(),
            args: Vec::new(),
            allow: Vec::new(),
            permissions: None,
            instructions: Vec::new(),
            note: String::new(),
            model: Vec::new(),
            effort: Vec::new(),
            efforts: Vec::new(),
            warning: String::new(),
            prompt: vec!["-i".into(), "{prompt}".into()],
            resume: Vec::new(),
            refine: None,
            review: None,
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
            permissions: None,
            integration: None,
            prompt: Some("Arreglar bug"),
            hw: "",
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
            ..base.clone()
        };
        assert!(sin_sesion.validate().unwrap_err().contains("launch.resume"));

        let perm_sin_file = LaunchSpec {
            permissions: Some(PermissionsSpec {
                file: "   ".into(),
                allow: vec!["command(hw task list)".into()],
                args: vec!["--settings".into(), "{permissions}".into()],
            }),
            ..base.clone()
        };
        assert!(
            perm_sin_file
                .validate()
                .unwrap_err()
                .contains("launch.permissions.file")
        );

        let perm_sin_allow = LaunchSpec {
            permissions: Some(PermissionsSpec {
                file: "~/.config/agente/settings.json".into(),
                allow: Vec::new(),
                args: vec!["--settings".into(), "{permissions}".into()],
            }),
            ..base.clone()
        };
        assert!(
            perm_sin_allow
                .validate()
                .unwrap_err()
                .contains("launch.permissions.allow")
        );

        let perm_sin_marcador = LaunchSpec {
            permissions: Some(PermissionsSpec {
                file: "~/.config/agente/settings.json".into(),
                allow: vec!["command(hw task list)".into()],
                args: vec!["--settings".into()],
            }),
            ..base
        };
        assert_eq!(
            perm_sin_marcador.validate().unwrap_err(),
            "launch.permissions.args debe incluir {permissions}"
        );
    }

    #[test]
    fn nota_se_agrega_a_las_instrucciones_con_o_sin_opcion_propia() {
        let con_opcion = LaunchSpec {
            note: "Aviso propio".into(),
            ..claude_spec()
        };
        assert_eq!(
            con_opcion.start_command(&args("", Some("Regla"), false, Some("Tarea"))),
            "claude --append-system-prompt 'Regla\n\nAviso propio' 'Tarea'"
        );
        assert_eq!(
            con_opcion
                .resume_command(VALID_ID, &args("", Some("Regla"), false, None))
                .as_deref(),
            Some(
                "claude --resume 550e8400-e29b-41d4-a716-446655440000 --append-system-prompt 'Regla\n\nAviso propio'"
            )
        );
        assert_eq!(
            con_opcion.start_command(&args("", None, false, Some("Tarea"))),
            "claude 'Tarea'"
        );

        let sin_opcion = LaunchSpec {
            command: "agy".into(),
            env: BTreeMap::new(),
            integration: String::new(),
            args: Vec::new(),
            allow: Vec::new(),
            permissions: None,
            instructions: Vec::new(),
            note: "Aviso propio".into(),
            model: Vec::new(),
            effort: Vec::new(),
            efforts: Vec::new(),
            warning: String::new(),
            prompt: vec!["-i".into(), "{prompt}".into()],
            resume: Vec::new(),
            refine: None,
            review: None,
        };
        assert_eq!(
            sin_opcion.start_command(&args("", Some("Regla"), false, Some("Tarea"))),
            "agy -i 'Regla\n\nAviso propio\n\nTarea'"
        );
        assert_eq!(
            sin_opcion.start_command(&args("", None, false, Some("Tarea"))),
            "agy -i 'Tarea'"
        );
    }

    #[test]
    fn permisos_en_comando_se_citan_solo_si_hace_falta() {
        let spec = LaunchSpec {
            permissions: Some(PermissionsSpec {
                file: "~/.config/agente/settings.json".into(),
                allow: vec!["command(hw task pr)".into()],
                args: vec!["--settings".into(), "{permissions}".into()],
            }),
            ..claude_spec()
        };
        assert_eq!(
            spec.start_command(&LaunchArgs {
                instructions: Some("Regla"),
                allow_task_commands: true,
                permissions: Some("/tmp/permisos.json"),
                prompt: Some("Tarea"),
                ..LaunchArgs::default()
            }),
            "claude --allowedTools 'Bash(hw task pr:*)' 'Bash(hw task done:*)' --settings /tmp/permisos.json --append-system-prompt 'Regla' 'Tarea'"
        );
        assert_eq!(
            spec.start_command(&LaunchArgs {
                instructions: Some("Regla"),
                allow_task_commands: true,
                permissions: Some("/tmp/mi carpeta/permisos.json"),
                prompt: Some("Tarea"),
                ..LaunchArgs::default()
            }),
            "claude --allowedTools 'Bash(hw task pr:*)' 'Bash(hw task done:*)' --settings '/tmp/mi carpeta/permisos.json' --append-system-prompt 'Regla' 'Tarea'"
        );
        assert_eq!(
            spec.start_command(&LaunchArgs {
                instructions: Some("Regla"),
                allow_task_commands: false,
                permissions: Some("/tmp/permisos.json"),
                prompt: Some("Tarea"),
                ..LaunchArgs::default()
            }),
            "claude --append-system-prompt 'Regla' 'Tarea'"
        );
        assert_eq!(
            spec.resume_command(
                VALID_ID,
                &LaunchArgs {
                    instructions: Some("Regla"),
                    allow_task_commands: true,
                    permissions: Some("/tmp/permisos.json"),
                    ..LaunchArgs::default()
                },
            )
            .as_deref(),
            Some(
                "claude --resume 550e8400-e29b-41d4-a716-446655440000 --allowedTools 'Bash(hw task pr:*)' 'Bash(hw task done:*)' --settings /tmp/permisos.json --append-system-prompt 'Regla'"
            )
        );
    }

    #[test]
    fn merge_permissions_combina_y_rechaza_entradas_invalidas() {
        let nuevas = vec![
            "command(hw task pr)".to_string(),
            "command(hw task done)".to_string(),
        ];

        let sin_archivo = merge_permissions(None, &nuevas).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&sin_archivo).unwrap(),
            serde_json::json!({
                "permissions": {
                    "allow": ["command(hw task pr)", "command(hw task done)"]
                }
            })
        );

        let sin_permissions =
            merge_permissions(Some(r#"{"theme":"dark","model":"pro"}"#), &nuevas).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&sin_permissions).unwrap(),
            serde_json::json!({
                "permissions": {
                    "allow": ["command(hw task pr)", "command(hw task done)"]
                }
            })
        );

        let completo = merge_permissions(
            Some(
                r#"{
                    "theme": "dark",
                    "permissions": {
                        "allow": ["command(git status)", "command(hw task pr)", "command(cargo test)"],
                        "deny": ["command(rm -rf)", "command(git push)"],
                        "ask": ["command(curl)", "command(ssh)"],
                        "desconocida": {"modo": "estricto"}
                    }
                }"#,
            ),
            &nuevas,
        )
        .unwrap();
        let parsed: Value = serde_json::from_str(&completo).unwrap();
        assert_eq!(parsed.as_object().unwrap().len(), 1);
        assert_eq!(
            parsed,
            serde_json::json!({
                "permissions": {
                    "allow": [
                        "command(git status)",
                        "command(hw task pr)",
                        "command(cargo test)",
                        "command(hw task done)"
                    ],
                    "deny": ["command(rm -rf)", "command(git push)"],
                    "ask": ["command(curl)", "command(ssh)"],
                    "desconocida": {"modo": "estricto"}
                }
            })
        );

        assert_eq!(merge_permissions(Some("{no es json"), &nuevas), None);
        assert_eq!(merge_permissions(Some("[]"), &nuevas), None);
        assert_eq!(
            merge_permissions(Some(r#"{"permissions": ["a"]}"#), &nuevas),
            None
        );
        assert_eq!(
            merge_permissions(Some(r#"{"permissions": {"allow": "texto"}}"#), &nuevas),
            None
        );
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
        assert!(minimo.args.is_empty());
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

    #[test]
    fn hook_binary_cita_o_recurre_a_hw() {
        assert_eq!(
            hook_binary("/Applications/Heavyweight.app/Contents/MacOS/heavyweight"),
            "/Applications/Heavyweight.app/Contents/MacOS/heavyweight"
        );
        assert_eq!(
            hook_binary("/Applications/Mi App/heavyweight"),
            "'/Applications/Mi App/heavyweight'"
        );
        assert_eq!(hook_binary("/tmp/a'b/hw"), "hw");
        assert_eq!(hook_binary(r#"/tmp/a"b/hw"#), "hw");
        assert_eq!(hook_binary(""), "hw");
        assert_eq!(hook_binary(r"/tmp/a\b/hw"), "hw");
        assert_eq!(hook_binary("/tmp/$HOME/hw"), "hw");
        assert_eq!(hook_binary("/tmp/`id`/hw"), "hw");
        assert_eq!(hook_binary("/tmp/a\nb/hw"), "hw");
    }

    #[test]
    fn args_fijos_van_siempre_con_o_sin_instrucciones() {
        let spec = LaunchSpec {
            command: "codex".into(),
            env: BTreeMap::new(),
            integration: String::new(),
            args: vec![
                "--no-daemon".into(),
                "-c".into(),
                r#"cmd="{hw} hook start""#.into(),
            ],
            allow: Vec::new(),
            permissions: None,
            instructions: vec!["-c".into(), "developer_instructions={instructions}".into()],
            note: String::new(),
            model: Vec::new(),
            effort: Vec::new(),
            efforts: Vec::new(),
            warning: String::new(),
            prompt: vec!["{prompt}".into()],
            resume: vec!["resume".into(), "{session}".into()],
            refine: None,
            review: None,
        };

        assert_eq!(
            spec.start_command(&LaunchArgs {
                hw: "/opt/bin/heavyweight",
                ..LaunchArgs::default()
            }),
            r#"codex --no-daemon -c 'cmd="/opt/bin/heavyweight hook start"'"#
        );
        assert_eq!(
            spec.resume_command(
                VALID_ID,
                &LaunchArgs {
                    hw: "",
                    ..LaunchArgs::default()
                },
            )
            .as_deref(),
            Some(
                r#"codex resume 550e8400-e29b-41d4-a716-446655440000 --no-daemon -c 'cmd="hw hook start"'"#
            )
        );
        assert_eq!(
            spec.start_command(&LaunchArgs {
                hw: "/Applications/Mi App/hw",
                instructions: Some("Regla"),
                prompt: Some("Hola"),
                ..LaunchArgs::default()
            }),
            "codex --no-daemon -c 'cmd=\"'\\''/Applications/Mi App/hw'\\'' hook start\"' -c 'developer_instructions=Regla' 'Hola'"
        );
    }

    #[test]
    fn env_e_integracion_en_comando_y_una_sola_pasada() {
        let mut env = BTreeMap::new();
        env.insert("HEAVYWEIGHT_BIN".into(), "{hw}".into());
        env.insert("HEAVYWEIGHT_INSTRUCTIONS".into(), "{instructions}".into());
        env.insert(
            "OPENCODE_CONFIG_CONTENT".into(),
            r#"{"plugin":["file://{integration}"]}"#.into(),
        );
        let spec = LaunchSpec {
            command: "opencode".into(),
            env,
            integration: "opencode.js".into(),
            args: Vec::new(),
            allow: Vec::new(),
            permissions: None,
            instructions: Vec::new(),
            note: "Nota extra".into(),
            model: vec!["--model".into(), "{model}".into()],
            effort: Vec::new(),
            efforts: Vec::new(),
            warning: String::new(),
            prompt: vec!["--prompt".into(), "{prompt}".into()],
            resume: vec!["--session".into(), "{session}".into()],
            refine: None,
            review: None,
        };
        assert_eq!(spec.validate(), Ok(()));

        assert_eq!(
            spec.start_command(&LaunchArgs {
                model: "anthropic/claude-sonnet-4-5",
                instructions: Some("Regla con {hw} y {integration}"),
                integration: Some("/tmp/integrations/opencode.js"),
                prompt: Some("Prompt con {hw} y {integration}"),
                hw: "/Applications/Mi App/hw",
                ..LaunchArgs::default()
            }),
            concat!(
                "env HEAVYWEIGHT_BIN='/Applications/Mi App/hw'",
                " HEAVYWEIGHT_INSTRUCTIONS='Regla con {hw} y {integration}\n\nNota extra'",
                " OPENCODE_CONFIG_CONTENT='{\"plugin\":[\"file:///tmp/integrations/opencode.js\"]}'",
                " opencode --model anthropic/claude-sonnet-4-5",
                " --prompt 'Prompt con {hw} y {integration}'"
            )
        );

        assert_eq!(
            spec.start_command(&LaunchArgs {
                prompt: Some("Hola"),
                ..LaunchArgs::default()
            }),
            "opencode --prompt 'Hola'"
        );

        assert_eq!(
            spec.resume_command(
                "ses_01a2B3c4D5e6F7g8H9",
                &LaunchArgs {
                    instructions: Some("Regla"),
                    integration: Some("/tmp/opencode.js"),
                    hw: "/opt/hw",
                    ..LaunchArgs::default()
                },
            )
            .as_deref(),
            Some(
                "env HEAVYWEIGHT_BIN='/opt/hw' HEAVYWEIGHT_INSTRUCTIONS='Regla\n\nNota extra' OPENCODE_CONFIG_CONTENT='{\"plugin\":[\"file:///tmp/opencode.js\"]}' opencode --session ses_01a2B3c4D5e6F7g8H9"
            )
        );
    }

    #[test]
    fn args_con_integracion_se_omiten_enteros_si_falta_ruta() {
        let spec = LaunchSpec {
            command: "agente".into(),
            env: BTreeMap::new(),
            integration: "opencode.js".into(),
            args: vec!["--plugin".into(), "{integration}".into()],
            allow: Vec::new(),
            permissions: None,
            instructions: Vec::new(),
            note: String::new(),
            model: Vec::new(),
            effort: Vec::new(),
            efforts: Vec::new(),
            warning: String::new(),
            prompt: vec!["{prompt}".into()],
            resume: Vec::new(),
            refine: None,
            review: None,
        };
        assert_eq!(spec.validate(), Ok(()));
        assert_eq!(
            spec.start_command(&LaunchArgs {
                integration: Some("/tmp/opencode.js"),
                prompt: Some("Hola"),
                ..LaunchArgs::default()
            }),
            "agente --plugin /tmp/opencode.js 'Hola'"
        );
        assert_eq!(
            spec.start_command(&LaunchArgs {
                integration: None,
                prompt: Some("Hola"),
                ..LaunchArgs::default()
            }),
            "agente 'Hola'"
        );
    }

    #[test]
    fn valida_env_e_integracion() {
        let base = claude_spec();

        for nombre in ["", "1ABC", "minuscula", "CON-GUION", "CON ESPACIO", "A=B"] {
            let mut env = BTreeMap::new();
            env.insert(nombre.into(), "1".into());
            let spec = LaunchSpec {
                env,
                ..base.clone()
            };
            assert_eq!(
                spec.validate().unwrap_err(),
                format!("launch.env: nombre inválido {nombre}")
            );
        }

        let inexistente = LaunchSpec {
            integration: "no-existe.js".into(),
            ..base.clone()
        };
        assert_eq!(
            inexistente.validate().unwrap_err(),
            "launch.integration no existe: no-existe.js"
        );

        let mut env_sin_integracion = BTreeMap::new();
        env_sin_integracion.insert("PLUGIN".into(), "{integration}".into());
        let falta_en_env = LaunchSpec {
            env: env_sin_integracion,
            ..base.clone()
        };
        assert_eq!(
            falta_en_env.validate().unwrap_err(),
            "launch.integration falta"
        );

        let falta_en_args = LaunchSpec {
            args: vec!["--plugin".into(), "{integration}".into()],
            ..base
        };
        assert_eq!(
            falta_en_args.validate().unwrap_err(),
            "launch.integration falta"
        );

        assert!(integration_source("opencode.js").is_some());
        assert!(integration_source("pi.ts").is_some());
        assert!(integration_source("otro.js").is_none());
    }

    #[test]
    fn agent_warning_devuelve_aviso_solo_si_existe_y_no_esta_vacio() {
        let mut specs = LaunchSpecs::new();
        specs.insert(
            "pi".into(),
            LaunchSpec {
                warning: "Aviso de Pi".into(),
                ..claude_spec()
            },
        );
        specs.insert("claude".into(), claude_spec());
        specs.insert(
            "blanco".into(),
            LaunchSpec {
                warning: "   ".into(),
                ..claude_spec()
            },
        );

        assert_eq!(agent_warning(&specs, "pi"), Some("Aviso de Pi"));
        assert_eq!(agent_warning(&specs, "claude"), None);
        assert_eq!(agent_warning(&specs, "blanco"), None);
        assert_eq!(agent_warning(&specs, "desconocido"), None);
    }

    #[derive(Deserialize)]
    struct ManifestLaunch {
        launch: Option<LaunchSpec>,
    }

    fn bundled_launch(file: &std::path::Path) -> Option<LaunchSpec> {
        let text = std::fs::read_to_string(file).unwrap();
        toml::from_str::<ManifestLaunch>(&text).unwrap().launch
    }

    fn manifests_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/manifests")
    }

    fn bundled_claude() -> LaunchSpec {
        bundled_launch(&manifests_dir().join("claude.toml")).unwrap()
    }

    fn refine_launch_args() -> LaunchArgs<'static> {
        LaunchArgs {
            model: "opus",
            effort: "high",
            extra: "--dangerously-skip-permissions",
            instructions: Some("Regla"),
            allow_task_commands: true,
            permissions: Some("/tmp/permisos.json"),
            prompt: Some("Refina esto"),
            ..LaunchArgs::default()
        }
    }

    const READ_ONLY_CLAUDE: &str = concat!(
        "--permission-mode plan --strict-mcp-config",
        " --disallowedTools Edit Write NotebookEdit ExitPlanMode",
        r#" --settings '{"sandbox":{"enabled":true,"failIfUnavailable":true,"autoAllowBashIfSandboxed":false,"allowUnsandboxedCommands":false,"#,
        r#""network":{"allowUnixSockets":["/tmp/hw.sock"]},"filesystem":{"denyWrite":["/tmp/repo","/tmp/git"]}}}'"#,
    );

    #[test]
    fn solo_el_manifest_de_claude_puede_refinar() {
        let claude = bundled_claude();
        assert_eq!(claude.validate(), Ok(()));
        assert!(claude.can_refine());

        let mut others = 0;
        for entry in std::fs::read_dir(manifests_dir()).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().unwrap() == "claude.toml" {
                continue;
            }
            let Some(spec) = bundled_launch(&path) else {
                continue;
            };
            others += 1;
            assert_eq!(spec.validate(), Ok(()));
            assert!(!spec.can_refine(), "{}", path.display());
            let refine = RefineArgs {
                protected: &["/tmp/repo".into()],
                sockets: &[],
            };
            assert_eq!(spec.refine_command(&refine_launch_args(), &refine), None);
            assert_eq!(
                spec.resume_refine_command(VALID_ID, &refine_launch_args(), &refine),
                None
            );
        }
        assert!(others > 0);
    }

    #[test]
    fn comando_del_refinador_siempre_en_solo_lectura_y_sin_argumentos_extra() {
        let spec = bundled_claude();
        let protected = ["/tmp/repo".to_string(), "/tmp/git".to_string()];
        let sockets = ["/tmp/hw.sock".to_string()];
        let refine = RefineArgs {
            protected: &protected,
            sockets: &sockets,
        };
        let args = refine_launch_args();
        assert_eq!(
            spec.refine_command(&args, &refine).unwrap(),
            format!(
                "command claude {READ_ONLY_CLAUDE} --allowedTools 'Bash(hw task propose:*)' --append-system-prompt 'Regla' --model opus --effort high 'Refina esto'"
            )
        );

        let sin_permiso = LaunchArgs {
            allow_task_commands: false,
            ..args
        };
        assert_eq!(
            spec.refine_command(&sin_permiso, &refine).unwrap(),
            format!(
                "command claude {READ_ONLY_CLAUDE} --append-system-prompt 'Regla' --model opus --effort high 'Refina esto'"
            )
        );

        let sin_opciones = LaunchArgs {
            prompt: Some("Refina esto"),
            allow_task_commands: true,
            ..LaunchArgs::default()
        };
        assert_eq!(
            spec.refine_command(&sin_opciones, &refine).unwrap(),
            format!("command claude {READ_ONLY_CLAUDE} 'Refina esto'")
        );
    }

    #[test]
    fn retomar_al_refinador_conserva_el_modo_de_solo_lectura() {
        let spec = bundled_claude();
        let protected = ["/tmp/repo".to_string(), "/tmp/git".to_string()];
        let sockets = ["/tmp/hw.sock".to_string()];
        let refine = RefineArgs {
            protected: &protected,
            sockets: &sockets,
        };
        let args = refine_launch_args();
        assert_eq!(
            spec.resume_refine_command(VALID_ID, &args, &refine)
                .unwrap(),
            format!(
                "command claude --resume {VALID_ID} {READ_ONLY_CLAUDE} --allowedTools 'Bash(hw task propose:*)' --append-system-prompt 'Regla' --model opus --effort high"
            )
        );
        assert_eq!(
            spec.resume_refine_command("abc; rm -rf /", &args, &refine),
            None
        );
        let sin_resume = LaunchSpec {
            resume: Vec::new(),
            ..spec
        };
        assert_eq!(
            sin_resume.resume_refine_command(VALID_ID, &args, &refine),
            None
        );
    }

    fn shell_words(command: &str) -> Vec<String> {
        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("printf '%s\\0' {command}"))
            .output()
            .unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        text.split_terminator('\0').map(str::to_string).collect()
    }

    #[test]
    fn los_ajustes_del_refinador_escapan_cualquier_ruta() {
        let protected = [
            r#"/tmp/it's "mi" árbol\x $(id) {sockets}"#.to_string(),
            "/tmp/{protected}".to_string(),
        ];
        let sockets = ["/tmp/señal {protected}/hw.sock".to_string()];
        let refine = RefineArgs {
            protected: &protected,
            sockets: &sockets,
        };
        let command = bundled_claude()
            .refine_command(&refine_launch_args(), &refine)
            .unwrap();
        let words = shell_words(&command);
        let index = words.iter().position(|w| w == "--settings").unwrap();
        let settings: Value = serde_json::from_str(&words[index + 1]).unwrap();
        assert_eq!(
            settings,
            serde_json::json!({
                "sandbox": {
                    "enabled": true,
                    "failIfUnavailable": true,
                    "autoAllowBashIfSandboxed": false,
                    "allowUnsandboxedCommands": false,
                    "network": { "allowUnixSockets": sockets },
                    "filesystem": { "denyWrite": protected },
                }
            })
        );
        assert_eq!(words.last().unwrap(), "Refina esto");
    }

    #[test]
    fn solo_el_refinador_evita_los_alias_del_shell() {
        let protected = ["/tmp/repo".to_string()];
        let refine = RefineArgs {
            protected: &protected,
            sockets: &[],
        };
        let args = refine_launch_args();
        let refiner = |spec: &LaunchSpec| {
            [
                spec.refine_command(&args, &refine).unwrap(),
                spec.resume_refine_command(VALID_ID, &args, &refine)
                    .unwrap(),
            ]
        };
        let normal = |spec: &LaunchSpec| {
            [
                spec.start_command(&args),
                spec.resume_command(VALID_ID, &args).unwrap(),
            ]
        };

        let spec = bundled_claude();
        for command in refiner(&spec) {
            assert!(command.starts_with("command claude "), "{command}");
        }
        for command in normal(&spec) {
            assert!(command.starts_with("claude "), "{command}");
        }

        let with_env = LaunchSpec {
            env: BTreeMap::from([("MODO".to_string(), "uno".to_string())]),
            ..spec
        };
        for command in refiner(&with_env).into_iter().chain(normal(&with_env)) {
            assert!(command.starts_with("env MODO='uno' claude "), "{command}");
        }
    }

    #[test]
    fn el_refinador_no_sigue_sin_sandbox_ni_ejecuta_comandos_sin_preguntar() {
        let refine = bundled_claude().refine.unwrap();
        let settings: Value =
            serde_json::from_str(&refine.fill_settings(r#"["/tmp/repo"]"#, "[]")).unwrap();
        let sandbox = &settings["sandbox"];
        assert_eq!(sandbox["failIfUnavailable"], Value::Bool(true));
        assert_eq!(sandbox["autoAllowBashIfSandboxed"], Value::Bool(false));
    }

    #[test]
    fn no_arma_el_comando_si_faltan_las_protecciones() {
        let spec = bundled_claude();
        let args = refine_launch_args();
        let vacio = RefineArgs::default();
        assert_eq!(spec.refine_command(&args, &vacio), None);
        assert_eq!(spec.resume_refine_command(VALID_ID, &args, &vacio), None);

        let protected = ["/tmp/repo".to_string()];
        let refine = RefineArgs {
            protected: &protected,
            sockets: &[],
        };
        assert!(spec.refine_command(&args, &refine).is_some());

        for (refine_args, settings) in [
            (Vec::new(), ""),
            (vec!["{settings}".to_string()], r#"{"deny":"{protected}"}"#),
        ] {
            let roto = LaunchSpec {
                refine: Some(RefineSpec {
                    args: refine_args,
                    settings: settings.into(),
                    allow: Vec::new(),
                }),
                ..spec.clone()
            };
            assert_eq!(roto.refine_command(&args, &refine), None);
        }
    }

    #[test]
    fn valida_errores_del_modo_de_refinado() {
        let error = |args: &[&str], settings: &str| {
            LaunchSpec {
                refine: Some(RefineSpec {
                    args: args.iter().map(|a| a.to_string()).collect(),
                    settings: settings.into(),
                    allow: Vec::new(),
                }),
                ..claude_spec()
            }
            .validate()
        };
        assert_eq!(error(&["--read-only"], ""), Ok(()));
        assert_eq!(
            error(
                &["--settings={settings}"],
                r#"{"a":{protected},"b":{sockets}}"#
            ),
            Ok(())
        );
        assert_eq!(
            error(&[], ""),
            Err("launch.refine.args no puede estar vacío".into())
        );
        assert_eq!(
            error(&["--read-only"], "{}"),
            Err("launch.refine.args debe incluir {settings}".into())
        );
        assert_eq!(
            error(&["--settings", "{settings}"], "  "),
            Err("launch.refine.settings no puede estar vacío".into())
        );
        assert!(
            error(&["--settings", "{settings}"], r#"{"a":{otro}}"#)
                .unwrap_err()
                .starts_with("launch.refine.settings no es JSON válido")
        );
    }

    fn claude_review_spec() -> LaunchSpec {
        let mut env = BTreeMap::new();
        env.insert("EXTRA_ENV".into(), "ignorado".into());
        LaunchSpec {
            env,
            args: vec!["--ignorado".into()],
            note: "Nota ignorada".into(),
            review: Some(ReviewSpec {
                args: vec![
                    "-p".into(),
                    "{prompt}".into(),
                    "--append-system-prompt".into(),
                    "{instructions}".into(),
                    "--output-format".into(),
                    "json".into(),
                    "--json-schema".into(),
                    "{schema}".into(),
                    "--permission-mode".into(),
                    "dontAsk".into(),
                    "--strict-mcp-config".into(),
                    "--no-session-persistence".into(),
                    "--settings".into(),
                    "{settings}".into(),
                    "--disallowedTools".into(),
                    "Edit".into(),
                    "Write".into(),
                    "NotebookEdit".into(),
                ],
                settings: r#"{"sandbox":{"enabled":true,"failIfUnavailable":true,"autoAllowBashIfSandboxed":true,"allowUnsandboxedCommands":false}}"#.into(),
                permissions: String::new(),
            }),
            ..claude_spec()
        }
    }

    fn antigravity_review_spec() -> LaunchSpec {
        LaunchSpec {
            command: "agy".into(),
            env: BTreeMap::new(),
            integration: String::new(),
            args: vec!["--ignorado".into()],
            allow: vec!["--ignorado".into()],
            permissions: None,
            instructions: Vec::new(),
            note: "Nota ignorada".into(),
            model: vec!["--model".into(), "{model}".into()],
            effort: vec!["--effort".into(), "{effort}".into()],
            efforts: vec![
                "none".into(),
                "low".into(),
                "medium".into(),
                "high".into(),
                "xhigh".into(),
                "max".into(),
            ],
            warning: String::new(),
            prompt: vec!["-i".into(), "{prompt}".into()],
            resume: vec!["--conversation".into(), "{session}".into()],
            refine: None,
            review: Some(ReviewSpec {
                args: vec![
                    "-p".into(),
                    "{instructions}\n\n{prompt}".into(),
                    "--no-server".into(),
                    "--sandbox".into(),
                    "--mode".into(),
                    "accept-edits".into(),
                    "--output-format".into(),
                    "json".into(),
                    "--json-schema".into(),
                    "{schema}".into(),
                    "--settings".into(),
                    "{settings}".into(),
                    "--print-timeout".into(),
                    "15m".into(),
                ],
                settings: r#"{"toolPermission":"proceed-in-sandbox","permissions":{permissions}}"#
                    .into(),
                permissions: "~/.gemini/antigravity-cli/settings.json".into(),
            }),
        }
    }

    #[test]
    fn review_command_de_claude_y_antigravity() {
        let claude = claude_review_spec();
        let agy = antigravity_review_spec();
        assert_eq!(claude.validate(), Ok(()));
        assert_eq!(agy.validate(), Ok(()));
        assert!(claude.can_review());
        assert!(agy.can_review());
        assert!(!claude_spec().can_review());
        assert!(
            !LaunchSpec {
                review: Some(ReviewSpec {
                    args: Vec::new(),
                    settings: String::new(),
                    permissions: String::new(),
                }),
                ..claude_spec()
            }
            .can_review()
        );

        let prompt = "it's \"raro\"\nlinea 2 $HOME {schema}";
        let instructions = "Revisa {prompt}";
        let schema = r#"{"type":"object"}"#;
        let claude_settings = r#"{"sandbox":{"enabled":true,"failIfUnavailable":true,"autoAllowBashIfSandboxed":true,"allowUnsandboxedCommands":false}}"#;

        let (prog, argv) = claude
            .review_command(&ReviewArgs {
                model: " opus ",
                effort: " high ",
                instructions,
                prompt,
                schema,
                permissions: "",
            })
            .unwrap();
        assert_eq!(prog, "claude");
        assert_eq!(
            argv,
            vec![
                "--model",
                "opus",
                "--effort",
                "high",
                "-p",
                prompt,
                "--append-system-prompt",
                instructions,
                "--output-format",
                "json",
                "--json-schema",
                schema,
                "--permission-mode",
                "dontAsk",
                "--strict-mcp-config",
                "--no-session-persistence",
                "--settings",
                claude_settings,
                "--disallowedTools",
                "Edit",
                "Write",
                "NotebookEdit",
            ]
        );

        let (prog_sin, argv_sin) = claude
            .review_command(&ReviewArgs {
                model: "   ",
                effort: "",
                instructions,
                prompt,
                schema,
                permissions: "",
            })
            .unwrap();
        assert_eq!(prog_sin, "claude");
        assert_eq!(argv_sin[0], "-p");
        assert_eq!(argv_sin[1], prompt);
        assert_eq!(argv_sin.len(), 18);

        let perms = r#"{"allow":[],"deny":["command(rm -rf)"]}"#;
        let agy_settings =
            format!(r#"{{"toolPermission":"proceed-in-sandbox","permissions":{perms}}}"#);
        let (prog_agy, argv_agy) = agy
            .review_command(&ReviewArgs {
                model: "gemini-3-pro",
                effort: "xhigh",
                instructions,
                prompt,
                schema,
                permissions: perms,
            })
            .unwrap();
        assert_eq!(prog_agy, "agy");
        assert_eq!(
            argv_agy,
            vec![
                "--model",
                "gemini-3-pro",
                "--effort",
                "xhigh",
                "-p",
                &format!("{instructions}\n\n{prompt}"),
                "--no-server",
                "--sandbox",
                "--mode",
                "accept-edits",
                "--output-format",
                "json",
                "--json-schema",
                schema,
                "--settings",
                &agy_settings,
                "--print-timeout",
                "15m",
            ]
        );

        let (prog_agy_sin, argv_agy_sin) = agy
            .review_command(&ReviewArgs {
                model: "",
                effort: "  ",
                instructions,
                prompt,
                schema,
                permissions: r#"{"allow":[]}"#,
            })
            .unwrap();
        assert_eq!(prog_agy_sin, "agy");
        assert_eq!(argv_agy_sin[0], "-p");
        assert_eq!(argv_agy_sin[1], format!("{instructions}\n\n{prompt}"));

        assert_eq!(
            agy.review_command(&ReviewArgs {
                instructions,
                prompt,
                schema,
                permissions: "",
                ..ReviewArgs::default()
            }),
            None
        );
        assert_eq!(claude_spec().review_command(&ReviewArgs::default()), None);
    }

    #[test]
    fn review_command_rechaza_comando_con_espacios() {
        let base = claude_review_spec();
        let review_args = ReviewArgs {
            instructions: "Regla",
            prompt: "Diff",
            schema: "{}",
            ..ReviewArgs::default()
        };

        let con_espacios = LaunchSpec {
            command: "env claude".into(),
            ..base.clone()
        };
        assert_eq!(con_espacios.review_command(&review_args), None);

        let vacio = LaunchSpec {
            command: "   ".into(),
            ..base.clone()
        };
        assert_eq!(vacio.review_command(&review_args), None);

        let con_bordes = LaunchSpec {
            command: "  claude  ".into(),
            ..base
        };
        assert_eq!(con_bordes.review_command(&review_args).unwrap().0, "claude");
    }

    #[test]
    fn valida_errores_del_modo_de_revision() {
        let error = |args: &[&str], settings: &str, permissions: &str| {
            LaunchSpec {
                review: Some(ReviewSpec {
                    args: args.iter().map(|a| a.to_string()).collect(),
                    settings: settings.into(),
                    permissions: permissions.into(),
                }),
                ..claude_spec()
            }
            .validate()
        };

        assert_eq!(
            error(&["{instructions}", "{prompt}", "{schema}"], "", ""),
            Ok(())
        );
        assert_eq!(
            error(
                &["{instructions}", "{prompt}", "{schema}", "{settings}"],
                r#"{"sandbox":true}"#,
                ""
            ),
            Ok(())
        );
        assert_eq!(
            error(
                &["{instructions}\n\n{prompt}", "{schema}", "{settings}"],
                r#"{"permissions":{permissions}}"#,
                "~/.config/agente/settings.json"
            ),
            Ok(())
        );
        assert_eq!(
            error(&[], "", ""),
            Err("launch.review.args no puede estar vacío".into())
        );
        assert_eq!(
            error(&["{instructions}", "{schema}"], "", ""),
            Err("launch.review.args debe incluir {prompt}".into())
        );
        assert_eq!(
            error(&["{prompt}", "{schema}"], "", ""),
            Err("launch.review.args debe incluir {instructions}".into())
        );
        assert_eq!(
            error(&["{prompt}", "{instructions}"], "", ""),
            Err("launch.review.args debe incluir {schema}".into())
        );
        assert_eq!(
            error(&["{prompt}", "{instructions}", "{schema}"], "{}", ""),
            Err("launch.review.args debe incluir {settings}".into())
        );
        assert_eq!(
            error(
                &["{prompt}", "{instructions}", "{schema}", "{settings}"],
                "   ",
                ""
            ),
            Err("launch.review.settings no puede estar vacío".into())
        );
        assert!(
            error(
                &["{prompt}", "{instructions}", "{schema}", "{settings}"],
                r#"{"a":{otro}}"#,
                ""
            )
            .unwrap_err()
            .starts_with("launch.review.settings no es JSON válido")
        );
        assert_eq!(
            error(
                &["{prompt}", "{instructions}", "{schema}", "{settings}"],
                r#"{"permissions":{permissions}}"#,
                "  "
            ),
            Err("launch.review.permissions no puede estar vacío".into())
        );
    }

    #[test]
    fn review_permissions_vacia_allow_conserva_el_resto_y_rechaza_invalidos() {
        assert_eq!(
            serde_json::from_str::<Value>(&review_permissions(None).unwrap()).unwrap(),
            serde_json::json!({ "allow": [] })
        );

        assert_eq!(
            serde_json::from_str::<Value>(
                &review_permissions(Some(r#"{"theme":"dark","model":"pro"}"#)).unwrap()
            )
            .unwrap(),
            serde_json::json!({ "allow": [] })
        );

        let completo = review_permissions(Some(
            r#"{
                "theme": "dark",
                "permissions": {
                    "allow": ["command(git status)", "command(cargo test)"],
                    "deny": ["command(rm -rf)", "command(git push)"],
                    "ask": ["command(curl)", "command(ssh)"],
                    "desconocida": {"modo": "estricto"}
                }
            }"#,
        ))
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&completo).unwrap(),
            serde_json::json!({
                "allow": [],
                "deny": ["command(rm -rf)", "command(git push)"],
                "ask": ["command(curl)", "command(ssh)"],
                "desconocida": {"modo": "estricto"}
            })
        );

        assert_eq!(review_permissions(Some("{no es json")), None);
        assert_eq!(review_permissions(Some("[]")), None);
        assert_eq!(review_permissions(Some(r#"{"permissions": ["a"]}"#)), None);
    }
}
