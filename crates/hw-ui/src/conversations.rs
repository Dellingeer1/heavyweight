use std::path::Path;

use hw_core::config::Config;
use hw_core::resume::ResumeInfo;
use hw_core::{
    Conversation, LaunchArgs, LaunchSpec, LaunchSpecs, PaneId, Profile, Task, TaskId, git, paths,
};

use crate::App;
use crate::task_launch::{
    hw_binary, prepare_integration, prepare_permissions, resolve_profile, split_profile,
};

pub(crate) fn conversation_profile(
    cfg: &Config,
    specs: &LaunchSpecs,
    conv: &Conversation,
    task_profile: Option<&str>,
) -> Profile {
    if let Some(name) = conv.profile.as_deref()
        && let Some(profile) = cfg.profile(name)
        && profile.agent == conv.agent
    {
        return split_profile(profile, specs);
    }
    let task_resolved = resolve_profile(cfg, specs, task_profile);
    if task_resolved.agent == conv.agent {
        return task_resolved;
    }
    Profile {
        agent: conv.agent.clone(),
        model: String::new(),
        effort: String::new(),
        args: String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_resume_command(
    agent: &str,
    spec: &LaunchSpec,
    session: &str,
    profile: Option<&Profile>,
    instructions: Option<&str>,
    allow_task_commands: bool,
    permissions_dir: &Path,
    hw: &str,
) -> Option<String> {
    if !spec.can_resume() || !hw_core::resume::is_session_id(session) {
        return None;
    }
    let permissions = instructions
        .and_then(|_| prepare_permissions(agent, spec, allow_task_commands, permissions_dir));
    let integration = prepare_integration(spec, permissions_dir);
    spec.resume_command(
        session,
        &LaunchArgs {
            model: profile.map_or("", |p| p.model.as_str()),
            effort: profile.map_or("", |p| p.effort.as_str()),
            extra: profile.map_or("", |p| p.args.as_str()),
            instructions,
            allow_task_commands,
            permissions: permissions.as_deref().and_then(|p| p.to_str()),
            integration: integration.as_deref().and_then(|p| p.to_str()),
            hw,
            ..LaunchArgs::default()
        },
    )
}

impl App {
    pub(crate) fn conversation_pane(
        &self,
        task: &Task,
        agent: &str,
        session: &str,
    ) -> Option<PaneId> {
        for tab in &task.tabs {
            for pane in tab.pane_ids() {
                if self.launches.is_resuming(pane, agent, session)
                    || tab
                        .panes
                        .get(&pane)
                        .and_then(|m| m.resume.as_ref())
                        .is_some_and(|r| r.agent == agent && r.session == session)
                {
                    return Some(pane);
                }
            }
        }
        None
    }

    pub(crate) fn resume_conversation(&mut self, id: TaskId, agent: &str, session: &str) -> bool {
        let Some(task) = self.session.task(id) else {
            return false;
        };
        if let Some(pane) = self.conversation_pane(task, agent, session) {
            self.session.focus_pane(pane);
            self.after_layout_change();
            return true;
        }
        if task.is_closed() {
            self.toast("La tarea ya está terminada");
            return false;
        }
        let Some(conv) = task
            .conversations
            .iter()
            .find(|c| c.agent == agent && c.session == session)
            .cloned()
        else {
            return false;
        };
        if conv.refine {
            return self.resume_refiner(id, &conv);
        }
        let instructions = git::task_instructions(task.use_worktree, task.kind);
        let task_profile = task.profile.clone();

        if let Err(reason) = self.task_active_workdir(id) {
            self.toast(reason);
            return false;
        }
        if !conv.cwd.is_dir() {
            self.toast("La carpeta de la conversación ya no existe");
            return false;
        }
        let Some(spec) = self
            .launch_specs
            .get(&conv.agent)
            .filter(|s| s.can_resume())
        else {
            self.toast(format!(
                "Heavyweight no sabe retomar conversaciones de {}",
                hw_core::agent::display_name(&conv.agent)
            ));
            return false;
        };
        let profile = conversation_profile(
            &self.config,
            &self.launch_specs,
            &conv,
            task_profile.as_deref(),
        );
        let hw = hw_binary();
        let Some(cmd) = build_resume_command(
            &conv.agent,
            spec,
            &conv.session,
            Some(&profile),
            Some(&instructions),
            self.config.tasks.allow_task_commands,
            &paths::integrations_dir(),
            &hw,
        ) else {
            return false;
        };
        let Some(pane) = self.session.add_task_tab(id, conv.cwd.clone()) else {
            return false;
        };
        self.launches.set_first_command(pane, cmd);
        if let Some(info) = ResumeInfo::new(&conv.agent, &conv.session, conv.cwd) {
            self.launches.set_resuming(pane, info);
        }
        self.schedule_save();
        self.after_layout_change();
        true
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const VALID_ID: &str = "550e8400-e29b-41d4-a716-446655440000";

    fn claude_spec() -> LaunchSpec {
        LaunchSpec {
            command: "claude".into(),
            env: std::collections::BTreeMap::new(),
            integration: String::new(),
            args: Vec::new(),
            allow: vec!["--allowedTools".into(), "Bash(hw task pr:*)".into()],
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

    fn specs_con_claude() -> LaunchSpecs {
        let mut specs = LaunchSpecs::new();
        specs.insert("claude".into(), claude_spec());
        specs
    }

    fn conv(agent: &str, profile: Option<&str>) -> Conversation {
        Conversation {
            agent: agent.into(),
            session: VALID_ID.into(),
            cwd: PathBuf::from("/tmp/proyecto"),
            profile: profile.map(str::to_string),
            started: 1,
            last_used: 2,
            refine: false,
        }
    }

    #[test]
    fn conversation_profile_usa_perfil_propio_si_existe_y_coincide_el_agente() {
        let mut cfg = Config::default();
        cfg.profiles.insert(
            "rapido".into(),
            Profile {
                agent: "claude".into(),
                model: String::new(),
                effort: String::new(),
                args: "--model sonnet --effort low --verbose".into(),
            },
        );
        cfg.profiles.insert(
            "tarea".into(),
            Profile {
                agent: "claude".into(),
                model: "opus".into(),
                effort: "high".into(),
                args: String::new(),
            },
        );
        let specs = specs_con_claude();
        let c = conv("claude", Some("rapido"));

        assert_eq!(
            conversation_profile(&cfg, &specs, &c, Some("tarea")),
            Profile {
                agent: "claude".into(),
                model: "sonnet".into(),
                effort: "low".into(),
                args: "--verbose".into(),
            }
        );
    }

    #[test]
    fn conversation_profile_usa_el_de_la_tarea_si_el_suyo_falta_o_fue_borrado() {
        let mut cfg = Config::default();
        cfg.profiles.insert(
            "tarea".into(),
            Profile {
                agent: "claude".into(),
                model: "opus".into(),
                effort: "high".into(),
                args: "--verbose".into(),
            },
        );
        let specs = specs_con_claude();

        for perfil in [None, Some("borrado")] {
            let c = conv("claude", perfil);
            assert_eq!(
                conversation_profile(&cfg, &specs, &c, Some("tarea")),
                Profile {
                    agent: "claude".into(),
                    model: "opus".into(),
                    effort: "high".into(),
                    args: "--verbose".into(),
                }
            );
        }
    }

    #[test]
    fn conversation_profile_ignora_perfil_que_cambio_de_agente() {
        let mut cfg = Config::default();
        cfg.profiles.insert(
            "cambiado".into(),
            Profile {
                agent: "codex".into(),
                model: "gpt-5".into(),
                effort: "high".into(),
                args: "--full-auto".into(),
            },
        );
        cfg.profiles.insert(
            "tarea".into(),
            Profile {
                agent: "claude".into(),
                model: "opus".into(),
                effort: String::new(),
                args: String::new(),
            },
        );
        let specs = specs_con_claude();
        let c = conv("claude", Some("cambiado"));

        assert_eq!(
            conversation_profile(&cfg, &specs, &c, Some("tarea")),
            Profile {
                agent: "claude".into(),
                model: "opus".into(),
                effort: String::new(),
                args: String::new(),
            }
        );
    }

    #[test]
    fn conversation_profile_devuelve_vacio_si_ningun_perfil_es_del_mismo_agente() {
        let mut cfg = Config::default();
        cfg.profiles.insert(
            "cambiado".into(),
            Profile {
                agent: "claude".into(),
                model: "opus".into(),
                effort: "high".into(),
                args: "--verbose".into(),
            },
        );
        let specs = specs_con_claude();
        let c = conv("codex", Some("cambiado"));

        assert_eq!(
            conversation_profile(&cfg, &specs, &c, Some("cambiado")),
            Profile {
                agent: "codex".into(),
                model: String::new(),
                effort: String::new(),
                args: String::new(),
            }
        );
    }

    #[test]
    fn build_resume_command_arma_comando_con_perfil_e_instrucciones() {
        let spec = claude_spec();
        let profile = Profile {
            agent: "claude".into(),
            model: "sonnet".into(),
            effort: "low".into(),
            args: "--verbose".into(),
        };
        let cmd = build_resume_command(
            "claude",
            &spec,
            VALID_ID,
            Some(&profile),
            Some("Regla"),
            true,
            Path::new("/tmp"),
            "",
        );
        assert_eq!(
            cmd.as_deref(),
            Some(
                "claude --resume 550e8400-e29b-41d4-a716-446655440000 --allowedTools 'Bash(hw task pr:*)' --append-system-prompt 'Regla' --model sonnet --effort low --verbose"
            )
        );
    }

    #[test]
    fn build_resume_command_prepara_integracion_para_opencode() {
        let dir = std::env::temp_dir().join(format!("hw-conv-opencode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let specs = hw_term::agents::Registry::bundled().launch_specs();
        let spec = specs.get("opencode").unwrap();
        let profile = Profile {
            agent: "opencode".into(),
            model: "anthropic/claude-sonnet-4-5".into(),
            effort: String::new(),
            args: String::new(),
        };
        let cmd = build_resume_command(
            "opencode",
            spec,
            "ses_01a2B3c4D5e6F7g8H9",
            Some(&profile),
            Some("Regla"),
            true,
            &dir,
            "/opt/hw",
        );
        let plugin = dir.join("opencode.js");
        assert!(plugin.is_file());
        assert_eq!(
            cmd.as_deref(),
            Some(
                format!(
                    "env HEAVYWEIGHT_BIN='/opt/hw' HEAVYWEIGHT_INSTRUCTIONS='Regla' OPENCODE_CONFIG_CONTENT='{{\"plugin\":[\"file://{}\"]}}' opencode --session ses_01a2B3c4D5e6F7g8H9 --model anthropic/claude-sonnet-4-5",
                    plugin.display()
                )
                .as_str()
            )
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
