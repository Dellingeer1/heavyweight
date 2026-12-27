use std::fmt::Write;

use crate::recipe::{CheckKind, Diagnosis};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingTask {
    pub title: String,
    pub description: String,
}

pub fn missing_task(diagnosis: &Diagnosis) -> Option<MissingTask> {
    let missing = diagnosis.missing();
    if missing.is_empty() {
        return None;
    }

    let names: Vec<&str> = missing.iter().copied().map(kind_name).collect();
    let list = join_list(&names);
    let title = format!("Agregar {list}");

    let ecosystems: Vec<&str> = diagnosis
        .ecosystems
        .iter()
        .map(String::as_str)
        .filter(|name| !name.trim().is_empty() && *name != "Make")
        .collect();
    let practices = if ecosystems.is_empty() {
        "del lenguaje del proyecto".to_string()
    } else {
        format!("de {}", join_list(&ecosystems))
    };

    let mut description =
        format!("Al proyecto le falta: {list}. Agrégalo según las buenas prácticas {practices}.\n");

    for &kind in &missing {
        let _ = write!(description, "\n{}", kind_bullet(kind));
    }

    description.push_str(
        "\n\nSi el proyecto ya usa alguna de estas herramientas de otra forma, respétala. No agregues dependencias que no hagan falta.\n\n## Criterios de aceptación",
    );

    for &kind in &missing {
        let _ = write!(description, "\n{}", kind_criterion(kind));
    }
    description.push_str("\n- El README o la guía del proyecto dice cómo correr cada comando");

    Some(MissingTask { title, description })
}

fn kind_name(kind: CheckKind) -> &'static str {
    match kind {
        CheckKind::Tests => "tests",
        CheckKind::Lint => "linter",
        CheckKind::Format => "formateador",
        CheckKind::Ci => "CI",
    }
}

fn kind_bullet(kind: CheckKind) -> &'static str {
    match kind {
        CheckKind::Tests => {
            "- Tests: usa el marco de pruebas habitual del lenguaje y empieza por el código que más se usa."
        }
        CheckKind::Lint => {
            "- Linter: usa el habitual del lenguaje, con su configuración recomendada. Corrige lo que marque sin cambiar lo que hace el código."
        }
        CheckKind::Format => {
            "- Formateador: usa el habitual del lenguaje. Si cambia archivos que ya existen, ese formateo va en su propio commit."
        }
        CheckKind::Ci => {
            "- CI: corre en cada PR los mismos comandos que se usan en local, en el servicio del remoto (GitHub Actions si está en GitHub)."
        }
    }
}

fn kind_criterion(kind: CheckKind) -> &'static str {
    match kind {
        CheckKind::Tests => "- Un comando corre los tests, cubren código real del proyecto y pasan",
        CheckKind::Lint => "- Un comando corre el linter y termina sin errores",
        CheckKind::Format => "- Un comando comprueba el formato y el código ya lo cumple",
        CheckKind::Ci => "- El CI corre en cada PR los comandos de verificación del proyecto",
    }
}

fn join_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [only] => (*only).to_string(),
        [first, second] => format!("{first} y {second}"),
        [head @ .., last] => format!("{} y {last}", head.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::DetectedCheck;
    use crate::reviewer::acceptance_criteria;

    fn detected(kind: CheckKind) -> DetectedCheck {
        DetectedCheck {
            kind,
            name: kind.step_name().to_string(),
            ecosystem: "Rust".to_string(),
            command: (kind != CheckKind::Ci).then(|| "cmd".to_string()),
            source: "Cargo.toml".to_string(),
        }
    }

    #[test]
    fn devuelve_none_si_no_falta_nada() {
        let diagnosis = Diagnosis {
            ecosystems: vec!["Rust".to_string()],
            checks: CheckKind::ALL.into_iter().map(detected).collect(),
        };

        assert_eq!(missing_task(&diagnosis), None);
    }

    #[test]
    fn tarea_cuando_falta_todo() {
        let diagnosis = Diagnosis {
            ecosystems: vec!["Rust".to_string()],
            checks: Vec::new(),
        };

        let task = missing_task(&diagnosis).unwrap();
        assert_eq!(task.title, "Agregar tests, linter, formateador y CI");
        assert_eq!(
            task.description,
            "\
Al proyecto le falta: tests, linter, formateador y CI. Agrégalo según las buenas prácticas de Rust.

- Tests: usa el marco de pruebas habitual del lenguaje y empieza por el código que más se usa.
- Linter: usa el habitual del lenguaje, con su configuración recomendada. Corrige lo que marque sin cambiar lo que hace el código.
- Formateador: usa el habitual del lenguaje. Si cambia archivos que ya existen, ese formateo va en su propio commit.
- CI: corre en cada PR los mismos comandos que se usan en local, en el servicio del remoto (GitHub Actions si está en GitHub).

Si el proyecto ya usa alguna de estas herramientas de otra forma, respétala. No agregues dependencias que no hagan falta.

## Criterios de aceptación
- Un comando corre los tests, cubren código real del proyecto y pasan
- Un comando corre el linter y termina sin errores
- Un comando comprueba el formato y el código ya lo cumple
- El CI corre en cada PR los comandos de verificación del proyecto
- El README o la guía del proyecto dice cómo correr cada comando"
        );
    }

    #[test]
    fn tarea_con_una_sola_cosa() {
        let diagnosis = Diagnosis {
            ecosystems: vec!["Go".to_string()],
            checks: vec![
                detected(CheckKind::Tests),
                detected(CheckKind::Lint),
                detected(CheckKind::Format),
            ],
        };

        let task = missing_task(&diagnosis).unwrap();
        assert_eq!(task.title, "Agregar CI");
        assert_eq!(
            task.description,
            "\
Al proyecto le falta: CI. Agrégalo según las buenas prácticas de Go.

- CI: corre en cada PR los mismos comandos que se usan en local, en el servicio del remoto (GitHub Actions si está en GitHub).

Si el proyecto ya usa alguna de estas herramientas de otra forma, respétala. No agregues dependencias que no hagan falta.

## Criterios de aceptación
- El CI corre en cada PR los comandos de verificación del proyecto
- El README o la guía del proyecto dice cómo correr cada comando"
        );
    }

    #[test]
    fn tarea_con_dos_lenguajes() {
        let diagnosis = Diagnosis {
            ecosystems: vec!["Rust".to_string(), "Node".to_string()],
            checks: vec![detected(CheckKind::Format)],
        };

        let task = missing_task(&diagnosis).unwrap();
        assert_eq!(task.title, "Agregar tests, linter y CI");
        assert!(task.description.starts_with(
            "Al proyecto le falta: tests, linter y CI. Agrégalo según las buenas prácticas de Rust y Node.\n\n"
        ));
    }

    #[test]
    fn tarea_sin_lenguaje_detectado() {
        let diagnosis = Diagnosis {
            ecosystems: Vec::new(),
            checks: vec![
                detected(CheckKind::Lint),
                detected(CheckKind::Format),
                detected(CheckKind::Ci),
            ],
        };

        let task = missing_task(&diagnosis).unwrap();
        assert_eq!(task.title, "Agregar tests");
        assert!(task.description.starts_with(
            "Al proyecto le falta: tests. Agrégalo según las buenas prácticas del lenguaje del proyecto.\n\n"
        ));
    }

    #[test]
    fn make_no_cuenta_como_lenguaje() {
        let practicas = |ecosystems: &[&str]| {
            let diagnosis = Diagnosis {
                ecosystems: ecosystems.iter().map(|s| s.to_string()).collect(),
                checks: Vec::new(),
            };
            let description = missing_task(&diagnosis).unwrap().description;
            description.lines().next().unwrap().to_string()
        };

        assert!(practicas(&["Make"]).ends_with("prácticas del lenguaje del proyecto."));
        assert!(practicas(&["Rust", "Make"]).ends_with("prácticas de Rust."));
    }

    #[test]
    fn acceptance_criteria_lee_los_criterios_de_la_descripcion() {
        let diagnosis = Diagnosis {
            ecosystems: vec!["Rust".to_string()],
            checks: vec![detected(CheckKind::Format)],
        };

        let task = missing_task(&diagnosis).unwrap();
        assert_eq!(
            acceptance_criteria(&task.description),
            vec![
                "Un comando corre los tests, cubren código real del proyecto y pasan",
                "Un comando corre el linter y termina sin errores",
                "El CI corre en cada PR los comandos de verificación del proyecto",
                "El README o la guía del proyecto dice cómo correr cada comando",
            ]
        );
    }
}
