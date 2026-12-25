use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::recipe::Diagnosis;

pub const DEFAULT_TIMEOUT_SECS: u64 = 600;
pub const MAX_TIMEOUT_SECS: u64 = 7200;
pub const MAX_COMMAND_NAME_CHARS: usize = 40;
pub const MAX_COMMAND_CHARS: usize = 2000;
pub const MAX_COMMANDS: usize = 20;

fn default_timeout() -> u64 {
    DEFAULT_TIMEOUT_SECS
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyCommand {
    pub name: String,
    pub run: String,
    #[serde(default = "default_timeout")]
    pub timeout: u64,
}

impl VerifyCommand {
    pub fn new(name: &str, run: &str, timeout: u64) -> Result<Self, &'static str> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Escribe un nombre");
        }
        if name.chars().any(char::is_control) {
            return Err("El nombre no admite saltos de línea");
        }
        if name.chars().count() > MAX_COMMAND_NAME_CHARS {
            return Err("El nombre admite hasta 40 caracteres");
        }

        let run = run.trim();
        if run.is_empty() {
            return Err("Escribe un comando");
        }
        if run.contains(['\n', '\r']) {
            return Err("El comando debe ir en una sola línea");
        }
        if run.chars().count() > MAX_COMMAND_CHARS {
            return Err("El comando admite hasta 2000 caracteres");
        }

        if timeout == 0 || timeout > MAX_TIMEOUT_SECS {
            return Err("El tiempo máximo va de 1 a 7200 segundos");
        }

        Ok(Self {
            name: name.to_string(),
            run: run.to_string(),
            timeout,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectConfig {
    pub root: PathBuf,
    #[serde(default, rename = "command", skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<VerifyCommand>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectsFile {
    #[serde(default, rename = "project", skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<ProjectConfig>,
}

impl ProjectsFile {
    pub fn load(path: &Path) -> Result<Self, String> {
        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => return Err(format!("No se pudo leer {}: {err}", path.display())),
        };

        let mut file: Self = toml::from_str(&content)
            .map_err(|err| format!("Archivo de proyectos inválido ({}): {err}", path.display()))?;

        let mut seen_roots = HashSet::with_capacity(file.projects.len());
        for project in &mut file.projects {
            if !project.root.is_absolute() {
                return Err(format!(
                    "Ruta de proyecto inválida '{}': debe ser una ruta absoluta",
                    project.root.display()
                ));
            }
            if !seen_roots.insert(project.root.clone()) {
                return Err(format!(
                    "Proyecto repetido en el archivo: '{}'",
                    project.root.display()
                ));
            }

            for (index, command) in project.commands.iter_mut().enumerate() {
                match VerifyCommand::new(&command.name, &command.run, command.timeout) {
                    Ok(valid) => *command = valid,
                    Err(err) => {
                        let command_label = if command.name.trim().is_empty() {
                            format!("#{}", index + 1)
                        } else {
                            command.name.clone()
                        };
                        return Err(format!(
                            "Comando inválido '{}' en el proyecto '{}': {err}",
                            command_label,
                            project.root.display()
                        ));
                    }
                }
            }
        }

        Ok(file)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let content = toml::to_string_pretty(self)
            .map_err(|err| format!("No se pudo serializar el archivo de proyectos: {err}"))?;

        crate::config::write_atomic(path, &content)
            .map_err(|err| format!("No se pudo guardar {}: {err}", path.display()))
    }

    pub fn commands(&self, root: &Path) -> Option<&[VerifyCommand]> {
        self.projects
            .iter()
            .find(|project| project.root == root)
            .map(|project| project.commands.as_slice())
    }

    pub fn set_commands(&mut self, root: &Path, mut commands: Vec<VerifyCommand>) {
        commands.truncate(MAX_COMMANDS);
        if let Some(project) = self
            .projects
            .iter_mut()
            .find(|project| project.root == root)
        {
            project.commands = commands;
        } else {
            self.projects.push(ProjectConfig {
                root: root.to_path_buf(),
                commands,
            });
        }
    }

    pub fn remove(&mut self, root: &Path) -> bool {
        let before = self.projects.len();
        self.projects.retain(|project| project.root != root);
        self.projects.len() != before
    }
}

fn truncate_name(name: &str) -> String {
    name.trim()
        .chars()
        .take(MAX_COMMAND_NAME_CHARS)
        .collect::<String>()
        .trim_end()
        .to_string()
}

pub fn suggested_commands(diagnosis: &Diagnosis) -> Vec<VerifyCommand> {
    let mut commands = Vec::new();
    for check in &diagnosis.checks {
        let Some(run) = &check.command else {
            continue;
        };
        let name = truncate_name(&check.name);
        if let Ok(command) = VerifyCommand::new(&name, run, DEFAULT_TIMEOUT_SECS) {
            commands.push(command);
        }
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::{CheckKind, DetectedCheck};

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hw-project-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn ida_y_vuelta_con_rutas_con_espacios_y_comandos_complejos() {
        let dir = scratch("roundtrip");
        let path = dir.join("projects.toml");
        let root = PathBuf::from("/Users/persona/Mis Proyectos/app con espacios");
        let cmd1 = VerifyCommand::new(
            "Tests",
            r#"cargo test -- --nocapture && echo "ok $(git rev-parse --short HEAD)""#,
            DEFAULT_TIMEOUT_SECS,
        )
        .unwrap();
        let cmd2 =
            VerifyCommand::new("Lint", "sh -c 'echo \"hola\" && test -n \"$(pwd)\"'", 120).unwrap();

        let mut file = ProjectsFile::default();
        file.set_commands(&root, vec![cmd1.clone(), cmd2.clone()]);
        file.save(&path).unwrap();

        let loaded = ProjectsFile::load(&path).unwrap();
        assert_eq!(loaded, file);
        assert_eq!(loaded.commands(&root), Some([cmd1, cmd2].as_slice()));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn conserva_diferencia_entre_none_y_vacio_al_guardar_y_leer() {
        let dir = scratch("none-vs-empty");
        let path = dir.join("projects.toml");
        let sin_verificar = PathBuf::from("/Users/persona/sin-verificar");
        let sin_decidir = PathBuf::from("/Users/persona/sin-decidir");

        let mut file = ProjectsFile::default();
        file.set_commands(&sin_verificar, Vec::new());
        assert_eq!(file.commands(&sin_verificar), Some(&[][..]));
        assert_eq!(file.commands(&sin_decidir), None);

        file.save(&path).unwrap();
        let loaded = ProjectsFile::load(&path).unwrap();
        assert_eq!(loaded.commands(&sin_verificar), Some(&[][..]));
        assert_eq!(loaded.commands(&sin_decidir), None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_de_archivo_inexistente_devuelve_vacio() {
        let dir = scratch("missing");
        let path = dir.join("no-existe.toml");

        let loaded = ProjectsFile::load(&path).unwrap();
        assert_eq!(loaded, ProjectsFile::default());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_usa_timeout_por_defecto_si_falta_en_toml() {
        let dir = scratch("default-timeout");
        let path = dir.join("projects.toml");
        let raw = r#"
[[project]]
root = "/Users/persona/repo"

[[project.command]]
name = "Tests"
run = "cargo test"
"#;
        fs::write(&path, raw).unwrap();

        let loaded = ProjectsFile::load(&path).unwrap();
        let commands = loaded.commands(Path::new("/Users/persona/repo")).unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].timeout, DEFAULT_TIMEOUT_SECS);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validaciones_de_verify_command() {
        let trimmed = VerifyCommand::new("  Tests  ", "  cargo test  ", 60).unwrap();
        assert_eq!(trimmed.name, "Tests");
        assert_eq!(trimmed.run, "cargo test");
        assert_eq!(trimmed.timeout, 60);

        assert_eq!(
            VerifyCommand::new("   ", "cargo test", 60),
            Err("Escribe un nombre")
        );
        assert_eq!(
            VerifyCommand::new("uno\ndos", "cargo test", 60),
            Err("El nombre no admite saltos de línea")
        );
        assert_eq!(
            VerifyCommand::new("uno\rdos", "cargo test", 60),
            Err("El nombre no admite saltos de línea")
        );
        assert_eq!(
            VerifyCommand::new("uno\tdos", "cargo test", 60),
            Err("El nombre no admite saltos de línea")
        );
        assert_eq!(
            VerifyCommand::new("uno\x1bdos", "cargo test", 60),
            Err("El nombre no admite saltos de línea")
        );

        let exact_name = "á".repeat(MAX_COMMAND_NAME_CHARS);
        assert!(VerifyCommand::new(&exact_name, "cargo test", 60).is_ok());
        let long_name = "á".repeat(MAX_COMMAND_NAME_CHARS + 1);
        assert_eq!(
            VerifyCommand::new(&long_name, "cargo test", 60),
            Err("El nombre admite hasta 40 caracteres")
        );

        assert_eq!(
            VerifyCommand::new("Tests", "   ", 60),
            Err("Escribe un comando")
        );
        assert_eq!(
            VerifyCommand::new("Tests", "cargo fmt\ncargo test", 60),
            Err("El comando debe ir en una sola línea")
        );
        assert_eq!(
            VerifyCommand::new("Tests", "cargo fmt\rcargo test", 60),
            Err("El comando debe ir en una sola línea")
        );

        let exact_cmd = "x".repeat(MAX_COMMAND_CHARS);
        assert!(VerifyCommand::new("Tests", &exact_cmd, 60).is_ok());
        let long_cmd = "x".repeat(MAX_COMMAND_CHARS + 1);
        assert_eq!(
            VerifyCommand::new("Tests", &long_cmd, 60),
            Err("El comando admite hasta 2000 caracteres")
        );

        assert_eq!(
            VerifyCommand::new("Tests", "cargo test", 0),
            Err("El tiempo máximo va de 1 a 7200 segundos")
        );
        assert!(VerifyCommand::new("Tests", "cargo test", 1).is_ok());
        assert!(VerifyCommand::new("Tests", "cargo test", MAX_TIMEOUT_SECS).is_ok());
        assert_eq!(
            VerifyCommand::new("Tests", "cargo test", MAX_TIMEOUT_SECS + 1),
            Err("El tiempo máximo va de 1 a 7200 segundos")
        );
    }

    #[test]
    fn load_falla_y_deja_intacto_archivo_invalido() {
        let dir = scratch("invalid-toml");
        let path = dir.join("projects.toml");
        let raw = "[[project]\nroot = \"/tmp/a\"\n";
        fs::write(&path, raw).unwrap();

        let err = ProjectsFile::load(&path).unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        let entries: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(entries, vec!["projects.toml"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_falla_con_comando_invalido_nombrando_proyecto_y_comando() {
        let dir = scratch("invalid-command");
        let path = dir.join("projects.toml");
        let raw = r#"
[[project]]
root = "/Users/persona/mi-app"

[[project.command]]
name = "Tests"
run = "cargo test"
timeout = 0
"#;
        fs::write(&path, raw).unwrap();

        let err = ProjectsFile::load(&path).unwrap_err();
        assert!(err.contains("/Users/persona/mi-app"), "{err}");
        assert!(err.contains("Tests"), "{err}");
        assert!(
            err.contains("El tiempo máximo va de 1 a 7200 segundos"),
            "{err}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_falla_con_ruta_relativa_o_repetida_y_deja_intacto() {
        let dir = scratch("invalid-roots");

        let rel_path = dir.join("relativo.toml");
        let rel_raw = "[[project]]\nroot = \"proyectos/app\"\n";
        fs::write(&rel_path, rel_raw).unwrap();
        let rel_err = ProjectsFile::load(&rel_path).unwrap_err();
        assert!(rel_err.contains("proyectos/app"), "{rel_err}");
        assert_eq!(fs::read_to_string(&rel_path).unwrap(), rel_raw);

        let dup_path = dir.join("duplicado.toml");
        let dup_raw = "[[project]]\nroot = \"/tmp/mismo\"\n\n[[project]]\nroot = \"/tmp/mismo\"\n";
        fs::write(&dup_path, dup_raw).unwrap();
        let dup_err = ProjectsFile::load(&dup_path).unwrap_err();
        assert!(dup_err.contains("/tmp/mismo"), "{dup_err}");
        assert_eq!(fs::read_to_string(&dup_path).unwrap(), dup_raw);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_crea_carpeta_y_no_deja_temporales() {
        let dir = scratch("save-dir");
        let nested = dir.join("subcarpeta/anidada");
        let path = nested.join("projects.toml");

        let mut file = ProjectsFile::default();
        file.set_commands(
            Path::new("/Users/persona/repo"),
            vec![VerifyCommand::new("Tests", "cargo test", 300).unwrap()],
        );
        file.save(&path).unwrap();

        assert!(path.is_file());
        let entries: Vec<_> = fs::read_dir(&nested)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(entries, vec!["projects.toml"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_commands_reemplaza_y_limita_a_max_commands() {
        let root_a = PathBuf::from("/Users/persona/a");
        let root_b = PathBuf::from("/Users/persona/b");
        let mut file = ProjectsFile::default();

        let c1 = VerifyCommand::new("Uno", "echo 1", 10).unwrap();
        let c2 = VerifyCommand::new("Dos", "echo 2", 20).unwrap();
        let c3 = VerifyCommand::new("Tres", "echo 3", 30).unwrap();

        file.set_commands(&root_a, vec![c1]);
        file.set_commands(&root_b, vec![c2.clone()]);
        file.set_commands(&root_a, vec![c3.clone()]);

        assert_eq!(file.projects.len(), 2);
        assert_eq!(file.projects[0].root, root_a);
        assert_eq!(file.commands(&root_a), Some([c3].as_slice()));
        assert_eq!(file.commands(&root_b), Some([c2].as_slice()));

        let many: Vec<_> = (0..MAX_COMMANDS + 5)
            .map(|i| VerifyCommand::new(&format!("Paso {i}"), "true", 10).unwrap())
            .collect();
        file.set_commands(&root_a, many);
        assert_eq!(file.commands(&root_a).unwrap().len(), MAX_COMMANDS);
        assert_eq!(file.commands(&root_a).unwrap()[0].name, "Paso 0");
        assert_eq!(
            file.commands(&root_a).unwrap()[MAX_COMMANDS - 1].name,
            format!("Paso {}", MAX_COMMANDS - 1)
        );
    }

    #[test]
    fn remove_elimina_proyecto_y_devuelve_si_existia() {
        let root_a = PathBuf::from("/Users/persona/a");
        let root_b = PathBuf::from("/Users/persona/b");
        let mut file = ProjectsFile::default();
        file.set_commands(&root_a, Vec::new());
        file.set_commands(&root_b, Vec::new());

        assert!(file.remove(&root_a));
        assert_eq!(file.commands(&root_a), None);
        assert_eq!(file.commands(&root_b), Some(&[][..]));
        assert!(!file.remove(&root_a));
    }

    #[test]
    fn suggested_commands_filtra_mantiene_orden_y_recorta_nombres() {
        let long_name = "Verificación completa de integración con nombre muy largo";
        let diagnosis = Diagnosis {
            ecosystems: vec!["Rust".into()],
            checks: vec![
                DetectedCheck {
                    kind: CheckKind::Tests,
                    name: "Tests".into(),
                    ecosystem: "Rust".into(),
                    command: Some("cargo test".into()),
                    source: "Cargo.toml".into(),
                },
                DetectedCheck {
                    kind: CheckKind::Ci,
                    name: "CI".into(),
                    ecosystem: "CI".into(),
                    command: None,
                    source: ".github/workflows/ci.yml".into(),
                },
                DetectedCheck {
                    kind: CheckKind::Lint,
                    name: long_name.into(),
                    ecosystem: "Rust".into(),
                    command: Some("cargo clippy".into()),
                    source: "Cargo.toml".into(),
                },
            ],
        };

        let suggested = suggested_commands(&diagnosis);
        assert_eq!(suggested.len(), 2);

        assert_eq!(suggested[0].name, "Tests");
        assert_eq!(suggested[0].run, "cargo test");
        assert_eq!(suggested[0].timeout, DEFAULT_TIMEOUT_SECS);

        assert!(suggested[1].name.chars().count() <= MAX_COMMAND_NAME_CHARS);
        assert_eq!(
            suggested[1].name,
            long_name
                .chars()
                .take(MAX_COMMAND_NAME_CHARS)
                .collect::<String>()
                .trim_end()
        );
        assert_eq!(suggested[1].run, "cargo clippy");
        assert_eq!(suggested[1].timeout, DEFAULT_TIMEOUT_SECS);
    }
}
