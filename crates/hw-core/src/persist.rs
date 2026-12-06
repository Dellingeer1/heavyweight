//! Guardado atómico de la sesión (layout, cwd, nombres).

use std::io::Write;
use std::path::Path;

use crate::model::Session;

pub fn load(path: &Path) -> Option<Session> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<Session>(&text) {
        Ok(mut s) => {
            s.sanitize();
            Some(s)
        }
        Err(e) => {
            log::warn!("sesión ilegible ({e}); se respalda y se empieza de cero");
            let _ = std::fs::rename(path, path.with_extension("json.bad"));
            None
        }
    }
}

/// Escribe en un archivo temporal y lo renombra: nunca deja la sesión a medias.
pub fn save(path: &Path, session: &Session) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(session).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_data()?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("hw-persist-test-{}", std::process::id()));
        let path = dir.join("session.json");
        let mut s = Session::new();
        s.add_workspace("/tmp/x".into());
        s.add_tab("/tmp/y".into());
        save(&path, &s).unwrap();
        let back = load(&path).unwrap();
        assert_eq!(back.workspaces.len(), 1);
        assert_eq!(back.workspaces[0].tabs.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn roundtrip_empty_workspace() {
        let dir =
            std::env::temp_dir().join(format!("hw-persist-empty-test-{}", std::process::id()));
        let path = dir.join("session.json");
        let mut s = Session::new();
        let p1 = s.add_workspace("/tmp/vacio".into());
        s.add_workspace("/tmp/activo".into());
        assert!(s.remove_pane(p1));
        s.active = 0;
        save(&path, &s).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"tabs\": []"));
        let back = load(&path).unwrap();
        assert_eq!(back.workspaces.len(), 2);
        assert_eq!(back.active, 0);
        assert_eq!(back.workspaces[0].name, "vacio");
        assert!(back.workspaces[0].tabs.is_empty());
        assert_eq!(back.workspaces[0].active_tab, 0);
        assert_eq!(back.workspaces[1].tabs.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
