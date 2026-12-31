use std::path::{Path, PathBuf};

/// Nombre de la carpeta de configuración (y de `heavyweight.log` y `.sock`).
const APP_DIR: &str = "heavyweight";

/// Nombres anteriores de la app, en orden de preferencia para migrar.
const LEGACY_DIRS: [&str; 2] = ["vord", "gerterm"];

/// Lo que se copia al migrar. Sockets, logs y temporales (`*.tmp`, `*.bad`)
/// quedan fuera: son del proceso viejo o se regeneran.
const MIGRATED_FILES: [&str; 2] = ["config.toml", "session.json"];

/// `~/.config/heavyweight` (se respeta `XDG_CONFIG_HOME` si existe).
pub fn config_dir() -> PathBuf {
    config_base().join(APP_DIR)
}

fn config_base() -> PathBuf {
    match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => home().join(".config"),
    }
}

/// Resultado de copiar la configuración de una versión anterior.
#[derive(Debug, PartialEq, Eq)]
pub struct Migration {
    /// Carpeta de origen (`~/.config/vord` o `~/.config/gerterm`).
    pub from: PathBuf,
    /// Socket por defecto de esa versión: si acepta conexiones, la app vieja
    /// sigue abierta y la sesión copiada es una foto de este momento.
    pub old_socket: PathBuf,
}

/// La app se llamó Vord (y antes GerTerm): si todavía no existe
/// `~/.config/heavyweight`, se copia la configuración de la anterior.
pub fn migrate_legacy_config() -> Option<Migration> {
    migrate_from(&config_base())
}

/// Copia `config.toml`, `session.json` y `agents/` desde `<parent>/vord` (o
/// `<parent>/gerterm`) a `<parent>/heavyweight`. Copia y no mueve: la versión
/// anterior puede seguir abierta y necesita su carpeta (socket, guardado de
/// sesión). Se arma en `heavyweight.tmp-<pid>` y se renombra al final, para
/// que un corte a la mitad no deje una carpeta incompleta que impida
/// reintentar. No hace nada si `heavyweight` ya existe.
pub fn migrate_from(parent: &Path) -> Option<Migration> {
    let new = parent.join(APP_DIR);
    if new.exists() {
        return None;
    }
    let (name, old) = LEGACY_DIRS
        .iter()
        .map(|n| (*n, parent.join(n)))
        .find(|(_, d)| d.is_dir())?;
    let tmp = parent.join(format!("{APP_DIR}.tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let copied = copy_config(&old, &tmp).and_then(|()| std::fs::rename(&tmp, &new));
    if copied.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
        return None;
    }
    Some(Migration {
        old_socket: old.join(format!("{name}.sock")),
        from: old,
    })
}

fn copy_config(old: &Path, tmp: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(tmp)?;
    for f in MIGRATED_FILES {
        let src = old.join(f);
        if src.is_file() {
            std::fs::copy(&src, tmp.join(f))?;
        }
    }
    let agents = old.join("agents");
    if agents.is_dir() {
        copy_tree(&agents, &tmp.join("agents"))?;
    }
    Ok(())
}

fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_tree(&path, &dst.join(entry.file_name()))?;
        } else if ty.is_file() && !is_transient(&path) {
            std::fs::copy(&path, dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// Archivos que no se migran: sockets, logs y restos de escrituras.
fn is_transient(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("sock" | "log" | "old" | "tmp" | "bad")
    )
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn session_file() -> PathBuf {
    config_dir().join("session.json")
}

pub fn tasks_file() -> PathBuf {
    config_dir().join("tasks.json")
}

pub fn projects_file() -> PathBuf {
    config_dir().join("projects.toml")
}

pub fn update_file() -> PathBuf {
    config_dir().join("update.json")
}

pub fn diff_attributes_file() -> PathBuf {
    config_dir().join("diff-attributes")
}

pub fn log_file() -> PathBuf {
    config_dir().join(format!("{APP_DIR}.log"))
}

/// Directorio de manifests de agentes definidos por el usuario.
pub fn agents_dir() -> PathBuf {
    config_dir().join("agents")
}

pub fn recipes_dir() -> PathBuf {
    config_dir().join("recipes")
}

pub fn integrations_dir() -> PathBuf {
    config_dir().join("integrations")
}

pub fn verify_dir() -> PathBuf {
    config_dir().join("verify")
}

/// Socket IPC. Se puede forzar con `HEAVYWEIGHT_SOCKET` (o `VORD_SOCKET`).
pub fn socket_path() -> PathBuf {
    if let Some(p) = crate::env::var_os("SOCKET") {
        return PathBuf::from(p);
    }
    let p = config_dir().join(format!("{APP_DIR}.sock"));
    // sockaddr_un admite ~104 bytes; con rutas largas se usa el tmp del usuario.
    if p.as_os_str().len() < 100 {
        return p;
    }
    let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
    std::env::temp_dir().join(format!("{APP_DIR}-{user}.sock"))
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn expand_home(path: &str) -> PathBuf {
    expand_home_with(path, &home())
}

fn expand_home_with(path: &str, home: &Path) -> PathBuf {
    if path == "~" {
        home.to_path_buf()
    } else if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hw-paths-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn seed_vord(parent: &Path) -> PathBuf {
        let old = parent.join("vord");
        std::fs::create_dir_all(old.join("agents")).unwrap();
        std::fs::write(old.join("config.toml"), "font_size = 15.0\n").unwrap();
        std::fs::write(old.join("session.json"), "{}").unwrap();
        std::fs::write(old.join("session.json.tmp"), "x").unwrap();
        std::fs::write(old.join("session.json.bad"), "x").unwrap();
        std::fs::write(old.join("vord.log"), "log").unwrap();
        std::fs::write(old.join("vord.sock"), "").unwrap();
        std::fs::write(old.join("agents/mio.toml"), "name = 'mio'").unwrap();
        std::fs::write(old.join("agents/mio.toml.tmp"), "x").unwrap();
        old
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn migra_copiando_sin_tocar_el_origen() {
        let parent = scratch("copia");
        let old = seed_vord(&parent);
        let before = names(&old);

        let m = migrate_from(&parent).expect("debería migrar");
        assert_eq!(m.from, old);
        assert_eq!(m.old_socket, old.join("vord.sock"));

        let new = parent.join("heavyweight");
        assert_eq!(names(&new), ["agents", "config.toml", "session.json"]);
        assert_eq!(names(&new.join("agents")), ["mio.toml"]);
        assert_eq!(
            std::fs::read_to_string(new.join("config.toml")).unwrap(),
            "font_size = 15.0\n"
        );
        // El origen queda intacto y no sobra la carpeta temporal.
        assert_eq!(names(&old), before);
        assert_eq!(names(&parent), ["heavyweight", "vord"]);
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn no_pisa_ni_re_migra() {
        let parent = scratch("existe");
        seed_vord(&parent);
        let new = parent.join("heavyweight");
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("config.toml"), "propia").unwrap();
        assert_eq!(migrate_from(&parent), None);
        assert_eq!(names(&new), ["config.toml"]);
        assert_eq!(
            std::fs::read_to_string(new.join("config.toml")).unwrap(),
            "propia"
        );

        // Una vez migrada, una segunda pasada no hace nada.
        let parent2 = scratch("dos");
        seed_vord(&parent2);
        assert!(migrate_from(&parent2).is_some());
        std::fs::write(parent2.join("vord/config.toml"), "cambiada").unwrap();
        assert_eq!(migrate_from(&parent2), None);
        assert_eq!(
            std::fs::read_to_string(parent2.join("heavyweight/config.toml")).unwrap(),
            "font_size = 15.0\n"
        );
        let _ = std::fs::remove_dir_all(&parent);
        let _ = std::fs::remove_dir_all(&parent2);
    }

    #[test]
    fn migra_desde_gerterm_y_sin_origen_no_hace_nada() {
        let parent = scratch("gerterm");
        assert_eq!(migrate_from(&parent), None);
        assert!(!parent.join("heavyweight").exists());

        let old = parent.join("gerterm");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("session.json"), "{}").unwrap();
        std::fs::write(old.join("gerterm.sock"), "").unwrap();
        let m = migrate_from(&parent).expect("debería migrar");
        assert_eq!(m.old_socket, old.join("gerterm.sock"));
        assert_eq!(names(&parent.join("heavyweight")), ["session.json"]);
        assert!(old.join("session.json").exists());
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn prefiere_vord_a_gerterm() {
        let parent = scratch("ambos");
        seed_vord(&parent);
        std::fs::create_dir_all(parent.join("gerterm")).unwrap();
        std::fs::write(parent.join("gerterm/config.toml"), "vieja").unwrap();
        let m = migrate_from(&parent).unwrap();
        assert_eq!(m.from, parent.join("vord"));
        assert_eq!(
            std::fs::read_to_string(parent.join("heavyweight/config.toml")).unwrap(),
            "font_size = 15.0\n"
        );
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn integrations_dir_vive_dentro_de_config_dir() {
        assert_eq!(integrations_dir(), config_dir().join("integrations"));
    }

    #[test]
    fn recipes_dir_vive_dentro_de_config_dir() {
        assert_eq!(recipes_dir(), config_dir().join("recipes"));
    }

    #[test]
    fn verify_dir_vive_dentro_de_config_dir() {
        assert_eq!(verify_dir(), config_dir().join("verify"));
    }

    #[test]
    fn projects_file_vive_dentro_de_config_dir() {
        assert_eq!(projects_file(), config_dir().join("projects.toml"));
    }

    #[test]
    fn diff_attributes_file_vive_dentro_de_config_dir() {
        assert_eq!(diff_attributes_file(), config_dir().join("diff-attributes"));
    }

    #[test]
    fn expand_home_expande_solo_virgulilla_propia() {
        let base = Path::new("/Users/prueba");
        assert_eq!(expand_home_with("~", base), PathBuf::from("/Users/prueba"));
        assert_eq!(
            expand_home_with("~/carpeta/archivo.json", base),
            PathBuf::from("/Users/prueba/carpeta/archivo.json")
        );
        assert_eq!(
            expand_home_with("/tmp/archivo.json", base),
            PathBuf::from("/tmp/archivo.json")
        );
        assert_eq!(
            expand_home_with("~otro/archivo.json", base),
            PathBuf::from("~otro/archivo.json")
        );
        assert_eq!(expand_home("~/ejemplo"), home().join("ejemplo"));
        assert_eq!(expand_home("/tmp/ejemplo"), PathBuf::from("/tmp/ejemplo"));
    }
}
