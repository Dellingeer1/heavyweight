use std::path::PathBuf;

/// `~/.config/gerterm` (se respeta `XDG_CONFIG_HOME` si existe).
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(dir).join("gerterm");
    }
    home().join(".config").join("gerterm")
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn session_file() -> PathBuf {
    config_dir().join("session.json")
}

pub fn log_file() -> PathBuf {
    config_dir().join("gerterm.log")
}

/// Directorio de manifests de agentes definidos por el usuario.
pub fn agents_dir() -> PathBuf {
    config_dir().join("agents")
}

/// Socket IPC. Se puede forzar con `GERTERM_SOCKET`.
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("GERTERM_SOCKET") {
        return PathBuf::from(p);
    }
    let p = config_dir().join("gerterm.sock");
    // sockaddr_un admite ~104 bytes; con rutas largas se usa el tmp del usuario.
    if p.as_os_str().len() < 100 {
        return p;
    }
    let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
    std::env::temp_dir().join(format!("gerterm-{user}.sock"))
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// Acorta una ruta reemplazando el home por `~`.
pub fn tildify(path: &std::path::Path) -> String {
    let home = home();
    match path.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}
