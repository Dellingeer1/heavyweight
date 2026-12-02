//! Modelo de sesión: proyectos (workspaces) → tabs → árbol de panes.
//!
//! Es serializable para persistir el layout y, más adelante, para que un
//! daemon y la UI compartan el mismo modelo.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::layout::{PaneTree, SplitDir};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PaneId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TabId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WorkspaceId(pub u64);

/// Metadatos persistentes de un pane (el proceso no se persiste).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PaneMeta {
    pub cwd: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Chat del agente que corría en el pane, para reanudarlo al abrir (`resume_agents`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<crate::resume::ResumeInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    pub id: TabId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub tree: PaneTree,
    pub focused: PaneId,
    #[serde(default)]
    pub zoomed: bool,
    #[serde(default)]
    pub panes: BTreeMap<PaneId, PaneMeta>,
}

impl Tab {
    pub fn pane_ids(&self) -> Vec<PaneId> {
        self.tree.leaves()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub name: String,
    pub root: PathBuf,
    pub tabs: Vec<Tab>,
    #[serde(default)]
    pub active_tab: usize,
}

impl Workspace {
    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active_tab)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active_tab)
    }

    /// Iniciales para el avatar del rail minimizado ("finanzas" → "FI",
    /// "obsidian-plugin" → "OP").
    pub fn initials(&self) -> String {
        initials(&self.name)
    }
}

/// Raíz del proyecto para un cwd: el repositorio git que lo contiene (sin
/// subir más allá del home) o, si no hay, la propia carpeta.
pub fn project_root(cwd: &Path) -> PathBuf {
    let home = crate::paths::home();
    for dir in cwd.ancestors() {
        if dir == home || dir.as_os_str().len() <= 1 {
            break;
        }
        if dir.join(".git").exists() {
            return dir.to_path_buf();
        }
    }
    cwd.to_path_buf()
}

/// Nombre visible de un proyecto ("~" para el home).
pub fn project_name(root: &Path) -> String {
    if root == crate::paths::home() {
        return "~".into();
    }
    root.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string())
}

pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name
        .split(['-', '_', ' ', '.'])
        .filter(|w| !w.is_empty())
        .collect();
    let mut out = String::new();
    if words.len() >= 2 {
        for w in words.iter().take(2) {
            if let Some(c) = w.chars().next() {
                out.extend(c.to_uppercase());
            }
        }
    } else if let Some(w) = words.first() {
        for c in w.chars().take(2) {
            out.extend(c.to_uppercase());
        }
    }
    if out.is_empty() {
        out.push('?');
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub version: u32,
    pub workspaces: Vec<Workspace>,
    #[serde(default)]
    pub active: usize,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default = "default_next_id")]
    pub next_id: u64,
}

fn default_next_id() -> u64 {
    1
}

/// Ubicación de un pane dentro de la sesión.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneLoc {
    pub workspace: usize,
    pub tab: usize,
}

impl Session {
    pub const VERSION: u32 = 1;

    pub fn new() -> Self {
        Self {
            version: Self::VERSION,
            next_id: 1,
            ..Default::default()
        }
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn active_workspace(&self) -> Option<&Workspace> {
        self.workspaces.get(self.active)
    }

    pub fn active_workspace_mut(&mut self) -> Option<&mut Workspace> {
        self.workspaces.get_mut(self.active)
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.active_workspace().and_then(|w| w.active_tab())
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.active_workspace_mut().and_then(|w| w.active_tab_mut())
    }

    pub fn focused_pane(&self) -> Option<PaneId> {
        self.active_tab().map(|t| t.focused)
    }

    pub fn locate(&self, pane: PaneId) -> Option<PaneLoc> {
        for (wi, w) in self.workspaces.iter().enumerate() {
            for (ti, t) in w.tabs.iter().enumerate() {
                if t.tree.contains(pane) {
                    return Some(PaneLoc {
                        workspace: wi,
                        tab: ti,
                    });
                }
            }
        }
        None
    }

    pub fn pane_meta_mut(&mut self, pane: PaneId) -> Option<&mut PaneMeta> {
        let loc = self.locate(pane)?;
        self.workspaces[loc.workspace].tabs[loc.tab]
            .panes
            .get_mut(&pane)
    }

    pub fn pane_meta(&self, pane: PaneId) -> Option<&PaneMeta> {
        let loc = self.locate(pane)?;
        self.workspaces[loc.workspace].tabs[loc.tab]
            .panes
            .get(&pane)
    }

    pub fn all_panes(&self) -> Vec<PaneId> {
        self.workspaces
            .iter()
            .flat_map(|w| w.tabs.iter().flat_map(|t| t.tree.leaves()))
            .collect()
    }

    /// Crea un proyecto con un tab y un pane. Devuelve el pane creado.
    /// El proyecto (raíz y nombre) se deduce de `cwd`.
    pub fn add_workspace(&mut self, cwd: PathBuf) -> PaneId {
        let root = project_root(&cwd);
        let name = project_name(&root);
        let wid = WorkspaceId(self.alloc_id());
        let (tab, pane) = self.new_tab(&cwd);
        self.workspaces.push(Workspace {
            id: wid,
            name,
            root,
            tabs: vec![tab],
            active_tab: 0,
        });
        self.active = self.workspaces.len() - 1;
        pane
    }

    fn new_tab(&mut self, cwd: &Path) -> (Tab, PaneId) {
        let tid = TabId(self.alloc_id());
        let pid = PaneId(self.alloc_id());
        let mut panes = BTreeMap::new();
        panes.insert(
            pid,
            PaneMeta {
                cwd: cwd.to_path_buf(),
                name: None,
                resume: None,
            },
        );
        (
            Tab {
                id: tid,
                name: None,
                tree: PaneTree::leaf(pid),
                focused: pid,
                zoomed: false,
                panes,
            },
            pid,
        )
    }

    /// Agrega un tab al proyecto activo, justo después del tab actual.
    pub fn add_tab(&mut self, cwd: PathBuf) -> Option<PaneId> {
        if self.workspaces.is_empty() {
            return Some(self.add_workspace(cwd));
        }
        let (tab, pane) = self.new_tab(&cwd);
        let ws = self.active_workspace_mut()?;
        let at = (ws.active_tab + 1).min(ws.tabs.len());
        ws.tabs.insert(at, tab);
        ws.active_tab = at;
        Some(pane)
    }

    /// Divide el pane enfocado del tab activo.
    pub fn split_focused(&mut self, dir: SplitDir, cwd: PathBuf) -> Option<PaneId> {
        let pid = PaneId(self.alloc_id());
        let tab = self.active_tab_mut()?;
        let target = tab.focused;
        if !tab.tree.split(target, pid, dir) {
            return None;
        }
        tab.panes.insert(
            pid,
            PaneMeta {
                cwd,
                name: None,
                resume: None,
            },
        );
        tab.focused = pid;
        tab.zoomed = false;
        Some(pid)
    }

    /// Quita un pane del modelo. Cierra el tab o el proyecto si quedan vacíos.
    /// Devuelve `true` si se quitó.
    pub fn remove_pane(&mut self, pane: PaneId) -> bool {
        let Some(loc) = self.locate(pane) else {
            return false;
        };
        let ws = &mut self.workspaces[loc.workspace];
        let tab = &mut ws.tabs[loc.tab];
        tab.panes.remove(&pane);
        let tree = std::mem::replace(&mut tab.tree, PaneTree::Leaf(PaneId(0)));
        match tree.remove(pane) {
            Some(rest) => {
                if tab.focused == pane {
                    tab.focused = rest.first_leaf();
                }
                tab.tree = rest;
                tab.zoomed = false;
            }
            None => {
                ws.tabs.remove(loc.tab);
                if ws.active_tab >= ws.tabs.len() {
                    ws.active_tab = ws.tabs.len().saturating_sub(1);
                } else if ws.active_tab > loc.tab {
                    ws.active_tab -= 1;
                }
                if ws.tabs.is_empty() {
                    self.workspaces.remove(loc.workspace);
                    if self.active >= self.workspaces.len() {
                        self.active = self.workspaces.len().saturating_sub(1);
                    } else if self.active > loc.workspace {
                        self.active -= 1;
                    }
                }
            }
        }
        true
    }

    /// Enfoca un pane, cambiando de proyecto y tab si hace falta.
    pub fn focus_pane(&mut self, pane: PaneId) -> bool {
        let Some(loc) = self.locate(pane) else {
            return false;
        };
        self.active = loc.workspace;
        let ws = &mut self.workspaces[loc.workspace];
        ws.active_tab = loc.tab;
        let tab = &mut ws.tabs[loc.tab];
        if tab.zoomed && tab.focused != pane {
            tab.zoomed = false;
        }
        tab.focused = pane;
        true
    }

    /// Mueve el foco de proyecto en `delta` posiciones (circular).
    pub fn cycle_workspace(&mut self, delta: isize) {
        let n = self.workspaces.len() as isize;
        if n > 0 {
            self.active = ((self.active as isize + delta).rem_euclid(n)) as usize;
        }
    }

    /// Reordena un proyecto de la posición `from` a `to`, manteniendo activo el
    /// mismo proyecto. Devuelve `true` si cambió de posición.
    pub fn move_workspace(&mut self, from: usize, to: usize) -> bool {
        if from == to || from >= self.workspaces.len() || to >= self.workspaces.len() {
            return false;
        }
        let ws = self.workspaces.remove(from);
        self.workspaces.insert(to, ws);
        if self.active == from {
            self.active = to;
        } else if from < self.active && self.active <= to {
            self.active -= 1;
        } else if to <= self.active && self.active < from {
            self.active += 1;
        }
        true
    }

    pub fn cycle_tab(&mut self, delta: isize) {
        if let Some(ws) = self.active_workspace_mut() {
            let n = ws.tabs.len() as isize;
            if n > 0 {
                ws.active_tab = ((ws.active_tab as isize + delta).rem_euclid(n)) as usize;
            }
        }
    }

    /// Borra la información de reanudación de todos los panes de todos los tabs.
    /// Devuelve `true` si cambió alguno.
    pub fn clear_resume(&mut self) -> bool {
        let mut changed = false;
        for w in &mut self.workspaces {
            for t in &mut w.tabs {
                for m in t.panes.values_mut() {
                    if m.resume.take().is_some() {
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Corrige índices fuera de rango tras cargar una sesión.
    pub fn sanitize(&mut self) {
        self.workspaces.retain(|w| !w.tabs.is_empty());
        for w in &mut self.workspaces {
            if w.active_tab >= w.tabs.len() {
                w.active_tab = 0;
            }
            for t in &mut w.tabs {
                if !t.tree.contains(t.focused) {
                    t.focused = t.tree.first_leaf();
                }
            }
        }
        if self.active >= self.workspaces.len() {
            self.active = 0;
        }
        let max = self
            .workspaces
            .iter()
            .flat_map(|w| {
                std::iter::once(w.id.0).chain(w.tabs.iter().flat_map(|t| {
                    std::iter::once(t.id.0).chain(t.tree.leaves().into_iter().map(|p| p.0))
                }))
            })
            .max()
            .unwrap_or(0);
        self.next_id = self.next_id.max(max + 1);
        self.version = Self::VERSION;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_detection() {
        let base = std::env::temp_dir().join(format!("hw-proj-{}", std::process::id()));
        let sub = base.join("repo/src/deep");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(base.join("repo/.git")).unwrap();
        assert_eq!(project_root(&sub), base.join("repo"));
        assert_eq!(project_name(&base.join("repo")), "repo");
        assert_eq!(project_root(&base), base);
        assert_eq!(project_name(&crate::paths::home()), "~");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn initials_work() {
        assert_eq!(initials("finanzas"), "FI");
        assert_eq!(initials("obsidian-plugin"), "OP");
        assert_eq!(initials("PSG"), "PS");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn session_flow() {
        let mut s = Session::new();
        let p1 = s.add_workspace("/tmp/a".into());
        let p2 = s.add_tab("/tmp/a".into()).unwrap();
        let p3 = s
            .split_focused(SplitDir::Horizontal, "/tmp/a".into())
            .unwrap();
        assert_eq!(s.focused_pane(), Some(p3));
        let _q1 = s.add_workspace("/tmp/b".into());
        assert_eq!(s.active, 1);
        assert!(s.focus_pane(p2));
        assert_eq!(s.active, 0);
        assert_eq!(s.workspaces[0].active_tab, 1);
        assert!(s.remove_pane(p3));
        assert_eq!(s.focused_pane(), Some(p2));
        assert!(s.remove_pane(p2));
        assert_eq!(s.workspaces[0].tabs.len(), 1);
        assert!(s.remove_pane(p1));
        assert_eq!(s.workspaces.len(), 1);
        assert_eq!(s.workspaces[0].name, "b");
    }

    #[test]
    fn sanitize_fixes_ids() {
        let mut s = Session::new();
        s.add_workspace("/tmp/a".into());
        let json = serde_json::to_string(&s).unwrap();
        let mut back: Session = serde_json::from_str(&json).unwrap();
        back.next_id = 0;
        back.sanitize();
        assert!(back.next_id > 3);
    }

    #[test]
    fn move_workspace_preserves_active() {
        let mut s = Session::new();
        s.add_workspace("/tmp/a".into());
        s.add_workspace("/tmp/b".into());
        s.add_workspace("/tmp/c".into());
        s.add_workspace("/tmp/d".into());
        fn names(s: &Session) -> Vec<&str> {
            s.workspaces.iter().map(|w| w.name.as_str()).collect()
        }

        // Activo es "d" (3); moverlo a 1.
        assert!(s.move_workspace(3, 1));
        assert_eq!(names(&s), vec!["a", "d", "b", "c"]);
        assert_eq!(s.active, 1);
        assert_eq!(s.active_workspace().unwrap().name, "d");

        // Mover uno antes del activo ("a", 0) hacia después del activo (3).
        assert!(s.move_workspace(0, 3));
        assert_eq!(names(&s), vec!["d", "b", "c", "a"]);
        assert_eq!(s.active, 0);
        assert_eq!(s.active_workspace().unwrap().name, "d");

        // Mover uno después del activo ("a", 3) hacia antes del activo (0).
        assert!(s.move_workspace(3, 0));
        assert_eq!(names(&s), vec!["a", "d", "b", "c"]);
        assert_eq!(s.active, 1);
        assert_eq!(s.active_workspace().unwrap().name, "d");

        // Mover dos que no cruzan el activo ("b", 2 -> 3).
        assert!(s.move_workspace(2, 3));
        assert_eq!(names(&s), vec!["a", "d", "c", "b"]);
        assert_eq!(s.active, 1);

        // Sin cambio y fuera de rango.
        assert!(!s.move_workspace(1, 1));
        assert!(!s.move_workspace(0, 10));
        assert!(!s.move_workspace(10, 0));
    }

    #[test]
    fn clear_resume_limpia_todos_los_panes() {
        use crate::resume::ResumeInfo;

        let mut s = Session::new();
        let p1 = s.add_workspace("/tmp/a".into());
        let p2 = s.add_tab("/tmp/a".into()).unwrap();
        let p3 = s.add_workspace("/tmp/b".into());
        assert!(!s.clear_resume());

        let r1 = ResumeInfo::new(
            "claude",
            "550e8400-e29b-41d4-a716-446655440000",
            "/tmp/a".into(),
        )
        .unwrap();
        let r3 = ResumeInfo::new(
            "claude",
            "660e8400-e29b-41d4-a716-446655440000",
            "/tmp/b".into(),
        )
        .unwrap();
        s.pane_meta_mut(p1).unwrap().resume = Some(r1);
        s.pane_meta_mut(p3).unwrap().resume = Some(r3);

        assert!(s.clear_resume());
        assert!(s.pane_meta(p1).unwrap().resume.is_none());
        assert!(s.pane_meta(p2).unwrap().resume.is_none());
        assert!(s.pane_meta(p3).unwrap().resume.is_none());
        assert!(!s.clear_resume());
    }

    #[test]
    fn session_json_sin_resume_es_compatible() {
        let json = r#"{
            "version": 1,
            "workspaces": [{
                "id": 1,
                "name": "a",
                "root": "/tmp/a",
                "tabs": [{
                    "id": 2,
                    "tree": {"leaf": 3},
                    "focused": 3,
                    "panes": {
                        "3": {"cwd": "/tmp/a"}
                    }
                }]
            }]
        }"#;
        let s: Session = serde_json::from_str(json).unwrap();
        let meta = s.pane_meta(PaneId(3)).unwrap();
        assert_eq!(meta.cwd, PathBuf::from("/tmp/a"));
        assert!(meta.resume.is_none());

        let serialized = serde_json::to_string(&s).unwrap();
        assert!(!serialized.contains("\"resume\""));
    }
}
