//! Guardado atómico de la sesión (layout, cwd, nombres).

use std::io::Write;
use std::path::Path;

use serde::Serialize;

use crate::model::Session;
use crate::task::TasksStore;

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

pub fn load_tasks(path: &Path) -> Option<TasksStore> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<TasksStore>(&text) {
        Ok(store) => Some(store),
        Err(e) => {
            log::warn!("tareas ilegibles ({e}); se respaldan y se ignoran");
            let _ = std::fs::rename(path, path.with_extension("json.bad"));
            None
        }
    }
}

fn save_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_data()?;
    }
    std::fs::rename(&tmp, path)
}

/// Escribe en un archivo temporal y lo renombra: nunca deja la sesión a medias.
pub fn save(path: &Path, session: &Session) -> std::io::Result<()> {
    save_json(path, session)
}

pub fn save_tasks(path: &Path, store: &TasksStore) -> std::io::Result<()> {
    save_json(path, store)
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

    #[test]
    fn roundtrip_tasks() {
        use crate::task::{PrInfo, TaskStatus, WorkspaceView};

        let dir =
            std::env::temp_dir().join(format!("hw-persist-tasks-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let session_path = dir.join("session.json");
        let tasks_path = dir.join("tasks.json");

        let mut s = Session::new();
        s.add_workspace("/tmp/repo".into());
        let tid = s
            .add_task("mi tarea".into(), "descripcion".into(), 1234)
            .unwrap();
        s.set_view(WorkspaceView::Task(tid));
        let tp1 = s.add_tab("/tmp/wt/repo".into()).unwrap();
        let main_tab_id = s.active_tab().unwrap().id;
        let tp2 = s.add_tab("/tmp/wt/repo/sub".into()).unwrap();
        {
            let task = s.task_mut(tid).unwrap();
            task.status = TaskStatus::WithPr;
            task.branch = Some("hw/mi-tarea".into());
            task.worktree = Some("/tmp/wt/repo".into());
            task.main_tab = Some(main_tab_id);
            task.pr = Some(PrInfo {
                number: 42,
                url: "https://github.com/org/repo/pull/42".into(),
            });
        }

        save(&session_path, &s).unwrap();
        save_tasks(&tasks_path, &s.tasks_store()).unwrap();

        let mut back = load(&session_path).unwrap();
        assert!(back.workspaces[0].tasks.is_empty());
        assert_eq!(back.workspaces[0].view, WorkspaceView::Principal);

        let store = load_tasks(&tasks_path).unwrap();
        back.attach_tasks(store);

        assert_eq!(back.workspaces[0].view, WorkspaceView::Task(tid));
        assert_eq!(back.workspaces[0].tasks, s.workspaces[0].tasks);
        assert_eq!(back.focused_pane(), Some(tp2));
        assert!(back.locate(tp1).is_some());
        assert!(back.locate(tp2).is_some());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn load_tasks_faltante_e_ilegible() {
        let dir = std::env::temp_dir().join(format!("hw-persist-tasks-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tasks.json");

        assert_eq!(load_tasks(&path), None);
        assert!(!path.with_extension("json.bad").exists());

        std::fs::write(&path, "{no es json").unwrap();
        assert_eq!(load_tasks(&path), None);
        assert!(!path.exists());
        assert!(path.with_extension("json.bad").exists());

        let _ = std::fs::remove_dir_all(dir);
    }
}
