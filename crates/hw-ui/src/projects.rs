use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use hw_core::project::{DEFAULT_TIMEOUT_SECS, ProjectsFile, VerifyCommand, suggested_commands};
use hw_core::recipe::{CheckKind, Diagnosis, Recipe, diagnose, load_recipes};

use crate::App;
use crate::session_io::mtime;

pub(crate) struct Projects {
    path: PathBuf,
    recipes_dir: PathBuf,
    file: ProjectsFile,
    mtime: Option<SystemTime>,
    error: Option<String>,
    recipes: Option<Vec<Recipe>>,
    diagnoses: HashMap<PathBuf, Diagnosis>,
}

impl Projects {
    pub(crate) fn load(path: PathBuf, recipes_dir: PathBuf) -> Self {
        let mtime = mtime(&path);
        let (file, error) = match ProjectsFile::load(&path) {
            Ok(file) => (file, None),
            Err(err) => (ProjectsFile::default(), Some(err)),
        };
        Self {
            path,
            recipes_dir,
            file,
            mtime,
            error,
            recipes: None,
            diagnoses: HashMap::new(),
        }
    }

    pub(crate) fn reload_if_changed(&mut self) -> bool {
        let current = mtime(&self.path);
        if current == self.mtime {
            return false;
        }
        self.mtime = current;
        match ProjectsFile::load(&self.path) {
            Ok(file) => {
                self.file = file;
                self.error = None;
            }
            Err(err) => {
                self.file = ProjectsFile::default();
                self.error = Some(err);
            }
        }
        true
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn error_notice(&self) -> Option<String> {
        let summary = crate::settings::config_error_summary(self.error.as_deref()?);
        Some(format!("projects.toml inválido: {summary}"))
    }

    pub(crate) fn commands(&self, root: &Path) -> Option<&[VerifyCommand]> {
        if self.error.is_some() {
            return None;
        }
        self.file.commands(root)
    }

    pub(crate) fn save_commands(
        &mut self,
        root: &Path,
        commands: Vec<VerifyCommand>,
    ) -> Result<(), String> {
        self.reload_if_changed();
        if let Some(err) = &self.error {
            return Err(err.clone());
        }
        let mut updated = self.file.clone();
        updated.set_commands(root, commands);
        updated.save(&self.path)?;
        self.file = updated;
        self.mtime = mtime(&self.path);
        Ok(())
    }

    pub(crate) fn diagnose(&mut self, root: &Path) {
        let recipes = self
            .recipes
            .get_or_insert_with(|| load_recipes(&self.recipes_dir));
        let diagnosis = diagnose(recipes, root);
        self.diagnoses.insert(root.to_path_buf(), diagnosis);
    }

    pub(crate) fn diagnosis(&self, root: &Path) -> Option<&Diagnosis> {
        self.diagnoses.get(root)
    }

    pub(crate) fn detected(&self, root: &Path) -> usize {
        if self.error.is_some() || self.commands(root).is_some() {
            return 0;
        }
        self.diagnosis(root)
            .map_or(0, |diagnosis| suggested_commands(diagnosis).len())
    }

    pub(crate) fn view(
        &self,
        roots: Vec<(PathBuf, String)>,
        root: &Path,
        draft: Option<&Draft>,
        selected: usize,
    ) -> ProjectView {
        let saved = self.commands(root);
        let diagnosis = self.diagnosis(root).cloned().unwrap_or_default();
        let commands = if let Some(draft) = draft {
            draft.commands.clone()
        } else if let Some(saved) = saved {
            saved.to_vec()
        } else {
            suggested_commands(&diagnosis)
        };
        let state = match saved {
            None => ProjectState::Undecided,
            Some(_) if draft.is_some_and(|draft| draft.needs_approval) => ProjectState::Redetected,
            Some(commands) if !commands.is_empty() => ProjectState::Verified,
            Some(_) => ProjectState::NotVerified,
        };
        let selected = selected.min(commands.len().saturating_sub(1));
        ProjectView {
            roots,
            root: root.to_path_buf(),
            state,
            commands,
            selected,
            diagnosis,
            error: self.error.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Draft {
    pub commands: Vec<VerifyCommand>,
    pub needs_approval: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectState {
    Undecided,
    Redetected,
    Verified,
    NotVerified,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectView {
    pub roots: Vec<(PathBuf, String)>,
    pub root: PathBuf,
    pub state: ProjectState,
    pub commands: Vec<VerifyCommand>,
    pub selected: usize,
    pub diagnosis: Diagnosis,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommandField {
    Name,
    Run,
    Timeout,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DraftOutcome {
    Save(Vec<VerifyCommand>),
    Keep(Draft),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InfoTone {
    Normal,
    Dim,
    Alert,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InfoLine {
    pub label: String,
    pub text: String,
    pub tone: InfoTone,
}

impl ProjectView {
    pub(crate) fn pending(&self) -> bool {
        matches!(
            self.state,
            ProjectState::Undecided | ProjectState::Redetected
        )
    }

    pub(crate) fn current(&self) -> Option<&VerifyCommand> {
        self.commands.get(self.selected)
    }

    pub(crate) fn with_field(&self, field: CommandField, value: &str) -> DraftOutcome {
        let mut commands = self.commands.clone();
        if let Some(command) = commands.get_mut(self.selected) {
            let trimmed = value.trim();
            match field {
                CommandField::Name => command.name = trimmed.to_string(),
                CommandField::Run => command.run = trimmed.to_string(),
                CommandField::Timeout => {
                    if let Ok(minutes) = trimmed.parse::<u64>() {
                        command.timeout = minutes.saturating_mul(60);
                    }
                }
            }
        }
        self.finish_draft(commands)
    }

    pub(crate) fn with_new_command(&self) -> (Draft, usize) {
        let mut index = 1usize;
        let name = loop {
            let candidate = format!("comando {index}");
            if !self
                .commands
                .iter()
                .any(|command| command.name.trim() == candidate)
            {
                break candidate;
            }
            index += 1;
        };
        let mut commands = self.commands.clone();
        commands.push(VerifyCommand {
            name,
            run: String::new(),
            timeout: DEFAULT_TIMEOUT_SECS,
        });
        let added = commands.len() - 1;
        (
            Draft {
                commands,
                needs_approval: self.pending(),
            },
            added,
        )
    }

    pub(crate) fn without_current(&self) -> DraftOutcome {
        let mut commands = self.commands.clone();
        if self.selected < commands.len() {
            commands.remove(self.selected);
        }
        self.finish_draft(commands)
    }

    pub(crate) fn redetected(&self) -> Draft {
        Draft {
            commands: suggested_commands(&self.diagnosis),
            needs_approval: true,
        }
    }

    pub(crate) fn approve(&self) -> Result<Vec<VerifyCommand>, (usize, &'static str)> {
        if self.commands.is_empty() {
            return Err((0, "Agrega al menos un comando"));
        }
        let mut validated = Vec::with_capacity(self.commands.len());
        for (index, command) in self.commands.iter().enumerate() {
            match VerifyCommand::new(&command.name, &command.run, command.timeout) {
                Ok(valid) => validated.push(valid),
                Err(err) => return Err((index, err)),
            }
        }
        Ok(validated)
    }

    pub(crate) fn info_lines(&self) -> Vec<InfoLine> {
        if let Some(error) = &self.error {
            return vec![InfoLine {
                label: "Error".to_string(),
                text: error.clone(),
                tone: InfoTone::Alert,
            }];
        }

        let mut lines = Vec::new();
        for command in &self.commands {
            if command.run.trim().is_empty() {
                lines.push(InfoLine {
                    label: command.name.clone(),
                    text: "falta el comando".to_string(),
                    tone: InfoTone::Alert,
                });
            } else {
                lines.push(InfoLine {
                    label: command.name.clone(),
                    text: command.run.clone(),
                    tone: InfoTone::Normal,
                });
            }
        }

        for check in &self.diagnosis.checks {
            if check.kind == CheckKind::Ci {
                lines.push(InfoLine {
                    label: "CI".to_string(),
                    text: format!("{} ({})", check.name, check.source),
                    tone: InfoTone::Dim,
                });
            }
        }

        let missing = self.diagnosis.missing();
        if !missing.is_empty() {
            let text = missing
                .into_iter()
                .map(CheckKind::label)
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(InfoLine {
                label: "Falta".to_string(),
                text,
                tone: InfoTone::Dim,
            });
        }

        lines
    }

    pub(crate) fn status_text(&self) -> &'static str {
        if self.error.is_some() {
            return "projects.toml tiene un error; corrígelo para poder cambiarlo desde aquí";
        }
        if !self.pending() && self.commands.iter().any(|c| c.run.trim().is_empty()) {
            return "Hay un comando sin terminar: complétalo o quítalo para guardar los cambios";
        }
        match self.state {
            ProjectState::Undecided if !self.commands.is_empty() => {
                "Se detectaron estos comandos; no corren hasta que los apruebes"
            }
            ProjectState::Undecided => "No se detectaron comandos; puedes agregar los tuyos",
            ProjectState::Redetected => {
                "Lo que se detecta ahora; los aprobados siguen hasta que apruebes estos"
            }
            ProjectState::Verified => "Corren cuando el agente termina su tarea",
            ProjectState::NotVerified => "Este proyecto no se verifica",
        }
    }

    fn finish_draft(&self, commands: Vec<VerifyCommand>) -> DraftOutcome {
        if self.pending() {
            return DraftOutcome::Keep(Draft {
                commands,
                needs_approval: true,
            });
        }
        let mut validated = Vec::with_capacity(commands.len());
        for command in &commands {
            match VerifyCommand::new(&command.name, &command.run, command.timeout) {
                Ok(valid) => validated.push(valid),
                Err(_) => {
                    return DraftOutcome::Keep(Draft {
                        commands,
                        needs_approval: false,
                    });
                }
            }
        }
        DraftOutcome::Save(validated)
    }
}

pub(crate) fn check_command_name(name: &str) -> Result<(), &'static str> {
    VerifyCommand::new(name, "x", DEFAULT_TIMEOUT_SECS).map(|_| ())
}

pub(crate) fn check_command_run(run: &str) -> Result<(), &'static str> {
    VerifyCommand::new("x", run, DEFAULT_TIMEOUT_SECS).map(|_| ())
}

pub(crate) fn startup_notice(notice: Option<String>, projects: &Projects) -> Option<String> {
    match (notice, projects.error_notice()) {
        (Some(first), Some(second)) => Some(format!("{first} · {second}")),
        (Some(only), None) | (None, Some(only)) => Some(only),
        (None, None) => None,
    }
}

impl App {
    pub(crate) fn check_projects_changed(&mut self) {
        if !self.projects.reload_if_changed() {
            return;
        }
        self.needs_redraw = true;
        if let Some(msg) = self.projects.error_notice() {
            self.toast(msg);
        }
    }

    pub(crate) fn refresh_active_diagnosis(&mut self) {
        if !self.in_task_list() || self.session.dashboard || self.projects.error().is_some() {
            return;
        }
        let Some(root) = self.session.active_workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        if self.projects.commands(&root).is_some() {
            return;
        }
        let previous = self.projects.diagnosis(&root).cloned();
        self.projects.diagnose(&root);
        if self.projects.diagnosis(&root) != previous.as_ref() {
            self.needs_redraw = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use hw_core::project::{MAX_COMMAND_CHARS, MAX_COMMAND_NAME_CHARS};
    use hw_core::recipe::DetectedCheck;

    use super::*;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("hw-ui-projects-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn archivo_ausente_carga_vacio_sin_error() {
        let dir = TempDir::new("ausente");
        let path = dir.path().join("projects.toml");
        let recipes_dir = dir.path().join("recipes");

        let mut projects = Projects::load(path.clone(), recipes_dir);
        assert!(projects.error().is_none());
        assert_eq!(projects.commands(Path::new("/tmp/proyecto")), None);
        assert!(!projects.reload_if_changed());
        assert!(!path.exists());
    }

    #[test]
    fn archivo_invalido_queda_intacto_y_bloquea_guardado() {
        let dir = TempDir::new("invalido");
        let path = dir.path().join("projects.toml");
        let recipes_dir = dir.path().join("recipes");
        let raw = "[[project]\nroot = \"/tmp/app\"\n";
        fs::write(&path, raw).unwrap();

        let mut projects = Projects::load(path.clone(), recipes_dir);
        assert!(projects.error().is_some());
        assert_eq!(projects.commands(Path::new("/tmp/app")), None);
        assert!(!projects.reload_if_changed());

        let cmd = VerifyCommand::new("Tests", "cargo test", DEFAULT_TIMEOUT_SECS).unwrap();
        let err = projects
            .save_commands(Path::new("/tmp/app"), vec![cmd])
            .unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    }

    #[test]
    fn guardar_y_volver_a_leer() {
        let dir = TempDir::new("roundtrip");
        let path = dir.path().join("projects.toml");
        let recipes_dir = dir.path().join("recipes");
        let root = PathBuf::from("/tmp/mi-proyecto");
        let cmd = VerifyCommand::new("Tests", "cargo test", 300).unwrap();

        let mut projects = Projects::load(path.clone(), recipes_dir.clone());
        projects.save_commands(&root, vec![cmd.clone()]).unwrap();
        assert!(projects.error().is_none());
        assert_eq!(projects.commands(&root), Some([cmd.clone()].as_slice()));
        assert!(!projects.reload_if_changed());

        let reloaded = Projects::load(path, recipes_dir);
        assert!(reloaded.error().is_none());
        assert_eq!(reloaded.commands(&root), Some([cmd].as_slice()));
    }

    #[test]
    fn cambio_manual_no_se_pierde_al_guardar_otro_proyecto() {
        let dir = TempDir::new("manual");
        let path = dir.path().join("projects.toml");
        let recipes_dir = dir.path().join("recipes");
        let root_a = PathBuf::from("/tmp/proyecto-a");
        let root_b = PathBuf::from("/tmp/proyecto-b");
        let root_c = PathBuf::from("/tmp/proyecto-c");
        let cmd_a = VerifyCommand::new("Tests A", "cargo test", 120).unwrap();
        let cmd_b = VerifyCommand::new("Tests B", "npm test", 180).unwrap();
        let cmd_c = VerifyCommand::new("Tests C", "go test ./...", 240).unwrap();

        let mut projects = Projects::load(path.clone(), recipes_dir.clone());
        projects
            .save_commands(&root_a, vec![cmd_a.clone()])
            .unwrap();

        let mut external = ProjectsFile::load(&path).unwrap();
        external.set_commands(&root_b, vec![cmd_b.clone()]);
        external.save(&path).unwrap();

        let bumped = mtime(&path).unwrap() + Duration::from_secs(5);
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(bumped)
            .unwrap();

        projects
            .save_commands(&root_c, vec![cmd_c.clone()])
            .unwrap();

        assert_eq!(projects.commands(&root_a), Some([cmd_a.clone()].as_slice()));
        assert_eq!(projects.commands(&root_b), Some([cmd_b.clone()].as_slice()));
        assert_eq!(projects.commands(&root_c), Some([cmd_c.clone()].as_slice()));

        let reloaded = Projects::load(path, recipes_dir);
        assert_eq!(reloaded.commands(&root_a), Some([cmd_a].as_slice()));
        assert_eq!(reloaded.commands(&root_b), Some([cmd_b].as_slice()));
        assert_eq!(reloaded.commands(&root_c), Some([cmd_c].as_slice()));
    }

    #[test]
    fn detected_antes_y_despues_de_decidir_incluso_lista_vacia() {
        let dir = TempDir::new("detected");
        let path = dir.path().join("projects.toml");
        let recipes_dir = dir.path().join("recipes");

        let project_with_cmds = dir.path().join("rust-con-comandos");
        fs::create_dir_all(&project_with_cmds).unwrap();
        fs::write(
            project_with_cmds.join("Cargo.toml"),
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        let project_empty = dir.path().join("rust-vacio");
        fs::create_dir_all(&project_empty).unwrap();
        fs::write(
            project_empty.join("Cargo.toml"),
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        let mut projects = Projects::load(path, recipes_dir);

        assert_eq!(projects.detected(&project_with_cmds), 0);
        assert_eq!(projects.detected(&project_empty), 0);

        projects.diagnose(&project_with_cmds);
        let expected_with_cmds =
            suggested_commands(projects.diagnosis(&project_with_cmds).unwrap()).len();
        assert!(expected_with_cmds > 0);
        assert_eq!(projects.detected(&project_with_cmds), expected_with_cmds);

        let cmd = VerifyCommand::new("Tests", "cargo test", DEFAULT_TIMEOUT_SECS).unwrap();
        projects
            .save_commands(&project_with_cmds, vec![cmd])
            .unwrap();
        assert_eq!(projects.detected(&project_with_cmds), 0);

        projects.diagnose(&project_empty);
        let expected_empty = suggested_commands(projects.diagnosis(&project_empty).unwrap()).len();
        assert!(expected_empty > 0);
        assert_eq!(projects.detected(&project_empty), expected_empty);

        projects.save_commands(&project_empty, Vec::new()).unwrap();
        assert_eq!(projects.commands(&project_empty), Some(&[][..]));
        assert_eq!(projects.detected(&project_empty), 0);
    }

    fn sample_diagnosis() -> Diagnosis {
        Diagnosis {
            ecosystems: vec!["Rust".to_string()],
            checks: vec![
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo test".to_string()),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Ci,
                    name: "GitHub Actions".to_string(),
                    ecosystem: "CI".to_string(),
                    command: None,
                    source: ".github/workflows/ci.yml".to_string(),
                },
            ],
        }
    }

    fn make_view(
        state: ProjectState,
        commands: Vec<VerifyCommand>,
        selected: usize,
        diagnosis: Diagnosis,
        error: Option<String>,
    ) -> ProjectView {
        ProjectView {
            roots: vec![(PathBuf::from("/tmp/app"), "app".to_string())],
            root: PathBuf::from("/tmp/app"),
            state,
            commands,
            selected,
            diagnosis,
            error,
        }
    }

    #[test]
    fn view_sin_decision_usa_sugeridos_y_limita_selected() {
        let dir = TempDir::new("view-undecided");
        let path = dir.path().join("projects.toml");
        let recipes_dir = dir.path().join("recipes");
        let root = dir.path().join("rust-app");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        let mut projects = Projects::load(path, recipes_dir);
        let roots = vec![(root.clone(), "rust-app".to_string())];

        let without_diagnosis = projects.view(roots.clone(), &root, None, 5);
        assert_eq!(without_diagnosis.state, ProjectState::Undecided);
        assert!(without_diagnosis.pending());
        assert!(without_diagnosis.commands.is_empty());
        assert_eq!(without_diagnosis.diagnosis, Diagnosis::default());
        assert_eq!(without_diagnosis.selected, 0);
        assert_eq!(without_diagnosis.current(), None);

        projects.diagnose(&root);
        let expected = suggested_commands(projects.diagnosis(&root).unwrap());
        assert!(!expected.is_empty());

        let with_diagnosis = projects.view(roots, &root, None, 99);
        assert_eq!(with_diagnosis.state, ProjectState::Undecided);
        assert!(with_diagnosis.pending());
        assert_eq!(with_diagnosis.commands, expected);
        assert_eq!(with_diagnosis.selected, expected.len() - 1);
        assert_eq!(with_diagnosis.current(), expected.last());
    }

    #[test]
    fn view_con_decision_cubre_verified_not_verified_y_redetected() {
        let dir = TempDir::new("view-decided");
        let path = dir.path().join("projects.toml");
        let recipes_dir = dir.path().join("recipes");
        let root = PathBuf::from("/tmp/proyecto");
        let roots = vec![(root.clone(), "proyecto".to_string())];
        let cmd = VerifyCommand::new("Tests", "cargo test", 300).unwrap();

        let mut projects = Projects::load(path, recipes_dir);
        projects.save_commands(&root, vec![cmd.clone()]).unwrap();

        let verified = projects.view(roots.clone(), &root, None, 0);
        assert_eq!(verified.state, ProjectState::Verified);
        assert!(!verified.pending());
        assert_eq!(verified.commands, vec![cmd.clone()]);
        assert_eq!(verified.current(), Some(&cmd));

        let draft_editing = Draft {
            commands: vec![
                cmd.clone(),
                VerifyCommand {
                    name: "comando 1".to_string(),
                    run: String::new(),
                    timeout: DEFAULT_TIMEOUT_SECS,
                },
            ],
            needs_approval: false,
        };
        let editing = projects.view(roots.clone(), &root, Some(&draft_editing), 1);
        assert_eq!(editing.state, ProjectState::Verified);
        assert!(!editing.pending());
        assert_eq!(editing.commands, draft_editing.commands);

        let draft_redetected = Draft {
            commands: vec![VerifyCommand::new("Lint", "cargo clippy", 600).unwrap()],
            needs_approval: true,
        };
        let redetected = projects.view(roots.clone(), &root, Some(&draft_redetected), 0);
        assert_eq!(redetected.state, ProjectState::Redetected);
        assert!(redetected.pending());
        assert_eq!(redetected.commands, draft_redetected.commands);

        projects.save_commands(&root, Vec::new()).unwrap();
        let not_verified = projects.view(roots.clone(), &root, None, 3);
        assert_eq!(not_verified.state, ProjectState::NotVerified);
        assert!(!not_verified.pending());
        assert!(not_verified.commands.is_empty());
        assert_eq!(not_verified.selected, 0);

        let redetected_from_empty = projects.view(roots, &root, Some(&draft_redetected), 0);
        assert_eq!(redetected_from_empty.state, ProjectState::Redetected);
        assert!(redetected_from_empty.pending());
    }

    #[test]
    fn borradores_en_los_cuatro_estados() {
        let cmd_a = VerifyCommand::new("Tests", "cargo test", 600).unwrap();
        let cmd_b = VerifyCommand::new("Lint", "cargo clippy", 300).unwrap();

        for state in [ProjectState::Undecided, ProjectState::Redetected] {
            let view = make_view(
                state,
                vec![cmd_a.clone(), cmd_b.clone()],
                0,
                Diagnosis::default(),
                None,
            );
            assert_eq!(
                view.with_field(CommandField::Name, "  Unit  "),
                DraftOutcome::Keep(Draft {
                    commands: vec![
                        VerifyCommand::new("Unit", "cargo test", 600).unwrap(),
                        cmd_b.clone(),
                    ],
                    needs_approval: true,
                })
            );
            assert_eq!(
                view.without_current(),
                DraftOutcome::Keep(Draft {
                    commands: vec![cmd_b.clone()],
                    needs_approval: true,
                })
            );
            let (new_draft, idx) = view.with_new_command();
            assert_eq!(idx, 2);
            assert!(new_draft.needs_approval);
        }

        let verified = make_view(
            ProjectState::Verified,
            vec![cmd_a.clone()],
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(
            verified.with_field(CommandField::Name, "  Pruebas  "),
            DraftOutcome::Save(vec![
                VerifyCommand::new("Pruebas", "cargo test", 600).unwrap()
            ])
        );
        assert_eq!(
            verified.with_field(CommandField::Run, "  cargo test --workspace  "),
            DraftOutcome::Save(vec![
                VerifyCommand::new("Tests", "cargo test --workspace", 600).unwrap()
            ])
        );
        assert_eq!(
            verified.with_field(CommandField::Timeout, "  15  "),
            DraftOutcome::Save(vec![
                VerifyCommand::new("Tests", "cargo test", 900).unwrap()
            ])
        );
        assert_eq!(verified.without_current(), DraftOutcome::Save(Vec::new()));

        let not_verified = make_view(
            ProjectState::NotVerified,
            Vec::new(),
            0,
            Diagnosis::default(),
            None,
        );
        let (draft, idx) = not_verified.with_new_command();
        assert_eq!(idx, 0);
        assert!(!draft.needs_approval);
        let with_new = make_view(
            ProjectState::NotVerified,
            draft.commands,
            idx,
            Diagnosis::default(),
            None,
        );
        assert_eq!(
            with_new.with_field(CommandField::Run, "cargo test"),
            DraftOutcome::Save(vec![
                VerifyCommand::new("comando 1", "cargo test", DEFAULT_TIMEOUT_SECS).unwrap()
            ])
        );
        assert_eq!(
            not_verified.without_current(),
            DraftOutcome::Save(Vec::new())
        );
    }

    #[test]
    fn comando_nuevo_a_medio_escribir_en_proyecto_aprobado() {
        let existing = VerifyCommand::new("Tests", "cargo test", 600).unwrap();
        let verified = make_view(
            ProjectState::Verified,
            vec![existing.clone()],
            0,
            Diagnosis::default(),
            None,
        );

        let (draft, idx) = verified.with_new_command();
        assert_eq!(idx, 1);
        assert!(!draft.needs_approval);
        assert_eq!(draft.commands[1].name, "comando 1");
        assert_eq!(draft.commands[1].run, "");
        assert_eq!(draft.commands[1].timeout, DEFAULT_TIMEOUT_SECS);

        let editing_view = make_view(
            ProjectState::Verified,
            draft.commands,
            idx,
            Diagnosis::default(),
            None,
        );
        let after_name = editing_view.with_field(CommandField::Name, "  Lint  ");
        let DraftOutcome::Keep(kept) = after_name else {
            panic!("esperaba Keep mientras el comando siga vacío");
        };
        assert!(!kept.needs_approval);
        assert_eq!(kept.commands[1].name, "Lint");
        assert_eq!(kept.commands[1].run, "");

        let still_editing = make_view(
            ProjectState::Verified,
            kept.commands,
            idx,
            Diagnosis::default(),
            None,
        );
        assert_eq!(
            still_editing.with_field(CommandField::Run, "  cargo clippy  "),
            DraftOutcome::Save(vec![
                existing,
                VerifyCommand::new("Lint", "cargo clippy", DEFAULT_TIMEOUT_SECS).unwrap(),
            ])
        );
    }

    #[test]
    fn with_new_command_elige_primer_numero_libre() {
        let view = make_view(
            ProjectState::Undecided,
            vec![
                VerifyCommand::new("comando 1", "echo 1", 60).unwrap(),
                VerifyCommand::new("comando 3", "echo 3", 60).unwrap(),
            ],
            0,
            Diagnosis::default(),
            None,
        );
        let (draft, idx) = view.with_new_command();
        assert_eq!(idx, 2);
        assert_eq!(draft.commands[2].name, "comando 2");
    }

    #[test]
    fn redetected_usa_sugeridos_con_needs_approval() {
        let diagnosis = sample_diagnosis();
        let view = make_view(
            ProjectState::Verified,
            vec![VerifyCommand::new("Otro", "make check", 120).unwrap()],
            0,
            diagnosis.clone(),
            None,
        );
        assert_eq!(
            view.redetected(),
            Draft {
                commands: suggested_commands(&diagnosis),
                needs_approval: true,
            }
        );
    }

    #[test]
    fn approve_valida_comandos_y_rechaza_vacio() {
        let empty = make_view(
            ProjectState::Undecided,
            Vec::new(),
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(empty.approve(), Err((0, "Agrega al menos un comando")));

        let with_blank_run = make_view(
            ProjectState::Undecided,
            vec![
                VerifyCommand::new("Tests", "cargo test", 600).unwrap(),
                VerifyCommand {
                    name: "comando 1".to_string(),
                    run: "   ".to_string(),
                    timeout: DEFAULT_TIMEOUT_SECS,
                },
            ],
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(with_blank_run.approve(), Err((1, "Escribe un comando")));

        let valid = make_view(
            ProjectState::Undecided,
            vec![VerifyCommand {
                name: "  Tests  ".to_string(),
                run: "  cargo test  ".to_string(),
                timeout: 300,
            }],
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(
            valid.approve(),
            Ok(vec![
                VerifyCommand::new("Tests", "cargo test", 300).unwrap()
            ])
        );
    }

    #[test]
    fn check_command_name_y_run_coinciden_con_verify_command() {
        assert_eq!(check_command_name("  Tests  "), Ok(()));
        assert_eq!(check_command_name("   "), Err("Escribe un nombre"));
        assert_eq!(
            check_command_name("a\nb"),
            Err("El nombre no admite saltos de línea")
        );
        let long_name = "a".repeat(MAX_COMMAND_NAME_CHARS + 1);
        assert_eq!(
            check_command_name(&long_name),
            Err("El nombre admite hasta 40 caracteres")
        );

        assert_eq!(check_command_run("  cargo test  "), Ok(()));
        assert_eq!(check_command_run("   "), Err("Escribe un comando"));
        assert_eq!(
            check_command_run("cargo fmt\ncargo test"),
            Err("El comando debe ir en una sola línea")
        );
        let long_run = "x".repeat(MAX_COMMAND_CHARS + 1);
        assert_eq!(
            check_command_run(&long_run),
            Err("El comando admite hasta 2000 caracteres")
        );
    }

    #[test]
    fn info_lines_con_comandos_ci_faltantes_y_error() {
        let view = make_view(
            ProjectState::Verified,
            vec![
                VerifyCommand::new("Tests", "cargo test", 600).unwrap(),
                VerifyCommand {
                    name: "comando 1".to_string(),
                    run: String::new(),
                    timeout: DEFAULT_TIMEOUT_SECS,
                },
            ],
            0,
            sample_diagnosis(),
            None,
        );

        assert_eq!(
            view.info_lines(),
            vec![
                InfoLine {
                    label: "Tests".to_string(),
                    text: "cargo test".to_string(),
                    tone: InfoTone::Normal,
                },
                InfoLine {
                    label: "comando 1".to_string(),
                    text: "falta el comando".to_string(),
                    tone: InfoTone::Alert,
                },
                InfoLine {
                    label: "CI".to_string(),
                    text: "GitHub Actions (.github/workflows/ci.yml)".to_string(),
                    tone: InfoTone::Dim,
                },
                InfoLine {
                    label: "Falta".to_string(),
                    text: "Linter, Formateador".to_string(),
                    tone: InfoTone::Dim,
                },
            ]
        );

        let complete_diagnosis = Diagnosis {
            ecosystems: vec!["Rust".to_string()],
            checks: vec![
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo test".to_string()),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: "Lint".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo clippy".to_string()),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Format,
                    name: "Formato".to_string(),
                    ecosystem: "Rust".to_string(),
                    command: Some("cargo fmt --check".to_string()),
                    source: "Cargo.toml".to_string(),
                },
                DetectedCheck {
                    kind: CheckKind::Ci,
                    name: "CI".to_string(),
                    ecosystem: "CI".to_string(),
                    command: None,
                    source: ".github/workflows/ci.yml".to_string(),
                },
            ],
        };
        let complete = make_view(
            ProjectState::Verified,
            vec![VerifyCommand::new("Tests", "cargo test", 600).unwrap()],
            0,
            complete_diagnosis,
            None,
        );
        assert_eq!(
            complete.info_lines(),
            vec![
                InfoLine {
                    label: "Tests".to_string(),
                    text: "cargo test".to_string(),
                    tone: InfoTone::Normal,
                },
                InfoLine {
                    label: "CI".to_string(),
                    text: "CI (.github/workflows/ci.yml)".to_string(),
                    tone: InfoTone::Dim,
                },
            ]
        );

        let with_error = make_view(
            ProjectState::Undecided,
            vec![VerifyCommand::new("Tests", "cargo test", 600).unwrap()],
            0,
            sample_diagnosis(),
            Some("TOML inválido".to_string()),
        );
        assert_eq!(
            with_error.info_lines(),
            vec![InfoLine {
                label: "Error".to_string(),
                text: "TOML inválido".to_string(),
                tone: InfoTone::Alert,
            }]
        );
    }

    #[test]
    fn status_text_en_todos_los_estados() {
        let cmd = VerifyCommand::new("Tests", "cargo test", 600).unwrap();

        let undecided_with = make_view(
            ProjectState::Undecided,
            vec![cmd.clone()],
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(
            undecided_with.status_text(),
            "Se detectaron estos comandos; no corren hasta que los apruebes"
        );

        let undecided_empty = make_view(
            ProjectState::Undecided,
            Vec::new(),
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(
            undecided_empty.status_text(),
            "No se detectaron comandos; puedes agregar los tuyos"
        );

        let redetected = make_view(
            ProjectState::Redetected,
            vec![cmd.clone()],
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(
            redetected.status_text(),
            "Lo que se detecta ahora; los aprobados siguen hasta que apruebes estos"
        );

        let verified = make_view(
            ProjectState::Verified,
            vec![cmd],
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(
            verified.status_text(),
            "Corren cuando el agente termina su tarea"
        );

        let not_verified = make_view(
            ProjectState::NotVerified,
            Vec::new(),
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(not_verified.status_text(), "Este proyecto no se verifica");

        let unfinished = VerifyCommand {
            name: "comando 1".to_string(),
            run: "   ".to_string(),
            timeout: DEFAULT_TIMEOUT_SECS,
        };
        let verified_unfinished = make_view(
            ProjectState::Verified,
            vec![
                VerifyCommand::new("Tests", "cargo test", 600).unwrap(),
                unfinished.clone(),
            ],
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(
            verified_unfinished.status_text(),
            "Hay un comando sin terminar: complétalo o quítalo para guardar los cambios"
        );

        let not_verified_unfinished = make_view(
            ProjectState::NotVerified,
            vec![unfinished.clone()],
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(
            not_verified_unfinished.status_text(),
            "Hay un comando sin terminar: complétalo o quítalo para guardar los cambios"
        );

        let undecided_unfinished = make_view(
            ProjectState::Undecided,
            vec![unfinished],
            0,
            Diagnosis::default(),
            None,
        );
        assert_eq!(
            undecided_unfinished.status_text(),
            "Se detectaron estos comandos; no corren hasta que los apruebes"
        );

        let with_error = make_view(
            ProjectState::Undecided,
            vec![VerifyCommand::new("Tests", "cargo test", 600).unwrap()],
            0,
            Diagnosis::default(),
            Some("TOML inválido".to_string()),
        );
        assert_eq!(
            with_error.status_text(),
            "projects.toml tiene un error; corrígelo para poder cambiarlo desde aquí"
        );
    }

    #[test]
    fn error_notice_con_toml_roto_comando_invalido_y_archivo_valido() {
        let dir = TempDir::new("error-notice");
        let recipes_dir = dir.path().join("recipes");

        let broken_path = dir.path().join("broken.toml");
        fs::write(&broken_path, "[[project]\nroot = \"/tmp/app\"\n").unwrap();
        let broken = Projects::load(broken_path, recipes_dir.clone());
        let notice = broken.error_notice().unwrap();
        assert!(notice.starts_with("projects.toml inválido: "));
        assert!(notice.contains("error en la línea"));

        let invalid_cmd_path = dir.path().join("invalid-cmd.toml");
        fs::write(
            &invalid_cmd_path,
            "[[project]]\nroot = \"/tmp/app\"\n\n[[project.command]]\nname = \"Tests\"\nrun = \"   \"\n",
        )
        .unwrap();
        let invalid_cmd = Projects::load(invalid_cmd_path, recipes_dir.clone());
        let notice = invalid_cmd.error_notice().unwrap();
        assert!(notice.starts_with("projects.toml inválido: "));
        assert!(notice.contains("Comando inválido 'Tests'"));

        let valid_path = dir.path().join("valid.toml");
        fs::write(
            &valid_path,
            "[[project]]\nroot = \"/tmp/app\"\n\n[[project.command]]\nname = \"Tests\"\nrun = \"cargo test\"\n",
        )
        .unwrap();
        let valid = Projects::load(valid_path, recipes_dir);
        assert_eq!(valid.error_notice(), None);
    }

    #[test]
    fn startup_notice_en_los_cuatro_casos() {
        let dir = TempDir::new("startup-notice");
        let recipes_dir = dir.path().join("recipes");

        let valid = Projects::load(dir.path().join("ausente.toml"), recipes_dir.clone());
        assert_eq!(startup_notice(None, &valid), None);
        assert_eq!(
            startup_notice(Some("Migrado".to_string()), &valid),
            Some("Migrado".to_string())
        );

        let broken_path = dir.path().join("broken.toml");
        fs::write(&broken_path, "[[project]\nroot = \"/tmp/app\"\n").unwrap();
        let broken = Projects::load(broken_path, recipes_dir);
        let expected_err = broken.error_notice().unwrap();

        assert_eq!(startup_notice(None, &broken), Some(expected_err.clone()));
        assert_eq!(
            startup_notice(Some("Migrado".to_string()), &broken),
            Some(format!("Migrado · {expected_err}"))
        );
    }
}
