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

impl Profile {
    pub fn same_model(&self, other: &Profile) -> bool {
        self.agent.trim().to_lowercase() == other.agent.trim().to_lowercase()
            && self.model.trim().to_lowercase() == other.model.trim().to_lowercase()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RolesConfig {
    pub task: String,
    pub refiner: String,
    pub reviewer: String,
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
        assert!(RolesConfig::default().refiner.is_empty());
        assert!(RolesConfig::default().reviewer.is_empty());
    }

    #[test]
    fn same_model_compara_agente_y_modelo_sin_espacios_ni_mayusculas() {
        let base = Profile {
            agent: "claude".into(),
            model: "opus".into(),
            effort: "high".into(),
            args: "--verbose".into(),
        };
        let equivalente = Profile {
            agent: "  CLAUDE ".into(),
            model: " Opus\t".into(),
            effort: "low".into(),
            args: String::new(),
        };
        assert!(base.same_model(&equivalente));
        assert!(equivalente.same_model(&base));

        let otro_modelo = Profile {
            model: "sonnet".into(),
            ..base.clone()
        };
        assert!(!base.same_model(&otro_modelo));

        let sin_modelo = Profile {
            model: String::new(),
            ..base.clone()
        };
        assert!(!base.same_model(&sin_modelo));
        assert!(sin_modelo.same_model(&Profile {
            agent: "CLAUDE".into(),
            model: "   ".into(),
            effort: "medium".into(),
            args: "--fast".into(),
        }));

        let otro_agente = Profile {
            agent: "agy".into(),
            ..base.clone()
        };
        assert!(!base.same_model(&otro_agente));
    }

    #[test]
    fn roles_config_lee_datos_antiguos_y_hace_ida_y_vuelta() {
        let antiguo: RolesConfig = toml::from_str("task = \"rapido\"\n").unwrap();
        assert_eq!(antiguo.task, "rapido");
        assert_eq!(antiguo.refiner, "");
        assert_eq!(antiguo.reviewer, "");

        let completo = RolesConfig {
            task: "rapido".into(),
            refiner: "refinador".into(),
            reviewer: "revisor".into(),
        };
        let encoded = toml::to_string(&completo).unwrap();
        assert_eq!(toml::from_str::<RolesConfig>(&encoded).unwrap(), completo);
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
