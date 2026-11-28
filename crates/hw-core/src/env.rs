//! Variables de entorno propias: `HEAVYWEIGHT_<X>` y, de respaldo, `VORD_<X>`
//! (el nombre anterior de la app, aceptado durante la 1.1).

use std::ffi::OsString;

/// Prefijo actual de las variables propias.
pub const PREFIX: &str = "HEAVYWEIGHT_";
/// Prefijo de Vord, que se sigue aceptando y exportando durante la 1.1.
pub const LEGACY_PREFIX: &str = "VORD_";

/// Busca `HEAVYWEIGHT_<key>` y, si falta, `VORD_<key>`, con `get` como
/// función de lectura. Recibirla como parámetro permite probarla sin
/// `set_var` (que en la edición 2024 es `unsafe` y choca con los tests en
/// paralelo) y usarla sobre el entorno de otro proceso.
pub fn lookup<T>(key: &str, get: impl Fn(&str) -> Option<T>) -> Option<T> {
    get(&format!("{PREFIX}{key}")).or_else(|| get(&format!("{LEGACY_PREFIX}{key}")))
}

/// [`lookup`] sobre el entorno del proceso, como `String`.
pub fn var(key: &str) -> Option<String> {
    lookup(key, |k| std::env::var(k).ok())
}

/// [`lookup`] sobre el entorno del proceso, como `OsString`.
pub fn var_os(key: &str) -> Option<OsString> {
    lookup(key, |k: &str| std::env::var_os(k))
}

/// [`lookup`] sobre una lista `CLAVE=valor` (p. ej. el entorno de otro
/// proceso leído con libproc).
pub fn lookup_in<'a>(key: &str, entries: &'a [String]) -> Option<&'a str> {
    lookup(key, |k| {
        entries
            .iter()
            .find_map(|e| e.strip_prefix(k)?.strip_prefix('='))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            vars.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn prefiere_heavyweight_y_cae_a_vord() {
        let both = [
            ("VORD_SOCKET", "/v.sock"),
            ("HEAVYWEIGHT_SOCKET", "/h.sock"),
        ];
        assert_eq!(lookup("SOCKET", fake(&both)).as_deref(), Some("/h.sock"));
        let old = [("VORD_SOCKET", "/v.sock")];
        assert_eq!(lookup("SOCKET", fake(&old)).as_deref(), Some("/v.sock"));
        let new = [("HEAVYWEIGHT_PANE_ID", "7")];
        assert_eq!(lookup("PANE_ID", fake(&new)).as_deref(), Some("7"));
        assert_eq!(lookup("PANE_ID", fake(&old)), None);
        assert_eq!(lookup("SOCKET", fake(&[])), None);
    }

    #[test]
    fn lista_de_entorno() {
        let env: Vec<String> = ["PATH=/bin", "VORD_AGENTX=no", "VORD_AGENT=claude"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(lookup_in("AGENT", &env), Some("claude"));
        let mut both = env.clone();
        both.push("HEAVYWEIGHT_AGENT=codex".into());
        assert_eq!(lookup_in("AGENT", &both), Some("codex"));
        assert_eq!(lookup_in("SOCKET", &env), None);
    }
}
