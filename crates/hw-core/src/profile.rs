use serde::{Deserialize, Serialize};

pub const DEFAULT_PROFILE: &str = "predeterminado";
pub const PROFILE_NAME_MAX: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub agent: String,
    pub model: String,
    pub effort: String,
    pub args: String,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            agent: "claude".into(),
            model: String::new(),
            effort: String::new(),
            args: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RolesConfig {
    pub task: String,
    pub refiner: String,
}

pub fn profile_name_error(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        return Some("Escribe un nombre");
    }
    if name.chars().count() > PROFILE_NAME_MAX {
        return Some("Usa hasta 32 caracteres");
    }
    if name != name.trim()
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '_')
    {
        return Some("Usa solo letras, números, espacios, - y _");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_y_roles_por_defecto() {
        let p = Profile::default();
        assert_eq!(p.agent, "claude");
        assert!(p.model.is_empty());
        assert!(p.effort.is_empty());
        assert!(p.args.is_empty());
        assert!(RolesConfig::default().task.is_empty());
    }

    #[test]
    fn nombres_de_perfil_validos() {
        for nombre in [
            DEFAULT_PROFILE,
            "rapido",
            "Revisión rápida",
            "año-2026_1",
            &"á".repeat(PROFILE_NAME_MAX),
        ] {
            assert_eq!(profile_name_error(nombre), None, "nombre: {nombre:?}");
        }
    }

    #[test]
    fn nombres_de_perfil_invalidos() {
        assert_eq!(profile_name_error(""), Some("Escribe un nombre"));
        assert_eq!(profile_name_error("   "), Some("Escribe un nombre"));
        assert_eq!(
            profile_name_error(&"a".repeat(PROFILE_NAME_MAX + 1)),
            Some("Usa hasta 32 caracteres")
        );
        for malo in [" a", "a ", "a]b", "a\"b", "a\nb"] {
            assert_eq!(
                profile_name_error(malo),
                Some("Usa solo letras, números, espacios, - y _"),
                "nombre: {malo:?}"
            );
        }
    }
}
