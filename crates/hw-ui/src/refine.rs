use std::path::{Path, PathBuf};
use std::time::Instant;

use hw_core::config::Config;
use hw_core::refine::{REFINE_INSTRUCTIONS, protected_paths, refine_prompt};
use hw_core::resume::ResumeInfo;
use hw_core::{
    Conversation, LaunchArgs, LaunchSpec, LaunchSpecs, PaneId, Profile, RefineArgs, Session, Task,
    TaskId, WorkspaceView, agent, paths,
};

use crate::App;
use crate::close_guard::PendingClose;
use crate::task_close::NO_PROJECT_DIR;
use crate::task_launch::{hw_binary, prepare_integration, split_profile};
use crate::task_modal::can_edit_task;

const NO_READ_ONLY_MODE: &str =
    "No se pudo preparar el modo de solo lectura: el refinador no se abrió";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefinerStart<'a> {
    New(&'a str),
    Resume(&'a str),
}

struct Protection {
    protected: Vec<String>,
    sockets: Vec<String>,
}

fn can_refine(specs: &LaunchSpecs, agent: &str) -> bool {
    specs.get(agent).is_some_and(LaunchSpec::can_refine)
}

fn no_refiner_message(specs: &LaunchSpecs) -> String {
    let names: Vec<String> = specs
        .iter()
        .filter(|(_, spec)| spec.can_refine())
        .map(|(name, _)| agent::display_name(name))
        .collect();
    let message = "Ningún perfil usa un agente que pueda refinar";
    if names.is_empty() {
        message.into()
    } else {
        format!("{message} (sirven: {})", names.join(", "))
    }
}

fn socket_paths(socket: &Path) -> Vec<PathBuf> {
    let real = socket
        .parent()
        .and_then(|dir| dir.canonicalize().ok())
        .zip(socket.file_name())
        .map(|(dir, name)| dir.join(name))
        .filter(|real| real != socket);
    std::iter::once(socket.to_path_buf()).chain(real).collect()
}

fn utf8_paths(paths: Vec<PathBuf>) -> Option<Vec<String>> {
    paths
        .into_iter()
        .map(|path| path.into_os_string().into_string().ok())
        .collect()
}

fn protection(root: &Path, socket: &Path) -> Option<Protection> {
    if !root.is_dir() {
        return None;
    }
    Some(Protection {
        protected: utf8_paths(protected_paths(root))?,
        sockets: utf8_paths(socket_paths(socket))?,
    })
}

fn build_refiner_command(
    spec: &LaunchSpec,
    profile: &Profile,
    protection: &Protection,
    allow_task_commands: bool,
    integrations_dir: &Path,
    hw: &str,
    start: RefinerStart,
) -> Option<String> {
    if !spec.can_refine() {
        return None;
    }
    let integration = prepare_integration(spec, integrations_dir);
    let args = LaunchArgs {
        model: &profile.model,
        effort: &profile.effort,
        instructions: Some(REFINE_INSTRUCTIONS),
        allow_task_commands,
        integration: integration.as_deref().and_then(Path::to_str),
        hw,
        ..LaunchArgs::default()
    };
    let refine = RefineArgs {
        protected: &protection.protected,
        sockets: &protection.sockets,
    };
    match start {
        RefinerStart::New(prompt) => spec.refine_command(
            &LaunchArgs {
                prompt: Some(prompt),
                ..args
            },
            &refine,
        ),
        RefinerStart::Resume(session) => spec.resume_refine_command(session, &args, &refine),
    }
}

fn refiner_resume_profile(
    cfg: &Config,
    specs: &LaunchSpecs,
    agent: &str,
    used: Option<&str>,
) -> Profile {
    let refiner = cfg.refiner_profile_name(|agent| can_refine(specs, agent));
    [used, refiner.as_deref()]
        .into_iter()
        .flatten()
        .filter_map(|name| cfg.profile(name))
        .find(|profile| profile.agent == agent)
        .map(|profile| split_profile(profile, specs))
        .unwrap_or_else(|| Profile {
            agent: agent.to_string(),
            model: String::new(),
            effort: String::new(),
            args: String::new(),
        })
}

pub(crate) fn refiner_to_resume(
    session: &Session,
    pane: PaneId,
    info: &ResumeInfo,
) -> Option<TaskId> {
    session.refine_task_of_pane(pane).or_else(|| {
        session
            .workspaces
            .iter()
            .flat_map(|w| &w.tasks)
            .find(|task| task.tabs.iter().any(|tab| tab.tree.contains(pane)))
            .filter(|task| {
                task.conversations
                    .iter()
                    .any(|c| c.refine && c.agent == info.agent && c.session == info.session)
            })
            .map(|task| task.id)
    })
}

pub(crate) fn can_decide_proposal(task: &Task, busy: bool) -> bool {
    can_edit_task(task, busy) && task.proposal.is_some()
}

fn can_restore_original(task: &Task, busy: bool) -> bool {
    can_edit_task(task, busy) && task.original.is_some()
}

fn refiner_pane(task: &Task) -> Option<PaneId> {
    task.tabs
        .iter()
        .find(|tab| Some(tab.id) == task.refine_tab)
        .map(|tab| tab.focused)
}

impl App {
    pub(crate) fn refiner_profile_name(&self) -> Option<String> {
        self.config
            .refiner_profile_name(|agent| can_refine(&self.launch_specs, agent))
    }

    fn refiner_command(
        &self,
        profile: &Profile,
        root: &Path,
        start: RefinerStart,
    ) -> Option<String> {
        build_refiner_command(
            self.launch_specs.get(&profile.agent)?,
            profile,
            &protection(root, &paths::socket_path())?,
            self.config.tasks.allow_task_commands,
            &paths::integrations_dir(),
            &hw_binary(),
            start,
        )
    }

    pub(crate) fn refiner_resume_command(
        &self,
        id: TaskId,
        agent: &str,
        session: &str,
    ) -> Option<(PathBuf, String)> {
        let root = self.task_project_root(id)?;
        let used = self.session.task(id).and_then(|task| {
            task.conversations
                .iter()
                .find(|c| c.agent == agent && c.session == session)
                .and_then(|c| c.profile.as_deref())
        });
        let profile = refiner_resume_profile(&self.config, &self.launch_specs, agent, used);
        let command = self.refiner_command(&profile, &root, RefinerStart::Resume(session))?;
        Some((root, command))
    }

    fn show_open_refiner(&mut self, id: TaskId) -> bool {
        let Some(pane) = self.session.task(id).and_then(refiner_pane) else {
            return false;
        };
        self.session.focus_pane(pane);
        self.after_layout_change();
        true
    }

    pub(crate) fn refine_task(&mut self, id: TaskId) {
        if self.show_open_refiner(id) {
            return;
        }
        let Some((workspace, task)) = self
            .session
            .workspaces
            .iter()
            .find_map(|w| w.tasks.iter().find(|t| t.id == id).map(|t| (w, t)))
        else {
            return;
        };
        if !can_edit_task(task, self.task_busy(id)) {
            self.toast("Solo se pueden refinar tareas pendientes");
            return;
        }
        let workspace_id = workspace.id;
        let root = workspace.root.clone();
        let title = task.title.clone();
        let prompt = refine_prompt(&task.title, &task.description);
        if !root.is_dir() {
            self.toast(NO_PROJECT_DIR);
            return;
        }
        let Some(profile) = self
            .refiner_profile_name()
            .and_then(|name| self.config.profile(&name))
        else {
            self.toast(no_refiner_message(&self.launch_specs));
            return;
        };
        let profile = split_profile(profile, &self.launch_specs);
        let Some(command) = self.refiner_command(&profile, &root, RefinerStart::New(&prompt))
        else {
            self.toast(NO_READ_ONLY_MODE);
            return;
        };
        let Some(pane) = self.session.add_refine_tab(id, root) else {
            return;
        };
        self.launches.set_first_command(pane, command);
        let content = self.content_rect(self.main_rect());
        self.ensure_spawned(pane, content);
        if self.can_open_task_view(workspace_id, id) {
            self.session.set_view(WorkspaceView::Task(id));
        } else {
            self.toast(format!("Refinando: {title}"));
        }
        self.schedule_save();
        self.after_layout_change();
    }

    fn has_proposal_to_decide(&self, id: TaskId) -> bool {
        self.session
            .task(id)
            .is_some_and(|task| can_decide_proposal(task, self.task_busy(id)))
    }

    pub(crate) fn accept_proposal(&mut self, id: TaskId) {
        if self.has_proposal_to_decide(id)
            && self.session.task_mut(id).is_some_and(Task::accept_proposal)
        {
            self.toast("Propuesta aceptada");
            self.schedule_save();
            self.needs_redraw = true;
        }
    }

    pub(crate) fn request_discard_proposal(&mut self, id: TaskId, repeat: &str) {
        if !self.has_proposal_to_decide(id) {
            return;
        }
        let message = format!("{repeat} para descartar la propuesta");
        if self.confirm_refine_change(PendingClose::DiscardProposal(id), message)
            && let Some(task) = self.session.task_mut(id)
        {
            task.discard_proposal();
        }
    }

    pub(crate) fn request_restore_original(&mut self, id: TaskId, repeat: &str) {
        let busy = self.task_busy(id);
        if !self
            .session
            .task(id)
            .is_some_and(|task| can_restore_original(task, busy))
        {
            return;
        }
        let message = format!("{repeat} para volver al texto original y perder el refinado");
        if self.confirm_refine_change(PendingClose::RestoreOriginal(id), message)
            && let Some(task) = self.session.task_mut(id)
        {
            task.restore_original();
        }
    }

    fn confirm_refine_change(&mut self, change: PendingClose, message: String) -> bool {
        if !self.close_guard.confirm(change, Instant::now()) {
            self.toast(message);
            return false;
        }
        self.toast = None;
        self.schedule_save();
        self.needs_redraw = true;
        true
    }

    pub(crate) fn resume_refiner(&mut self, id: TaskId, conv: &Conversation) -> bool {
        if self.show_open_refiner(id) {
            self.toast("Ya hay un refinador abierto");
            return true;
        }
        if !self.task_project_root(id).is_some_and(|root| root.is_dir()) {
            self.toast(NO_PROJECT_DIR);
            return false;
        }
        let Some((root, command)) = self.refiner_resume_command(id, &conv.agent, &conv.session)
        else {
            self.toast(NO_READ_ONLY_MODE);
            return false;
        };
        let Some(pane) = self.session.add_refine_tab(id, root.clone()) else {
            return false;
        };
        self.launches.set_first_command(pane, command);
        if let Some(info) = ResumeInfo::new(&conv.agent, &conv.session, root) {
            self.launches.set_resuming(pane, info);
        }
        self.schedule_save();
        self.after_layout_change();
        true
    }
}

#[cfg(test)]
mod tests {
    use hw_core::TaskStatus;

    use super::*;

    const SESSION: &str = "550e8400-e29b-41d4-a716-446655440000";

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("hw-refinador-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir.canonicalize().unwrap())
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn bundled_specs() -> LaunchSpecs {
        hw_term::agents::Registry::bundled().launch_specs()
    }

    fn profile(agent: &str) -> Profile {
        Profile {
            agent: agent.into(),
            model: "opus".into(),
            effort: "high".into(),
            args: "--dangerously-skip-permissions".into(),
        }
    }

    fn command(agent: &str, root: &Path, allow: bool, start: RefinerStart) -> Option<String> {
        build_refiner_command(
            &bundled_specs()[agent],
            &profile(agent),
            &protection(root, Path::new("/no-existe/hw.sock"))?,
            allow,
            root,
            "/opt/hw",
            start,
        )
    }

    #[test]
    fn abrir_y_retomar_al_refinador_van_siempre_en_solo_lectura() {
        let root = TempDir::new("comando");
        let prompt = refine_prompt("Arreglar X", "Con detalle");
        let protected = format!(r#""denyWrite":["{}"]"#, root.0.display());
        let new = RefinerStart::New(&prompt);
        let resume = RefinerStart::Resume(SESSION);
        for start in [new, resume] {
            for allow in [true, false] {
                let text = command("claude", &root.0, allow, start).unwrap();
                assert!(text.contains("--permission-mode plan"));
                assert!(text.contains("--disallowedTools Edit Write NotebookEdit ExitPlanMode"));
                assert!(text.contains(&protected), "{text}");
                assert!(text.contains("--model opus --effort high"));
                assert!(!text.contains("--dangerously-skip-permissions"));
                assert_eq!(text.contains("Bash(hw task propose:*)"), allow);
                assert_eq!(text.contains("Refina esta tarea:"), start == new);
                assert_eq!(
                    text.contains(&format!("--resume {SESSION}")),
                    start == resume
                );
            }
        }
    }

    #[test]
    fn sin_modo_de_solo_lectura_no_hay_comando() {
        let root = TempDir::new("sin-comando");
        for start in [RefinerStart::New("hola"), RefinerStart::Resume(SESSION)] {
            assert_eq!(command("codex", &root.0, true, start), None);
            assert_eq!(
                command("claude", &root.0.join("no-existe"), true, start),
                None
            );
        }
        let invalid = RefinerStart::Resume("abc; rm -rf /");
        assert_eq!(command("claude", &root.0, true, invalid), None);
    }

    #[test]
    fn el_aviso_nombra_a_los_agentes_que_pueden_refinar() {
        let mut specs = bundled_specs();
        let one = "Ningún perfil usa un agente que pueda refinar (sirven: Claude)";
        assert_eq!(no_refiner_message(&specs), one);

        let refine = specs["claude"].refine.clone();
        specs.get_mut("opencode").unwrap().refine = refine;
        assert_eq!(
            no_refiner_message(&specs),
            "Ningún perfil usa un agente que pueda refinar (sirven: Claude, OpenCode)"
        );

        specs.retain(|name, _| name == "codex");
        assert_eq!(
            no_refiner_message(&specs),
            "Ningún perfil usa un agente que pueda refinar"
        );
    }

    #[test]
    fn el_socket_lleva_tambien_su_ruta_real_si_la_carpeta_es_un_enlace() {
        let dir = TempDir::new("socket");
        let real = dir.0.join("real");
        let link = dir.0.join("enlace");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(
            socket_paths(&link.join("hw.sock")),
            [link.join("hw.sock"), real.join("hw.sock")]
        );
        assert_eq!(socket_paths(&real.join("hw.sock")), [real.join("hw.sock")]);
        let missing = dir.0.join("no-existe/hw.sock");
        assert_eq!(socket_paths(&missing), [missing]);
    }

    #[test]
    fn el_perfil_para_retomar_es_el_usado_el_del_refinador_o_solo_el_agente() {
        let cfg = Config::parse(
            r#"
[profiles.rapido]
agent = "claude"
model = "haiku"
[profiles.lento]
agent = "claude"
args = "--model opus --verbose"
[profiles.otro]
agent = "codex"
[roles]
refiner = "rapido"
"#,
        )
        .unwrap();
        let specs = bundled_specs();
        let model = |agent: &str, used: Option<&str>| {
            let profile = refiner_resume_profile(&cfg, &specs, agent, used);
            assert_eq!(profile.agent, agent);
            profile.model
        };
        assert_eq!(model("claude", Some("lento")), "opus");
        for used in [None, Some("otro"), Some("borrado")] {
            assert_eq!(model("claude", used), "haiku");
        }
        assert_eq!(model("opencode", None), "");
    }

    #[test]
    fn solo_se_decide_o_restaura_en_una_pendiente_sin_operacion_en_curso() {
        let mut task = Task::new(TaskId(1), "t".into(), String::new(), 1);
        assert!(!can_decide_proposal(&task, false));
        assert!(!can_restore_original(&task, false));
        task.original = Some("antes".into());
        task.proposal = Some(hw_core::Proposal::new("qué", "", &[], 1).unwrap());
        assert!(can_decide_proposal(&task, false));
        assert!(!can_decide_proposal(&task, true));
        assert!(can_restore_original(&task, false));
        assert!(!can_restore_original(&task, true));
        for status in [TaskStatus::Active, TaskStatus::WithPr, TaskStatus::Closed] {
            task.status = status;
            assert!(!can_decide_proposal(&task, false));
            assert!(!can_restore_original(&task, false));
        }
    }

    #[test]
    fn un_pane_se_retoma_como_refinador_por_su_tab_o_por_su_conversacion() {
        let mut s = Session::new();
        s.add_workspace("/tmp/repo".into());
        let id = s.add_task("t".into(), String::new(), 1).unwrap();
        s.set_view(WorkspaceView::Task(id));
        let refiner = s.add_refine_tab(id, "/tmp/repo".into()).unwrap();
        let split = s
            .split_focused(hw_core::SplitDir::Horizontal, "/tmp/repo".into())
            .unwrap();
        s.task_mut(id).unwrap().status = TaskStatus::Active;
        let agent = s.add_task_tab(id, "/tmp/wt".into()).unwrap();

        let info = |agent: &str, session: &str| {
            ResumeInfo::new(agent, session, PathBuf::from("/tmp/repo")).unwrap()
        };
        let refined = info("claude", SESSION);
        let normal = info("claude", "550e8400-e29b-41d4-a716-446655440001");
        let task = s.task_mut(id).unwrap();
        task.record_conversation(&refined, None, 1, true);
        task.record_conversation(&normal, None, 1, false);

        for pane in [refiner, split] {
            assert_eq!(refiner_to_resume(&s, pane, &normal), Some(id));
        }
        assert_eq!(refiner_to_resume(&s, agent, &normal), None);
        assert_eq!(refiner_to_resume(&s, agent, &refined), Some(id));
        assert_eq!(refiner_to_resume(&s, agent, &info("codex", SESSION)), None);
        assert_eq!(refiner_to_resume(&s, PaneId(9999), &refined), None);
    }
}
