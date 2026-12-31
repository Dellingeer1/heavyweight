//! Modelo de sesión: proyectos (workspaces) → tabs → árbol de panes.
//!
//! Es serializable para persistir el layout y, más adelante, para que un
//! daemon y la UI compartan el mismo modelo.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::layout::{PaneTree, SplitDir};
use crate::task::{
    ProjectTasks, Task, TaskId, TaskStatus, TasksStore, WorkspaceView, task_order_key,
};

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
    #[serde(skip)]
    pub tasks: Vec<Task>,
    #[serde(skip)]
    pub view: WorkspaceView,
    #[serde(skip)]
    pub prev_view: WorkspaceView,
    #[serde(skip)]
    pub task_card: bool,
}

impl Workspace {
    pub fn active_tab(&self) -> Option<&Tab> {
        match self.view {
            WorkspaceView::Principal => self.tabs.get(self.active_tab),
            WorkspaceView::Task(id) => self.tasks.iter().find(|t| t.id == id)?.active_tab(),
            WorkspaceView::List => None,
        }
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        match self.view {
            WorkspaceView::Principal => self.tabs.get_mut(self.active_tab),
            WorkspaceView::Task(id) => self.tasks.iter_mut().find(|t| t.id == id)?.active_tab_mut(),
            WorkspaceView::List => None,
        }
    }

    pub fn current_tabs(&self) -> &[Tab] {
        match self.view {
            WorkspaceView::Principal => &self.tabs,
            WorkspaceView::Task(id) => self
                .tasks
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.tabs.as_slice())
                .unwrap_or(&[]),
            WorkspaceView::List => &[],
        }
    }

    pub fn current_active_index(&self) -> Option<usize> {
        match self.view {
            WorkspaceView::Principal => {
                (self.active_tab < self.tabs.len()).then_some(self.active_tab)
            }
            WorkspaceView::Task(id) => self
                .tasks
                .iter()
                .find(|t| t.id == id)
                .and_then(|t| (t.active_tab < t.tabs.len()).then_some(t.active_tab)),
            WorkspaceView::List => None,
        }
    }

    pub fn open_task_card(&mut self) -> bool {
        let WorkspaceView::Task(id) = self.view else {
            return false;
        };
        if self.task_card {
            return false;
        }
        let has_tabs = self
            .tasks
            .iter()
            .find(|t| t.id == id)
            .is_some_and(|t| !t.tabs.is_empty());
        if !has_tabs {
            return false;
        }
        self.task_card = true;
        true
    }

    pub fn close_task_card(&mut self) -> bool {
        if !self.task_card {
            return false;
        }
        self.task_card = false;
        true
    }

    pub fn showing_task_card(&self) -> Option<TaskId> {
        if !self.task_card {
            return None;
        }
        match self.view {
            WorkspaceView::Task(id) => Some(id),
            WorkspaceView::Principal | WorkspaceView::List => None,
        }
    }

    pub fn set_current_active(&mut self, i: usize) -> bool {
        match self.view {
            WorkspaceView::Principal => {
                if i < self.tabs.len() {
                    self.active_tab = i;
                    self.task_card = false;
                    true
                } else {
                    false
                }
            }
            WorkspaceView::Task(id) => {
                let Some(task) = self.tasks.iter_mut().find(|t| t.id == id) else {
                    return false;
                };
                if i < task.tabs.len() {
                    task.active_tab = i;
                    self.task_card = false;
                    true
                } else {
                    false
                }
            }
            WorkspaceView::List => false,
        }
    }

    pub fn current_root(&self) -> &Path {
        match self.view {
            WorkspaceView::Task(id) => self
                .tasks
                .iter()
                .find(|t| t.id == id)
                .and_then(|t| t.workdir(&self.root))
                .unwrap_or(&self.root),
            WorkspaceView::Principal | WorkspaceView::List => &self.root,
        }
    }

    pub fn all_tabs(&self) -> impl Iterator<Item = &Tab> {
        self.tabs
            .iter()
            .chain(self.tasks.iter().flat_map(|task| task.tabs.iter()))
    }

    pub fn all_tabs_with_context(&self) -> impl Iterator<Item = (Option<&Task>, usize, &Tab)> {
        let principal = self.tabs.iter().enumerate().map(|(i, t)| (None, i, t));
        let tasks = self.tasks.iter().flat_map(|task| {
            task.tabs
                .iter()
                .enumerate()
                .map(move |(i, t)| (Some(task), i, t))
        });
        principal.chain(tasks)
    }

    pub fn find_tab(&self, id: TabId) -> Option<&Tab> {
        self.all_tabs().find(|t| t.id == id)
    }

    pub fn find_tab_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs
            .iter_mut()
            .chain(self.tasks.iter_mut().flat_map(|task| task.tabs.iter_mut()))
            .find(|t| t.id == id)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReviewTarget {
    Task(TaskId),
    Project(WorkspaceId),
}

impl ReviewTarget {
    pub fn task(self) -> Option<TaskId> {
        match self {
            Self::Task(id) => Some(id),
            Self::Project(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MainScreen {
    Review(ReviewTarget),
    Files(ReviewTarget),
    Search(ReviewTarget),
}

impl MainScreen {
    pub fn target(self) -> ReviewTarget {
        match self {
            Self::Review(target) | Self::Files(target) | Self::Search(target) => target,
        }
    }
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
    #[serde(skip)]
    pub detached_tasks: Vec<ProjectTasks>,
    #[serde(skip)]
    pub dashboard: bool,
    #[serde(skip)]
    pub screen: Option<MainScreen>,
}

fn default_next_id() -> u64 {
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneCtx {
    Principal,
    Task(usize),
}

/// Ubicación de un pane dentro de la sesión.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneLoc {
    pub workspace: usize,
    pub ctx: PaneCtx,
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

    fn clear_task_cards(&mut self) {
        for w in &mut self.workspaces {
            w.task_card = false;
        }
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        if self.dashboard || self.screen.is_some() {
            return None;
        }
        let ws = self.active_workspace()?;
        if ws.showing_task_card().is_some() {
            return None;
        }
        ws.active_tab()
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        if self.dashboard || self.screen.is_some() {
            return None;
        }
        let ws = self.active_workspace_mut()?;
        if ws.showing_task_card().is_some() {
            return None;
        }
        ws.active_tab_mut()
    }

    pub fn focused_pane(&self) -> Option<PaneId> {
        self.active_tab().map(|t| t.focused)
    }

    pub fn tab_at(&self, loc: PaneLoc) -> Option<&Tab> {
        let ws = self.workspaces.get(loc.workspace)?;
        match loc.ctx {
            PaneCtx::Principal => ws.tabs.get(loc.tab),
            PaneCtx::Task(ki) => ws.tasks.get(ki)?.tabs.get(loc.tab),
        }
    }

    pub fn tab_at_mut(&mut self, loc: PaneLoc) -> Option<&mut Tab> {
        let ws = self.workspaces.get_mut(loc.workspace)?;
        match loc.ctx {
            PaneCtx::Principal => ws.tabs.get_mut(loc.tab),
            PaneCtx::Task(ki) => ws.tasks.get_mut(ki)?.tabs.get_mut(loc.tab),
        }
    }

    pub fn locate(&self, pane: PaneId) -> Option<PaneLoc> {
        for (wi, w) in self.workspaces.iter().enumerate() {
            for (ti, t) in w.tabs.iter().enumerate() {
                if t.tree.contains(pane) {
                    return Some(PaneLoc {
                        workspace: wi,
                        ctx: PaneCtx::Principal,
                        tab: ti,
                    });
                }
            }
            for (ki, task) in w.tasks.iter().enumerate() {
                for (ti, t) in task.tabs.iter().enumerate() {
                    if t.tree.contains(pane) {
                        return Some(PaneLoc {
                            workspace: wi,
                            ctx: PaneCtx::Task(ki),
                            tab: ti,
                        });
                    }
                }
            }
        }
        None
    }

    pub fn pane_meta_mut(&mut self, pane: PaneId) -> Option<&mut PaneMeta> {
        let loc = self.locate(pane)?;
        self.tab_at_mut(loc)?.panes.get_mut(&pane)
    }

    pub fn pane_meta(&self, pane: PaneId) -> Option<&PaneMeta> {
        let loc = self.locate(pane)?;
        self.tab_at(loc)?.panes.get(&pane)
    }

    pub fn all_panes(&self) -> Vec<PaneId> {
        self.workspaces
            .iter()
            .flat_map(|w| w.all_tabs().flat_map(|t| t.tree.leaves()))
            .collect()
    }

    /// Abre una carpeta en la sesión según la raíz de su proyecto:
    /// - Si ya hay un proyecto con la misma raíz, lo activa. Si no tiene
    ///   terminales, abre un tab nuevo en `path`, lo deja activo y devuelve su
    ///   pane. Si ya tiene terminales y `path` es esa raíz, no crea nada y
    ///   devuelve `None`. Si es una subcarpeta, busca primero un pane existente
    ///   en ese proyecto cuyo `cwd == path` (en cualquier tab, incluso dentro
    ///   de splits) y, si existe, lo enfoca y devuelve `None`; solo si no
    ///   existe agrega un tab nuevo con `cwd = path`, lo deja activo y devuelve
    ///   su pane.
    /// - Si no existe, crea el proyecto con [`Self::add_workspace`] y devuelve
    ///   su pane.
    pub fn open_folder(&mut self, path: PathBuf) -> Option<PaneId> {
        let root = project_root(&path);
        if let Some(i) = self.workspaces.iter().position(|w| w.root == root) {
            self.dashboard = false;
            self.screen = None;
            self.clear_task_cards();
            self.active = i;
            self.workspaces[i].view = WorkspaceView::Principal;
            if self.workspaces[i].tabs.is_empty() {
                return self.add_tab(path);
            }
            if path == root {
                return None;
            }
            let existing = self.workspaces[i].tabs.iter().find_map(|t| {
                t.tree
                    .leaves()
                    .into_iter()
                    .find(|p| t.panes.get(p).is_some_and(|m| m.cwd == path))
            });
            if let Some(pane) = existing {
                self.focus_pane(pane);
                return None;
            }
            return self.add_tab(path);
        }
        Some(self.add_workspace(path))
    }

    /// Crea un proyecto con un tab y un pane. Devuelve el pane creado.
    /// El proyecto (raíz y nombre) se deduce de `cwd`.
    pub fn add_workspace(&mut self, cwd: PathBuf) -> PaneId {
        let root = project_root(&cwd);
        let name = project_name(&root);
        let wid = WorkspaceId(self.alloc_id());
        let (tab, pane) = self.new_tab(&cwd);
        let mut tasks = Vec::new();
        let mut attached = false;
        let mut remaining = Vec::with_capacity(self.detached_tasks.len());
        for entry in self.detached_tasks.drain(..) {
            if entry.root == root {
                attached = true;
                tasks.extend(entry.tasks);
            } else {
                remaining.push(entry);
            }
        }
        self.detached_tasks = remaining;
        self.workspaces.push(Workspace {
            id: wid,
            name,
            root,
            tabs: vec![tab],
            active_tab: 0,
            tasks,
            view: WorkspaceView::Principal,
            prev_view: WorkspaceView::Principal,
            task_card: false,
        });
        self.active = self.workspaces.len() - 1;
        self.dashboard = false;
        self.screen = None;
        self.clear_task_cards();
        if attached {
            self.sanitize();
        }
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
        let from_dashboard = self.dashboard;
        let target = {
            let ws = self.active_workspace()?;
            if from_dashboard {
                None
            } else {
                match ws.view {
                    WorkspaceView::Principal | WorkspaceView::List => None,
                    WorkspaceView::Task(id) => Some(ws.tasks.iter().position(|t| t.id == id)?),
                }
            }
        };
        let (tab, pane) = self.new_tab(&cwd);
        if from_dashboard {
            self.dashboard = false;
        }
        self.screen = None;
        self.clear_task_cards();
        let ws = self.active_workspace_mut()?;
        match target {
            None => {
                if ws.view != WorkspaceView::Principal {
                    ws.view = WorkspaceView::Principal;
                }
                let at = (ws.active_tab + 1).min(ws.tabs.len());
                ws.tabs.insert(at, tab);
                ws.active_tab = at;
            }
            Some(ki) => {
                let task = &mut ws.tasks[ki];
                let at = (task.active_tab + 1).min(task.tabs.len());
                task.tabs.insert(at, tab);
                task.active_tab = at;
            }
        }
        Some(pane)
    }

    /// Divide el pane enfocado del tab activo.
    pub fn split_focused(&mut self, dir: SplitDir, cwd: PathBuf) -> Option<PaneId> {
        self.active_tab()?;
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

    /// Quita un pane del modelo. Cierra el tab si queda vacío, pero mantiene el
    /// proyecto. Devuelve `true` si se quitó.
    pub fn remove_pane(&mut self, pane: PaneId) -> bool {
        let Some(loc) = self.locate(pane) else {
            return false;
        };
        let ws = &mut self.workspaces[loc.workspace];
        let (tabs, active_tab, task_tabs) = match loc.ctx {
            PaneCtx::Principal => (&mut ws.tabs, &mut ws.active_tab, None),
            PaneCtx::Task(ki) => {
                let task = &mut ws.tasks[ki];
                (
                    &mut task.tabs,
                    &mut task.active_tab,
                    Some([&mut task.main_tab, &mut task.refine_tab]),
                )
            }
        };
        let tab = &mut tabs[loc.tab];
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
                let removed_id = tabs.remove(loc.tab).id;
                if *active_tab >= tabs.len() {
                    *active_tab = tabs.len().saturating_sub(1);
                } else if *active_tab > loc.tab {
                    *active_tab -= 1;
                }
                for task_tab in task_tabs.into_iter().flatten() {
                    if *task_tab == Some(removed_id) {
                        *task_tab = None;
                    }
                }
            }
        }
        true
    }

    pub fn add_task(&mut self, title: String, description: String, created: u64) -> Option<TaskId> {
        let workspace = self.active_workspace()?.id;
        self.add_task_to(workspace, title, description, created)
    }

    pub fn add_task_to(
        &mut self,
        workspace: WorkspaceId,
        title: String,
        description: String,
        created: u64,
    ) -> Option<TaskId> {
        let idx = self.workspaces.iter().position(|w| w.id == workspace)?;
        let id = TaskId(self.alloc_id());
        let task = Task::new(id, title, description, created);
        self.workspaces[idx].tasks.push(task);
        Some(id)
    }

    pub fn add_task_tab(&mut self, task: TaskId, cwd: PathBuf) -> Option<PaneId> {
        let (t, tab_id, pane) = self.push_task_tab(task, cwd)?;
        let has_valid_main = t
            .main_tab
            .is_some_and(|main| t.tabs.iter().any(|existing| existing.id == main));
        if !has_valid_main {
            t.main_tab = Some(tab_id);
        }
        Some(pane)
    }

    pub fn add_refine_tab(&mut self, task: TaskId, cwd: PathBuf) -> Option<PaneId> {
        let (t, tab_id, pane) = self.push_task_tab(task, cwd)?;
        t.refine_tab = Some(tab_id);
        Some(pane)
    }

    fn push_task_tab(&mut self, task: TaskId, cwd: PathBuf) -> Option<(&mut Task, TabId, PaneId)> {
        let target = self
            .workspaces
            .iter()
            .enumerate()
            .find_map(|(wi, w)| w.tasks.iter().position(|t| t.id == task).map(|ki| (wi, ki)))?;
        let (tab, pane) = self.new_tab(&cwd);
        let tab_id = tab.id;
        let ws = &mut self.workspaces[target.0];
        ws.task_card = false;
        let t = &mut ws.tasks[target.1];
        t.tabs.push(tab);
        t.active_tab = t.tabs.len() - 1;
        Some((t, tab_id, pane))
    }

    pub fn refine_task_of_pane(&self, pane: PaneId) -> Option<TaskId> {
        self.workspaces
            .iter()
            .flat_map(|w| &w.tasks)
            .find(|task| {
                task.tabs
                    .iter()
                    .any(|tab| Some(tab.id) == task.refine_tab && tab.tree.contains(pane))
            })
            .map(|task| task.id)
    }

    pub fn remove_task(&mut self, id: TaskId) -> Option<Task> {
        let mut removed = None;
        for w in &mut self.workspaces {
            if let Some(idx) = w.tasks.iter().position(|t| t.id == id) {
                let task = w.tasks.remove(idx);
                if w.view == WorkspaceView::Task(id) {
                    w.view = WorkspaceView::List;
                }
                removed = Some(task);
                break;
            }
        }
        if removed.is_some() {
            if self.screen.map(MainScreen::target) == Some(ReviewTarget::Task(id)) {
                self.screen = None;
            }
            self.clear_task_cards();
        }
        removed
    }

    pub fn move_pending_task(
        &mut self,
        id: TaskId,
        delta: isize,
        visible: impl Fn(&Task) -> bool,
    ) -> bool {
        let Some(ws) = self
            .workspaces
            .iter_mut()
            .find(|w| w.tasks.iter().any(|t| t.id == id))
        else {
            return false;
        };
        let mut pending: Vec<&mut Task> = ws
            .tasks
            .iter_mut()
            .filter(|t| t.status == TaskStatus::Pending)
            .collect();
        pending.sort_by_key(|t| task_order_key(t));
        let Some(from) = pending.iter().position(|t| t.id == id) else {
            return false;
        };
        let to = match delta.signum() {
            -1 => pending[..from].iter().rposition(|t| visible(t)),
            1 => pending[from + 1..]
                .iter()
                .position(|t| visible(t))
                .map(|offset| from + 1 + offset),
            _ => None,
        };
        let Some(to) = to else {
            return false;
        };
        let moved = pending.remove(from);
        pending.insert(to, moved);
        for (order, task) in (0..).zip(pending) {
            task.order = Some(order);
        }
        true
    }

    pub fn task(&self, id: TaskId) -> Option<&Task> {
        self.workspaces
            .iter()
            .flat_map(|w| &w.tasks)
            .find(|t| t.id == id)
    }

    pub fn task_mut(&mut self, id: TaskId) -> Option<&mut Task> {
        self.workspaces
            .iter_mut()
            .flat_map(|w| &mut w.tasks)
            .find(|t| t.id == id)
    }

    pub fn set_view(&mut self, view: WorkspaceView) {
        let Some(ws) = self.active_workspace_mut() else {
            return;
        };
        if let WorkspaceView::Task(id) = view
            && !ws.tasks.iter().any(|t| t.id == id)
        {
            return;
        }
        ws.view = view;
        self.dashboard = false;
        self.screen = None;
        self.clear_task_cards();
    }

    pub fn open_screen(&mut self, screen: MainScreen) -> bool {
        match screen.target() {
            ReviewTarget::Task(id) => {
                if self.task(id).is_none() {
                    return false;
                }
            }
            ReviewTarget::Project(id) => {
                let Some(idx) = self.workspaces.iter().position(|w| w.id == id) else {
                    return false;
                };
                self.active = idx;
            }
        }
        self.screen = Some(screen);
        self.clear_task_cards();
        true
    }

    pub fn review(&self) -> Option<ReviewTarget> {
        match self.screen {
            Some(MainScreen::Review(target)) => Some(target),
            _ => None,
        }
    }

    pub fn review_task(&self) -> Option<TaskId> {
        self.review().and_then(ReviewTarget::task)
    }

    pub fn close_screen(&mut self) -> bool {
        self.screen.take().is_some()
    }

    pub fn toggle_dashboard(&mut self) -> bool {
        if self.workspaces.is_empty() {
            return false;
        }
        if self.screen.take().is_some() {
            self.dashboard = true;
            self.clear_task_cards();
            return true;
        }
        self.dashboard = !self.dashboard;
        self.clear_task_cards();
        true
    }

    pub fn activate_workspace(&mut self, i: usize) -> bool {
        if i >= self.workspaces.len() {
            return false;
        }
        let changed = self.active != i || self.dashboard || self.screen.is_some();
        self.active = i;
        self.dashboard = false;
        self.screen = None;
        self.clear_task_cards();
        changed
    }

    pub fn open_task_view(&mut self, id: TaskId) -> bool {
        let Some(wi) = self
            .workspaces
            .iter()
            .position(|w| w.tasks.iter().any(|t| t.id == id))
        else {
            return false;
        };
        self.active = wi;
        self.workspaces[wi].view = WorkspaceView::Task(id);
        self.dashboard = false;
        self.screen = None;
        self.clear_task_cards();
        if self
            .task(id)
            .is_some_and(|t| t.status == TaskStatus::Pending && t.proposal.is_some())
        {
            self.workspaces[wi].open_task_card();
        }
        true
    }

    pub fn toggle_task_list(&mut self) -> bool {
        let was_overlay = self.dashboard || self.screen.is_some();
        let Some(ws) = self.active_workspace_mut() else {
            return false;
        };
        if was_overlay {
            if ws.view != WorkspaceView::List {
                ws.prev_view = ws.view;
                ws.view = WorkspaceView::List;
            }
            self.dashboard = false;
            self.screen = None;
            self.clear_task_cards();
            return true;
        }
        if ws.view != WorkspaceView::List {
            ws.prev_view = ws.view;
            ws.view = WorkspaceView::List;
        } else {
            ws.view = match ws.prev_view {
                WorkspaceView::Task(id) if ws.tasks.iter().any(|t| t.id == id) => {
                    WorkspaceView::Task(id)
                }
                _ => WorkspaceView::Principal,
            };
        }
        self.clear_task_cards();
        true
    }

    pub fn tasks_store(&self) -> TasksStore {
        let mut projects: Vec<ProjectTasks> = self
            .workspaces
            .iter()
            .filter(|w| !w.tasks.is_empty() || w.view != WorkspaceView::Principal)
            .map(|w| ProjectTasks {
                workspace: w.id,
                root: w.root.clone(),
                view: w.view,
                tasks: w.tasks.clone(),
            })
            .collect();
        projects.extend(self.detached_tasks.iter().cloned());
        TasksStore {
            version: TasksStore::VERSION,
            projects,
        }
    }

    pub fn attach_tasks(&mut self, store: TasksStore) {
        let mut matched = vec![false; self.workspaces.len()];
        for entry in store.projects {
            let target = self
                .workspaces
                .iter()
                .position(|w| w.id == entry.workspace)
                .or_else(|| self.workspaces.iter().position(|w| w.root == entry.root));
            if let Some(idx) = target {
                let ws = &mut self.workspaces[idx];
                if !matched[idx] {
                    ws.view = entry.view;
                    matched[idx] = true;
                }
                ws.tasks.extend(entry.tasks);
            } else {
                self.detached_tasks.push(entry);
            }
        }
        self.sanitize();
    }

    pub fn remove_workspace(&mut self, id: WorkspaceId) -> bool {
        let Some(idx) = self.workspaces.iter().position(|w| w.id == id) else {
            return false;
        };
        let ws = self.workspaces.remove(idx);
        let closes_screen = match self.screen.map(MainScreen::target) {
            Some(ReviewTarget::Project(wid)) => wid == id,
            Some(ReviewTarget::Task(tid)) => ws.tasks.iter().any(|t| t.id == tid),
            None => false,
        };
        if closes_screen {
            self.screen = None;
        }
        if !ws.tasks.is_empty() {
            self.detached_tasks.push(ProjectTasks {
                workspace: ws.id,
                root: ws.root,
                view: ws.view,
                tasks: ws.tasks,
            });
        }
        if self.active >= self.workspaces.len() {
            self.active = self.workspaces.len().saturating_sub(1);
        } else if self.active > idx {
            self.active -= 1;
        }
        if self.workspaces.is_empty() {
            self.dashboard = false;
            self.screen = None;
        }
        self.clear_task_cards();
        true
    }

    /// Enfoca un pane, cambiando de proyecto y tab si hace falta.
    pub fn focus_pane(&mut self, pane: PaneId) -> bool {
        let Some(loc) = self.locate(pane) else {
            return false;
        };
        self.dashboard = false;
        self.screen = None;
        self.clear_task_cards();
        self.active = loc.workspace;
        let ws = &mut self.workspaces[loc.workspace];
        let tab = match loc.ctx {
            PaneCtx::Principal => {
                ws.view = WorkspaceView::Principal;
                ws.active_tab = loc.tab;
                &mut ws.tabs[loc.tab]
            }
            PaneCtx::Task(ki) => {
                let tid = ws.tasks[ki].id;
                ws.view = WorkspaceView::Task(tid);
                let task = &mut ws.tasks[ki];
                task.active_tab = loc.tab;
                &mut task.tabs[loc.tab]
            }
        };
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
            self.dashboard = false;
            self.screen = None;
            self.clear_task_cards();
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
        if self.dashboard || self.screen.is_some() {
            return;
        }
        let Some(ws) = self.active_workspace_mut() else {
            return;
        };
        let (active_tab, len) = match ws.view {
            WorkspaceView::Principal => (&mut ws.active_tab, ws.tabs.len()),
            WorkspaceView::Task(id) => {
                let Some(task) = ws.tasks.iter_mut().find(|t| t.id == id) else {
                    return;
                };
                (&mut task.active_tab, task.tabs.len())
            }
            WorkspaceView::List => return,
        };
        let n = len as isize;
        if n > 0 {
            *active_tab = ((*active_tab as isize + delta).rem_euclid(n)) as usize;
        }
    }

    /// Borra la información de reanudación de todos los panes de todos los tabs.
    /// Devuelve `true` si cambió alguno.
    pub fn clear_resume(&mut self) -> bool {
        let mut changed = false;
        for w in &mut self.workspaces {
            for t in w
                .tabs
                .iter_mut()
                .chain(w.tasks.iter_mut().flat_map(|task| task.tabs.iter_mut()))
            {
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
        for w in &mut self.workspaces {
            if w.active_tab >= w.tabs.len() {
                w.active_tab = 0;
            }
            for t in &mut w.tabs {
                if !t.tree.contains(t.focused) {
                    t.focused = t.tree.first_leaf();
                }
            }
            for task in &mut w.tasks {
                if task.active_tab >= task.tabs.len() {
                    task.active_tab = 0;
                }
                for t in &mut task.tabs {
                    if !t.tree.contains(t.focused) {
                        t.focused = t.tree.first_leaf();
                    }
                }
                for task_tab in [&mut task.main_tab, &mut task.refine_tab] {
                    if let Some(id) = *task_tab
                        && !task.tabs.iter().any(|t| t.id == id)
                    {
                        *task_tab = None;
                    }
                }
            }
            if let WorkspaceView::Task(id) = w.view
                && !w.tasks.iter().any(|t| t.id == id)
            {
                w.view = WorkspaceView::Principal;
            }
        }
        if self.active >= self.workspaces.len() {
            self.active = 0;
        }
        let mut max = 0u64;
        for w in &self.workspaces {
            max = max.max(w.id.0);
            for t in &w.tabs {
                max = max.max(t.id.0);
                for p in t.tree.leaves() {
                    max = max.max(p.0);
                }
            }
            for task in &w.tasks {
                max = max.max(task.id.0);
                for t in &task.tabs {
                    max = max.max(t.id.0);
                    for p in t.tree.leaves() {
                        max = max.max(p.0);
                    }
                }
            }
        }
        for p in &self.detached_tasks {
            max = max.max(p.workspace.0);
            for task in &p.tasks {
                max = max.max(task.id.0);
                for t in &task.tabs {
                    max = max.max(t.id.0);
                    for pane in t.tree.leaves() {
                        max = max.max(pane.0);
                    }
                }
            }
        }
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
    fn open_folder_rules() {
        let base = std::env::temp_dir().join(format!("hw-open-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let sub = repo.join("src");
        let otro = base.join("otro");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&otro).unwrap();

        let mut s = Session::new();

        // Carpeta nueva: crea proyecto y devuelve su pane.
        let p1 = s.open_folder(repo.clone()).expect("debe crear pane");
        assert_eq!(s.workspaces.len(), 1);
        assert_eq!(s.active, 0);
        assert_eq!(s.workspaces[0].root, repo);
        assert_eq!(s.focused_pane(), Some(p1));

        // Misma carpeta dos veces: no duplica ni crea tab.
        assert_eq!(s.open_folder(repo.clone()), None);
        assert_eq!(s.workspaces.len(), 1);
        assert_eq!(s.workspaces[0].tabs.len(), 1);
        assert_eq!(s.active, 0);

        // Subcarpeta de un repo ya abierto: agrega tab en ese proyecto con cwd = sub.
        let p2 = s.open_folder(sub.clone()).expect("debe crear tab");
        assert_eq!(s.workspaces.len(), 1);
        assert_eq!(s.workspaces[0].tabs.len(), 2);
        assert_eq!(s.workspaces[0].active_tab, 1);
        assert_eq!(s.focused_pane(), Some(p2));
        assert_eq!(s.pane_meta(p2).unwrap().cwd, sub);

        // Reabrir la misma subcarpeta desde otro tab no crea tab y enfoca el existente.
        assert!(s.focus_pane(p1));
        assert_eq!(s.workspaces[0].active_tab, 0);
        assert_eq!(s.open_folder(sub.clone()), None);
        assert_eq!(s.workspaces[0].tabs.len(), 2);
        assert_eq!(s.workspaces[0].active_tab, 1);
        assert_eq!(s.focused_pane(), Some(p2));

        // Un pane con ese cwd dentro de un split también se reutiliza.
        let sub_split = repo.join("tests");
        std::fs::create_dir_all(&sub_split).unwrap();
        assert!(s.focus_pane(p1));
        let p_split = s
            .split_focused(SplitDir::Horizontal, sub_split.clone())
            .expect("debe dividir pane");
        assert!(s.focus_pane(p2));
        assert_eq!(s.workspaces[0].active_tab, 1);
        assert_eq!(s.open_folder(sub_split.clone()), None);
        assert_eq!(s.workspaces[0].tabs.len(), 2);
        assert_eq!(s.workspaces[0].active_tab, 0);
        assert_eq!(s.focused_pane(), Some(p_split));

        // Varias carpetas seguidas: la última queda activa; volver a abrir la
        // primera solo la reactiva sin duplicar ni crear tabs.
        let tercero = base.join("tercero");
        std::fs::create_dir_all(&tercero).unwrap();
        let p3 = s
            .open_folder(otro.clone())
            .expect("debe crear segundo proyecto");
        let p4 = s
            .open_folder(tercero.clone())
            .expect("debe crear tercer proyecto");
        assert_eq!(s.workspaces.len(), 3);
        assert_eq!(s.active, 2);
        assert_eq!(s.workspaces[1].root, otro);
        assert_eq!(s.workspaces[2].root, tercero);
        assert_ne!(p3, p4);
        assert_eq!(s.focused_pane(), Some(p4));

        // Reabrir la subcarpeta desde otro proyecto vuelve al proyecto, tab y pane existentes.
        assert_eq!(s.open_folder(sub.clone()), None);
        assert_eq!(s.workspaces.len(), 3);
        assert_eq!(s.active, 0);
        assert_eq!(s.workspaces[0].tabs.len(), 2);
        assert_eq!(s.workspaces[0].active_tab, 1);
        assert_eq!(s.focused_pane(), Some(p2));

        // Volver a abrir la raíz desde otro proyecto la activa sin crear nada.
        assert_eq!(s.open_folder(otro.clone()), None);
        assert_eq!(s.active, 1);
        assert_eq!(s.open_folder(repo.clone()), None);
        assert_eq!(s.workspaces.len(), 3);
        assert_eq!(s.active, 0);
        assert_eq!(s.workspaces[0].tabs.len(), 2);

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
        let q1 = s.add_workspace("/tmp/b".into());
        assert_eq!(s.active, 1);
        assert!(s.focus_pane(p2));
        assert_eq!(s.active, 0);
        assert_eq!(s.workspaces[0].active_tab, 1);
        assert!(s.remove_pane(p3));
        assert_eq!(s.focused_pane(), Some(p2));
        assert!(s.remove_pane(p2));
        assert_eq!(s.workspaces[0].tabs.len(), 1);
        assert!(s.remove_pane(p1));
        assert_eq!(s.workspaces.len(), 2);
        assert_eq!(s.active, 0);
        assert_eq!(s.workspaces[0].name, "a");
        assert!(s.workspaces[0].tabs.is_empty());
        assert_eq!(s.workspaces[0].active_tab, 0);
        assert_eq!(s.active_tab(), None);
        assert_eq!(s.focused_pane(), None);
        assert_eq!(s.workspaces[1].name, "b");
        assert_eq!(s.workspaces[1].tabs.len(), 1);
        assert_eq!(s.workspaces[1].active_tab().unwrap().focused, q1);
    }

    #[test]
    fn remove_workspace_adjusts_active() {
        let mut s = Session::new();
        s.add_workspace("/tmp/a".into());
        s.add_workspace("/tmp/b".into());
        s.add_workspace("/tmp/c".into());
        s.add_workspace("/tmp/d".into());
        let ids: Vec<WorkspaceId> = s.workspaces.iter().map(|w| w.id).collect();
        s.active = 2;

        assert!(!s.remove_workspace(WorkspaceId(999)));
        assert_eq!(s.workspaces.len(), 4);
        assert_eq!(s.active, 2);

        assert!(s.remove_workspace(ids[0]));
        assert_eq!(s.active, 1);
        assert_eq!(s.active_workspace().unwrap().name, "c");

        assert!(s.remove_workspace(ids[3]));
        assert_eq!(s.active, 1);
        assert_eq!(s.active_workspace().unwrap().name, "c");

        assert!(s.remove_workspace(ids[2]));
        assert_eq!(s.workspaces.len(), 1);
        assert_eq!(s.active, 0);
        assert_eq!(s.active_workspace().unwrap().name, "b");

        s.add_workspace("/tmp/e".into());
        let id_b = s.workspaces[0].id;
        let id_e = s.workspaces[1].id;
        s.active = 0;
        assert!(s.remove_workspace(id_b));
        assert_eq!(s.active, 0);
        assert_eq!(s.active_workspace().unwrap().name, "e");

        assert!(s.remove_workspace(id_e));
        assert!(s.workspaces.is_empty());
        assert_eq!(s.active, 0);
        assert_eq!(s.active_workspace(), None);
    }

    #[test]
    fn sanitize_keeps_empty_workspaces() {
        let mut s = Session::new();
        let p1 = s.add_workspace("/tmp/a".into());
        let _p2 = s.add_workspace("/tmp/b".into());
        assert!(s.remove_pane(p1));
        s.workspaces[0].active_tab = 5;
        s.next_id = 0;
        s.sanitize();
        assert_eq!(s.workspaces.len(), 2);
        assert_eq!(s.workspaces[0].name, "a");
        assert!(s.workspaces[0].tabs.is_empty());
        assert_eq!(s.workspaces[0].active_tab, 0);
        assert!(s.next_id > s.workspaces[1].id.0);
    }

    #[test]
    fn open_folder_on_empty_workspace() {
        let base =
            std::env::temp_dir().join(format!("hw-open-folder-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let sub = repo.join("src");
        let otro = base.join("otro");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&otro).unwrap();

        let mut s = Session::new();
        let p1 = s.open_folder(repo.clone()).unwrap();
        let _p2 = s.open_folder(otro.clone()).unwrap();
        assert!(s.remove_pane(p1));
        assert_eq!(s.active, 1);
        assert!(s.workspaces[0].tabs.is_empty());

        let reopened_root = s.open_folder(repo.clone()).expect("debe abrir tab en raíz");
        assert_eq!(s.active, 0);
        assert_eq!(s.workspaces[0].tabs.len(), 1);
        assert_eq!(s.workspaces[0].active_tab, 0);
        assert_eq!(s.focused_pane(), Some(reopened_root));
        assert_eq!(s.pane_meta(reopened_root).unwrap().cwd, repo);

        assert!(s.remove_pane(reopened_root));
        s.active = 1;
        let reopened_sub = s
            .open_folder(sub.clone())
            .expect("debe abrir tab en subcarpeta");
        assert_eq!(s.active, 0);
        assert_eq!(s.workspaces[0].tabs.len(), 1);
        assert_eq!(s.workspaces[0].active_tab, 0);
        assert_eq!(s.focused_pane(), Some(reopened_sub));
        assert_eq!(s.pane_meta(reopened_sub).unwrap().cwd, sub);

        let _ = std::fs::remove_dir_all(&base);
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

    #[test]
    fn session_json_omite_tasks_y_view() {
        let mut s = Session::new();
        s.add_workspace("/tmp/a".into());
        let tid = s.add_task("t1".into(), "desc".into(), 100).unwrap();
        s.set_view(WorkspaceView::Task(tid));
        s.add_tab("/tmp/a-wt".into()).unwrap();

        let serialized = serde_json::to_string(&s).unwrap();
        assert!(!serialized.contains("\"tasks\""));
        assert!(!serialized.contains("\"view\""));

        let legacy = r#"{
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
        let loaded: Session = serde_json::from_str(legacy).unwrap();
        assert_eq!(loaded.workspaces.len(), 1);
        assert!(loaded.workspaces[0].tasks.is_empty());
        assert_eq!(loaded.workspaces[0].view, WorkspaceView::Principal);
    }

    #[test]
    fn gestion_de_tareas_y_vistas() {
        use crate::task::TaskStatus;

        let mut s = Session::new();
        assert_eq!(s.add_task("sin-ws".into(), String::new(), 1), None);

        s.add_workspace("/tmp/a".into());
        let t1 = s.add_task("primera".into(), "detalles".into(), 10).unwrap();
        let t2 = s.add_task("segunda".into(), String::new(), 20).unwrap();

        assert_eq!(s.workspaces[0].tasks.len(), 2);
        assert_eq!(s.workspaces[0].tasks[0].id, t1);
        assert_eq!(s.workspaces[0].tasks[1].id, t2);
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);

        let task1 = s.task(t1).unwrap();
        assert_eq!(task1.title, "primera");
        assert_eq!(task1.description, "detalles");
        assert_eq!(task1.status, TaskStatus::Pending);
        assert!(task1.tabs.is_empty());
        assert_eq!(task1.created, 10);

        s.task_mut(t1).unwrap().title = "editada".into();
        assert_eq!(s.task(t1).unwrap().title, "editada");
        assert!(s.task(TaskId(999)).is_none());

        s.set_view(WorkspaceView::List);
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);
        assert!(s.active_tab().is_none());
        assert!(s.focused_pane().is_none());

        s.set_view(WorkspaceView::Task(TaskId(999)));
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);

        s.add_workspace("/tmp/b".into());
        s.set_view(WorkspaceView::Task(t1));
        assert_eq!(s.workspaces[1].view, WorkspaceView::Principal);

        s.active = 0;
        s.set_view(WorkspaceView::Task(t1));
        assert_eq!(s.workspaces[0].view, WorkspaceView::Task(t1));
        assert!(s.active_tab().is_none());

        let removed_other = s.remove_task(t2).unwrap();
        assert_eq!(removed_other.id, t2);
        assert_eq!(s.workspaces[0].view, WorkspaceView::Task(t1));

        let removed_viewed = s.remove_task(t1).unwrap();
        assert_eq!(removed_viewed.id, t1);
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);
        assert!(s.remove_task(t1).is_none());
    }

    fn session_with_pending(count: u64) -> (Session, Vec<TaskId>) {
        let mut s = Session::new();
        s.add_workspace("/tmp/a".into());
        let ids = (1..=count)
            .map(|n| s.add_task(format!("t{n}"), String::new(), n * 10).unwrap())
            .collect();
        (s, ids)
    }

    fn listed(s: &Session, workspace: usize) -> Vec<TaskId> {
        crate::task::sort_for_list(
            s.workspaces[workspace]
                .tasks
                .iter()
                .map(|t| (t, None, None)),
        )
        .into_iter()
        .map(|(t, _)| t.id)
        .collect()
    }

    #[test]
    fn mover_una_pendiente_arriba_y_abajo_renumera_y_deja_las_nuevas_al_final() {
        let (mut s, ids) = session_with_pending(3);
        assert_eq!(listed(&s, 0), ids);

        assert!(s.move_pending_task(ids[2], -1, |_| true));
        assert_eq!(listed(&s, 0), vec![ids[0], ids[2], ids[1]]);
        let orders: Vec<_> = ids.iter().map(|&id| s.task(id).unwrap().order).collect();
        assert_eq!(orders, vec![Some(0), Some(2), Some(1)]);

        assert!(s.move_pending_task(ids[0], 1, |_| true));
        assert_eq!(listed(&s, 0), vec![ids[2], ids[0], ids[1]]);

        let new = s.add_task("nueva".into(), String::new(), 1).unwrap();
        assert_eq!(listed(&s, 0), vec![ids[2], ids[0], ids[1], new]);
    }

    #[test]
    fn mover_en_los_extremos_o_sin_que_corresponda_no_cambia_nada() {
        let (mut s, ids) = session_with_pending(3);
        s.task_mut(ids[1]).unwrap().status = TaskStatus::Active;
        let before = s.workspaces[0].tasks.clone();

        assert!(!s.move_pending_task(ids[0], -1, |_| true));
        assert!(!s.move_pending_task(ids[2], 1, |_| true));
        assert!(!s.move_pending_task(ids[0], 0, |_| true));
        assert!(!s.move_pending_task(ids[1], 1, |_| true));
        assert!(!s.move_pending_task(TaskId(999), 1, |_| true));
        assert_eq!(s.workspaces[0].tasks, before);

        let (mut s, ids) = session_with_pending(1);
        assert!(!s.move_pending_task(ids[0], -1, |_| true));
        assert!(!s.move_pending_task(ids[0], 1, |_| true));
        assert_eq!(s.task(ids[0]).unwrap().order, None);
    }

    #[test]
    fn mover_salta_las_pendientes_ocultas() {
        let (mut s, ids) = session_with_pending(5);
        let hidden = [ids[1], ids[2], ids[4]];
        let visible = |t: &Task| !hidden.contains(&t.id);

        assert!(s.move_pending_task(ids[0], 1, visible));
        assert_eq!(listed(&s, 0), vec![ids[1], ids[2], ids[3], ids[0], ids[4]]);
        assert!(!s.move_pending_task(ids[0], 1, visible));

        assert!(s.move_pending_task(ids[0], -1, visible));
        assert_eq!(listed(&s, 0), vec![ids[1], ids[2], ids[0], ids[3], ids[4]]);
        assert!(!s.move_pending_task(ids[0], -1, visible));
    }

    #[test]
    fn mover_no_toca_las_tareas_en_curso_ni_las_de_otro_proyecto() {
        let (mut s, ids) = session_with_pending(3);
        s.task_mut(ids[1]).unwrap().status = TaskStatus::Active;
        s.task_mut(ids[1]).unwrap().order = Some(7);
        s.add_workspace("/tmp/b".into());
        s.add_task("b1".into(), String::new(), 1).unwrap();
        s.add_task("b2".into(), String::new(), 2).unwrap();
        let other = s.workspaces[1].tasks.clone();

        assert!(s.move_pending_task(ids[2], -1, |_| true));
        assert_eq!(listed(&s, 0), vec![ids[1], ids[2], ids[0]]);
        assert_eq!(s.task(ids[1]).unwrap().order, Some(7));
        assert_eq!(s.workspaces[1].tasks, other);
    }

    #[test]
    fn operaciones_de_panes_en_tareas_y_vistas() {
        use crate::resume::ResumeInfo;

        let mut s = Session::new();
        let p_main = s.add_workspace("/tmp/a".into());
        let tid = s.add_task("feat".into(), "desc".into(), 42).unwrap();

        s.set_view(WorkspaceView::List);
        assert!(
            s.split_focused(SplitDir::Horizontal, "/tmp/a".into())
                .is_none()
        );
        let p_from_list = s.add_tab("/tmp/a/sub".into()).unwrap();
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);
        assert_eq!(s.workspaces[0].tabs.len(), 2);
        assert_eq!(s.focused_pane(), Some(p_from_list));

        s.set_view(WorkspaceView::Task(tid));
        assert!(
            s.split_focused(SplitDir::Horizontal, "/tmp/wt".into())
                .is_none()
        );
        let tp1 = s.add_tab("/tmp/wt".into()).unwrap();
        let main_tab_id = s.active_tab().unwrap().id;
        s.task_mut(tid).unwrap().main_tab = Some(main_tab_id);

        let tp_split = s
            .split_focused(SplitDir::Vertical, "/tmp/wt/src".into())
            .unwrap();
        let tp2 = s.add_tab("/tmp/wt/other".into()).unwrap();

        assert_eq!(s.task(tid).unwrap().tabs.len(), 2);
        assert_eq!(s.task(tid).unwrap().active_tab, 1);
        assert_eq!(s.focused_pane(), Some(tp2));

        let loc_main = s.locate(p_main).unwrap();
        assert_eq!(
            loc_main,
            PaneLoc {
                workspace: 0,
                ctx: PaneCtx::Principal,
                tab: 0,
            }
        );
        let loc_tp1 = s.locate(tp1).unwrap();
        assert_eq!(
            loc_tp1,
            PaneLoc {
                workspace: 0,
                ctx: PaneCtx::Task(0),
                tab: 0,
            }
        );
        let loc_tp2 = s.locate(tp2).unwrap();
        assert_eq!(
            loc_tp2,
            PaneLoc {
                workspace: 0,
                ctx: PaneCtx::Task(0),
                tab: 1,
            }
        );

        assert_eq!(s.tab_at(loc_tp1).unwrap().id, main_tab_id);
        s.tab_at_mut(loc_tp2).unwrap().name = Some("extra".into());
        assert_eq!(s.tab_at(loc_tp2).unwrap().name.as_deref(), Some("extra"));
        assert!(
            s.tab_at(PaneLoc {
                workspace: 0,
                ctx: PaneCtx::Task(9),
                tab: 0,
            })
            .is_none()
        );

        assert_eq!(
            s.pane_meta(tp_split).unwrap().cwd,
            PathBuf::from("/tmp/wt/src")
        );
        s.pane_meta_mut(tp1).unwrap().name = Some("agente".into());
        assert_eq!(s.pane_meta(tp1).unwrap().name.as_deref(), Some("agente"));

        let all = s.all_panes();
        assert_eq!(all, vec![p_main, p_from_list, tp1, tp_split, tp2]);

        let resume = ResumeInfo::new(
            "claude",
            "550e8400-e29b-41d4-a716-446655440000",
            "/tmp/wt".into(),
        )
        .unwrap();
        s.pane_meta_mut(tp1).unwrap().resume = Some(resume);
        assert!(s.clear_resume());
        assert!(s.pane_meta(tp1).unwrap().resume.is_none());
        assert!(!s.clear_resume());

        s.cycle_tab(1);
        assert_eq!(s.task(tid).unwrap().active_tab, 0);
        assert_eq!(s.focused_pane(), Some(tp_split));

        assert!(s.focus_pane(p_main));
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);
        assert_eq!(s.workspaces[0].active_tab, 0);
        assert_eq!(s.focused_pane(), Some(p_main));

        assert!(s.focus_pane(tp2));
        assert_eq!(s.workspaces[0].view, WorkspaceView::Task(tid));
        assert_eq!(s.task(tid).unwrap().active_tab, 1);
        assert_eq!(s.focused_pane(), Some(tp2));

        assert!(s.remove_pane(tp_split));
        assert_eq!(s.task(tid).unwrap().tabs.len(), 2);
        assert_eq!(s.task(tid).unwrap().main_tab, Some(main_tab_id));

        assert!(s.remove_pane(tp1));
        assert_eq!(s.task(tid).unwrap().tabs.len(), 1);
        assert_eq!(s.task(tid).unwrap().active_tab, 0);
        assert_eq!(s.task(tid).unwrap().main_tab, None);

        assert!(s.remove_pane(tp2));
        assert!(s.task(tid).is_some());
        assert!(s.task(tid).unwrap().tabs.is_empty());
        assert_eq!(s.task(tid).unwrap().active_tab, 0);
        assert!(s.active_tab().is_none());
        assert!(s.focused_pane().is_none());
    }

    #[test]
    fn open_folder_trabaja_solo_con_principal() {
        let base = std::env::temp_dir().join(format!("hw-open-folder-task-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        let sub = repo.join("src");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();

        let mut s = Session::new();
        let p_root = s.open_folder(repo.clone()).unwrap();
        let tid = s.add_task("t".into(), String::new(), 1).unwrap();
        s.set_view(WorkspaceView::Task(tid));
        let _p_task = s.add_tab(sub.clone()).unwrap();

        let p_sub = s.open_folder(sub.clone()).unwrap();
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);
        assert_eq!(s.workspaces[0].tabs.len(), 2);
        assert_eq!(s.task(tid).unwrap().tabs.len(), 1);
        assert_eq!(s.focused_pane(), Some(p_sub));

        s.set_view(WorkspaceView::List);
        assert_eq!(s.open_folder(repo.clone()), None);
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);

        s.set_view(WorkspaceView::Task(tid));
        assert!(s.remove_pane(p_root));
        assert!(s.remove_pane(p_sub));
        assert!(s.workspaces[0].tabs.is_empty());
        let p_reopened = s.open_folder(repo.clone()).unwrap();
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);
        assert_eq!(s.workspaces[0].tabs.len(), 1);
        assert_eq!(s.focused_pane(), Some(p_reopened));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sanitize_corrige_tareas_y_ids_altos() {
        let mut s = Session::new();
        s.add_workspace("/tmp/a".into());
        let tid = s.add_task("t".into(), String::new(), 1).unwrap();
        s.set_view(WorkspaceView::Task(tid));
        let tp = s.add_tab("/tmp/wt".into()).unwrap();

        {
            let task = s.task_mut(tid).unwrap();
            task.id = TaskId(500);
            task.active_tab = 7;
            task.main_tab = Some(TabId(999));
            task.tabs[0].id = TabId(600);
            task.tabs[0].tree = PaneTree::leaf(PaneId(700));
            task.tabs[0].focused = tp;
            task.tabs[0].panes.clear();
        }
        s.workspaces[0].view = WorkspaceView::Task(TaskId(1234));
        s.next_id = 1;

        s.sanitize();

        let ws = &s.workspaces[0];
        assert_eq!(ws.view, WorkspaceView::Principal);
        let task = &ws.tasks[0];
        assert_eq!(task.active_tab, 0);
        assert_eq!(task.main_tab, None);
        assert_eq!(task.tabs[0].focused, PaneId(700));
        assert!(s.next_id > 700);
    }

    #[test]
    fn tasks_store_filtra_proyectos_y_conserva_huerfanas() {
        let mut s = Session::new();
        s.add_workspace("/tmp/solo-principal".into());
        s.add_workspace("/tmp/solo-lista".into());
        s.set_view(WorkspaceView::List);
        s.add_workspace("/tmp/con-tarea".into());
        let tid = s.add_task("t1".into(), "desc".into(), 10).unwrap();

        let orphan = ProjectTasks {
            workspace: WorkspaceId(900),
            root: PathBuf::from("/tmp/borrado"),
            view: WorkspaceView::List,
            tasks: vec![Task::new(TaskId(901), "huerfana".into(), String::new(), 5)],
        };
        s.detached_tasks.push(orphan.clone());

        let store = s.tasks_store();
        assert_eq!(store.version, TasksStore::VERSION);
        assert_eq!(store.projects.len(), 3);
        assert_eq!(store.projects[0].root, PathBuf::from("/tmp/solo-lista"));
        assert_eq!(store.projects[0].view, WorkspaceView::List);
        assert!(store.projects[0].tasks.is_empty());
        assert_eq!(store.projects[1].root, PathBuf::from("/tmp/con-tarea"));
        assert_eq!(store.projects[1].view, WorkspaceView::Principal);
        assert_eq!(store.projects[1].tasks.len(), 1);
        assert_eq!(store.projects[1].tasks[0].id, tid);
        assert_eq!(store.projects[2], orphan);
    }

    #[test]
    fn attach_tasks_asocia_por_raiz_y_concatena_duplicados() {
        let mut s = Session::new();
        s.add_workspace("/tmp/proyecto".into());
        let ws_id = s.workspaces[0].id;
        assert_ne!(ws_id, WorkspaceId(50));

        let t1 = Task::new(TaskId(51), "primera".into(), String::new(), 1);
        let t2 = Task::new(TaskId(52), "segunda".into(), String::new(), 2);
        let store = TasksStore {
            version: TasksStore::VERSION,
            projects: vec![
                ProjectTasks {
                    workspace: WorkspaceId(50),
                    root: PathBuf::from("/tmp/proyecto"),
                    view: WorkspaceView::Task(TaskId(52)),
                    tasks: vec![t1.clone()],
                },
                ProjectTasks {
                    workspace: WorkspaceId(60),
                    root: PathBuf::from("/tmp/proyecto"),
                    view: WorkspaceView::List,
                    tasks: vec![t2.clone()],
                },
            ],
        };

        s.attach_tasks(store);

        assert!(s.detached_tasks.is_empty());
        assert_eq!(s.workspaces[0].tasks, vec![t1, t2]);
        assert_eq!(s.workspaces[0].view, WorkspaceView::Task(TaskId(52)));
    }

    #[test]
    fn attach_tasks_conserva_huerfanas_y_protege_next_id() {
        let mut s = Session::new();
        s.add_workspace("/tmp/a".into());
        let orphan_tab = Tab {
            id: TabId(810),
            name: None,
            tree: PaneTree::leaf(PaneId(820)),
            focused: PaneId(820),
            zoomed: false,
            panes: BTreeMap::from([(
                PaneId(820),
                PaneMeta {
                    cwd: PathBuf::from("/tmp/wt"),
                    name: None,
                    resume: None,
                },
            )]),
        };
        let mut orphan_task = Task::new(TaskId(805), "vieja".into(), String::new(), 99);
        orphan_task.tabs.push(orphan_tab);
        let orphan = ProjectTasks {
            workspace: WorkspaceId(800),
            root: PathBuf::from("/tmp/otro"),
            view: WorkspaceView::Task(TaskId(805)),
            tasks: vec![orphan_task],
        };

        s.attach_tasks(TasksStore {
            version: TasksStore::VERSION,
            projects: vec![orphan.clone()],
        });

        assert!(s.workspaces[0].tasks.is_empty());
        assert_eq!(s.detached_tasks, vec![orphan.clone()]);
        assert_eq!(s.tasks_store().projects, vec![orphan]);
        assert!(s.next_id > 820);

        let serialized = serde_json::to_string(&s).unwrap();
        assert!(!serialized.contains("detached_tasks"));
    }

    #[test]
    fn workspace_helpers_por_contexto() {
        let mut s = Session::new();
        let p0 = s.add_workspace("/tmp/repo".into());
        let p1 = s.add_tab("/tmp/repo/sub".into()).unwrap();
        let main_tab0 = s.workspaces[0].tabs[0].id;
        let main_tab1 = s.workspaces[0].tabs[1].id;

        let t1 = s.add_task("primera".into(), String::new(), 1).unwrap();
        let t2 = s.add_task("segunda".into(), String::new(), 2).unwrap();

        let ws = &mut s.workspaces[0];
        assert_eq!(ws.current_tabs().len(), 2);
        assert_eq!(ws.current_active_index(), Some(1));
        assert_eq!(ws.current_root(), Path::new("/tmp/repo"));
        assert!(ws.set_current_active(0));
        assert_eq!(ws.current_active_index(), Some(0));
        assert!(!ws.set_current_active(2));
        assert_eq!(ws.current_active_index(), Some(0));

        ws.view = WorkspaceView::List;
        assert!(ws.current_tabs().is_empty());
        assert_eq!(ws.current_active_index(), None);
        assert!(!ws.set_current_active(0));
        assert_eq!(ws.current_root(), Path::new("/tmp/repo"));

        s.set_view(WorkspaceView::Task(t1));
        assert!(s.workspaces[0].current_tabs().is_empty());
        assert_eq!(s.workspaces[0].current_active_index(), None);
        assert!(!s.workspaces[0].set_current_active(0));
        assert_eq!(s.workspaces[0].current_root(), Path::new("/tmp/repo"));

        s.task_mut(t1).unwrap().worktree = Some(PathBuf::from("/tmp/wt/primera"));
        assert_eq!(s.workspaces[0].current_root(), Path::new("/tmp/wt/primera"));

        let _tp0 = s.add_tab("/tmp/wt/primera".into()).unwrap();
        let _tp1 = s.add_tab("/tmp/wt/primera/src".into()).unwrap();
        let task_tab0 = s.task(t1).unwrap().tabs[0].id;
        let task_tab1 = s.task(t1).unwrap().tabs[1].id;

        let ws = &mut s.workspaces[0];
        assert_eq!(ws.current_tabs().len(), 2);
        assert_eq!(ws.current_active_index(), Some(1));
        assert!(ws.set_current_active(0));
        assert_eq!(ws.current_active_index(), Some(0));
        assert!(!ws.set_current_active(2));
        assert_eq!(ws.active_tab, 0);

        s.set_view(WorkspaceView::Task(t2));
        let _tp2 = s.add_tab("/tmp/repo".into()).unwrap();
        let task2_tab = s.task(t2).unwrap().tabs[0].id;

        let ws = &mut s.workspaces[0];
        let all_ids: Vec<TabId> = ws.all_tabs().map(|t| t.id).collect();
        assert_eq!(
            all_ids,
            vec![main_tab0, main_tab1, task_tab0, task_tab1, task2_tab]
        );

        let ctx_rows: Vec<(Option<&str>, usize, TabId)> = ws
            .all_tabs_with_context()
            .map(|(task, idx, tab)| (task.map(|t| t.title.as_str()), idx, tab.id))
            .collect();
        assert_eq!(
            ctx_rows,
            vec![
                (None, 0, main_tab0),
                (None, 1, main_tab1),
                (Some("primera"), 0, task_tab0),
                (Some("primera"), 1, task_tab1),
                (Some("segunda"), 0, task2_tab),
            ]
        );

        assert_eq!(ws.find_tab(main_tab0).unwrap().focused, p0);
        assert_eq!(ws.find_tab(main_tab1).unwrap().focused, p1);
        assert!(ws.find_tab(task_tab1).is_some());
        assert!(ws.find_tab(TabId(9999)).is_none());

        ws.find_tab_mut(task_tab1).unwrap().name = Some("pruebas".into());
        assert_eq!(
            ws.find_tab(task_tab1).unwrap().name.as_deref(),
            Some("pruebas")
        );
        assert!(ws.find_tab_mut(TabId(9999)).is_none());

        s.set_view(WorkspaceView::Principal);
        assert!(s.remove_pane(p0));
        assert!(s.remove_pane(p1));
        assert!(s.workspaces[0].current_tabs().is_empty());
        assert_eq!(s.workspaces[0].current_active_index(), None);
        assert!(!s.workspaces[0].set_current_active(0));
    }

    #[test]
    fn remove_y_add_workspace_conservan_y_recuperan_tareas() {
        let mut s = Session::new();
        s.add_workspace("/tmp/sin-tareas".into());
        let id_sin = s.workspaces[0].id;
        assert!(s.remove_workspace(id_sin));
        assert!(s.detached_tasks.is_empty());

        s.add_workspace("/tmp/proyecto".into());
        let id_proj = s.workspaces[0].id;
        let t1 = s.add_task("t1".into(), "desc".into(), 10).unwrap();
        s.task_mut(t1).unwrap().worktree = Some(PathBuf::from("/tmp/wt/t1"));
        s.set_view(WorkspaceView::Task(t1));
        s.add_tab("/tmp/wt/t1".into()).unwrap();

        assert!(s.remove_workspace(id_proj));
        assert!(s.workspaces.is_empty());
        assert_eq!(s.detached_tasks.len(), 1);
        assert_eq!(s.detached_tasks[0].workspace, id_proj);
        assert_eq!(s.detached_tasks[0].root, PathBuf::from("/tmp/proyecto"));
        assert_eq!(s.detached_tasks[0].view, WorkspaceView::Task(t1));
        assert_eq!(s.detached_tasks[0].tasks.len(), 1);

        s.add_workspace("/tmp/otro".into());
        assert_eq!(s.detached_tasks.len(), 1);
        assert!(s.workspaces[0].tasks.is_empty());

        let reopened_pane = s.add_workspace("/tmp/proyecto".into());
        assert!(s.detached_tasks.is_empty());
        assert_eq!(s.focused_pane(), Some(reopened_pane));
        let reopened = s.active_workspace().unwrap();
        assert_eq!(reopened.root, PathBuf::from("/tmp/proyecto"));
        assert_eq!(reopened.view, WorkspaceView::Principal);
        assert_eq!(reopened.tasks.len(), 1);
        assert_eq!(reopened.tasks[0].id, t1);
        assert_eq!(
            reopened.tasks[0].worktree,
            Some(PathBuf::from("/tmp/wt/t1"))
        );
    }

    #[test]
    fn add_workspace_concatena_detached_y_sanitiza() {
        let mut s = Session::new();
        let t1 = Task::new(TaskId(400), "uno".into(), String::new(), 1);
        let t2 = Task::new(TaskId(401), "dos".into(), String::new(), 2);
        let other = ProjectTasks {
            workspace: WorkspaceId(410),
            root: PathBuf::from("/tmp/ajeno"),
            view: WorkspaceView::List,
            tasks: vec![Task::new(TaskId(411), "otra".into(), String::new(), 3)],
        };
        s.detached_tasks.push(ProjectTasks {
            workspace: WorkspaceId(300),
            root: PathBuf::from("/tmp/multi"),
            view: WorkspaceView::Task(TaskId(401)),
            tasks: vec![t1.clone()],
        });
        s.detached_tasks.push(other.clone());
        s.detached_tasks.push(ProjectTasks {
            workspace: WorkspaceId(301),
            root: PathBuf::from("/tmp/multi"),
            view: WorkspaceView::List,
            tasks: vec![t2.clone()],
        });

        let pane_multi = s.add_workspace("/tmp/multi".into());
        assert_eq!(s.detached_tasks, vec![other]);
        assert_eq!(s.focused_pane(), Some(pane_multi));
        let ws = s.active_workspace().unwrap();
        assert_eq!(ws.tasks, vec![t1, t2]);
        assert_eq!(ws.view, WorkspaceView::Principal);
        assert!(s.next_id > 411);

        let mut dirty_task = Task::new(TaskId(501), "viva".into(), String::new(), 4);
        dirty_task.active_tab = 9;
        dirty_task.main_tab = Some(TabId(999));
        s.detached_tasks.push(ProjectTasks {
            workspace: WorkspaceId(500),
            root: PathBuf::from("/tmp/vista-invalida"),
            view: WorkspaceView::Task(TaskId(999)),
            tasks: vec![dirty_task],
        });
        let pane_san = s.add_workspace("/tmp/vista-invalida".into());
        assert_eq!(s.focused_pane(), Some(pane_san));
        let ws_san = s.active_workspace().unwrap();
        assert_eq!(ws_san.view, WorkspaceView::Principal);
        assert_eq!(ws_san.tasks.len(), 1);
        assert_eq!(ws_san.tasks[0].active_tab, 0);
        assert_eq!(ws_san.tasks[0].main_tab, None);
        assert!(s.next_id > 501);
    }

    #[test]
    fn toggle_task_list_ida_y_vuelta_y_tarea_borrada() {
        let mut s = Session::new();
        assert!(!s.toggle_task_list());

        s.add_workspace("/tmp/a".into());
        let t1 = s.add_task("primera".into(), String::new(), 10).unwrap();
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);

        assert!(s.toggle_task_list());
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);
        assert_eq!(s.workspaces[0].prev_view, WorkspaceView::Principal);

        assert!(s.toggle_task_list());
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);

        s.set_view(WorkspaceView::Task(t1));
        assert!(s.toggle_task_list());
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);
        assert_eq!(s.workspaces[0].prev_view, WorkspaceView::Task(t1));

        assert!(s.toggle_task_list());
        assert_eq!(s.workspaces[0].view, WorkspaceView::Task(t1));

        assert!(s.toggle_task_list());
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);
        assert!(s.remove_task(t1).is_some());

        assert!(s.toggle_task_list());
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);

        let serialized = serde_json::to_string(&s).unwrap();
        assert!(!serialized.contains("prev_view"));
    }

    #[test]
    fn add_task_tab_agrega_al_final_activa_y_marca_principal_una_vez() {
        let mut s = Session::new();
        assert_eq!(s.add_task_tab(TaskId(99), PathBuf::from("/tmp/wt")), None);

        s.add_workspace("/tmp/repo".into());
        let t1 = s.add_task("primera".into(), String::new(), 10).unwrap();
        let next_before = s.next_id;
        assert_eq!(s.add_task_tab(TaskId(9999), PathBuf::from("/tmp/wt")), None);
        assert_eq!(s.next_id, next_before);

        let p1 = s
            .add_task_tab(t1, PathBuf::from("/tmp/wt/primera"))
            .unwrap();
        let task = s.task(t1).unwrap();
        assert_eq!(task.tabs.len(), 1);
        assert_eq!(task.active_tab, 0);
        let first_tab = task.tabs[0].id;
        assert_eq!(task.main_tab, Some(first_tab));
        assert_eq!(
            s.pane_meta(p1).unwrap().cwd,
            PathBuf::from("/tmp/wt/primera")
        );

        let p2 = s
            .add_task_tab(t1, PathBuf::from("/tmp/wt/primera/src"))
            .unwrap();
        let task = s.task(t1).unwrap();
        assert_eq!(task.tabs.len(), 2);
        assert_eq!(task.active_tab, 1);
        assert_eq!(task.main_tab, Some(first_tab));
        assert_eq!(task.tabs[1].focused, p2);
        assert_eq!(
            s.pane_meta(p2).unwrap().cwd,
            PathBuf::from("/tmp/wt/primera/src")
        );

        assert!(s.remove_pane(p1));
        let task = s.task(t1).unwrap();
        assert_eq!(task.main_tab, None);
        let _p3 = s
            .add_task_tab(t1, PathBuf::from("/tmp/wt/primera"))
            .unwrap();
        let task = s.task(t1).unwrap();
        assert_eq!(task.tabs.len(), 2);
        assert_eq!(task.active_tab, 1);
        assert_eq!(task.main_tab, Some(task.tabs[1].id));
    }

    #[test]
    fn current_root_de_una_tarea_sin_worktree_es_la_raiz_del_proyecto() {
        let mut s = Session::new();
        s.add_workspace(PathBuf::from("/tmp/repo"));
        let tid = s.add_task("t".into(), String::new(), 1).unwrap();
        s.set_view(WorkspaceView::Task(tid));
        let root = s.workspaces[0].root.clone();

        let task = s.task_mut(tid).unwrap();
        task.status = crate::task::TaskStatus::Active;
        task.worktree = Some(PathBuf::from("/tmp/wt/t"));
        assert_eq!(s.workspaces[0].current_root(), Path::new("/tmp/wt/t"));

        s.task_mut(tid).unwrap().use_worktree = false;
        assert_eq!(s.workspaces[0].current_root(), root.as_path());
    }

    #[test]
    fn add_task_tab_reemplaza_main_tab_si_apunta_a_una_tab_inexistente() {
        let mut s = Session::new();
        s.add_workspace("/tmp/repo".into());
        let t1 = s.add_task("primera".into(), String::new(), 10).unwrap();

        s.task_mut(t1).unwrap().main_tab = Some(TabId(9999));
        let p1 = s
            .add_task_tab(t1, PathBuf::from("/tmp/wt/primera"))
            .unwrap();
        let task = s.task(t1).unwrap();
        assert_eq!(task.tabs.len(), 1);
        assert_eq!(task.active_tab, 0);
        assert_eq!(task.tabs[0].focused, p1);
        let tab1 = task.tabs[0].id;
        assert_eq!(task.main_tab, Some(tab1));

        s.task_mut(t1).unwrap().main_tab = Some(TabId(8888));
        let _p2 = s
            .add_task_tab(t1, PathBuf::from("/tmp/wt/primera"))
            .unwrap();
        let task = s.task(t1).unwrap();
        assert_eq!(task.tabs.len(), 2);
        assert_eq!(task.active_tab, 1);
        let tab2 = task.tabs[1].id;
        assert_eq!(task.main_tab, Some(tab2));

        let _p3 = s
            .add_task_tab(t1, PathBuf::from("/tmp/wt/primera"))
            .unwrap();
        let task = s.task(t1).unwrap();
        assert_eq!(task.tabs.len(), 3);
        assert_eq!(task.active_tab, 2);
        assert_eq!(task.main_tab, Some(tab2));
    }

    #[test]
    fn focus_pane_en_tarea_de_otro_proyecto_y_desde_lista() {
        let mut s = Session::new();
        let p_ws0 = s.add_workspace("/tmp/alfa".into());
        let _p_ws1 = s.add_workspace("/tmp/beta".into());

        let _t1 = s.add_task("primera".into(), String::new(), 1).unwrap();
        let t2 = s.add_task("segunda".into(), String::new(), 2).unwrap();
        s.set_view(WorkspaceView::Task(t2));
        let p_left = s.add_tab("/tmp/wt/segunda".into()).unwrap();
        let p_right = s
            .split_focused(SplitDir::Horizontal, "/tmp/wt/segunda".into())
            .unwrap();
        let tab0 = s.active_tab_mut().unwrap();
        tab0.focused = p_left;
        tab0.zoomed = true;
        let p_tab1 = s.add_tab("/tmp/wt/segunda/sub".into()).unwrap();
        assert_eq!(s.task(t2).unwrap().active_tab, 1);

        s.set_view(WorkspaceView::List);
        s.active = 0;
        assert_eq!(s.active, 0);
        assert_eq!(s.workspaces[1].view, WorkspaceView::List);

        assert!(s.focus_pane(p_right));
        assert_eq!(s.active, 1);
        assert_eq!(s.workspaces[1].view, WorkspaceView::Task(t2));
        assert_eq!(s.task(t2).unwrap().active_tab, 0);
        assert_eq!(s.focused_pane(), Some(p_right));
        assert!(!s.task(t2).unwrap().tabs[0].zoomed);

        assert!(s.toggle_task_list());
        assert_eq!(s.workspaces[1].view, WorkspaceView::List);
        assert_eq!(s.workspaces[1].prev_view, WorkspaceView::Task(t2));
        assert_eq!(s.focused_pane(), None);

        assert!(s.focus_pane(p_tab1));
        assert_eq!(s.active, 1);
        assert_eq!(s.workspaces[1].view, WorkspaceView::Task(t2));
        assert_eq!(s.task(t2).unwrap().active_tab, 1);
        assert_eq!(s.focused_pane(), Some(p_tab1));

        assert!(s.focus_pane(p_ws0));
        assert_eq!(s.active, 0);
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);
        assert_eq!(s.focused_pane(), Some(p_ws0));
    }

    #[test]
    fn vista_global_toggle_consultas_y_operaciones_bloqueadas() {
        let mut s = Session::new();
        assert!(!s.dashboard);
        assert!(!s.toggle_dashboard());
        assert!(!s.dashboard);
        s.cycle_workspace(1);
        assert!(!s.dashboard);

        let p1 = s.add_workspace("/tmp/alfa".into());
        let p2 = s.add_tab("/tmp/alfa/sub".into()).unwrap();
        let t1 = s.add_task("tarea".into(), String::new(), 1).unwrap();
        assert_eq!(s.workspaces[0].active_tab, 1);

        assert!(s.toggle_dashboard());
        assert!(s.dashboard);
        assert!(s.active_workspace().is_some());
        assert!(s.active_workspace_mut().is_some());
        assert!(s.active_tab().is_none());
        assert!(s.active_tab_mut().is_none());
        assert!(s.focused_pane().is_none());

        let next_before = s.next_id;
        assert!(
            s.split_focused(SplitDir::Horizontal, "/tmp/alfa".into())
                .is_none()
        );
        assert_eq!(s.next_id, next_before);
        s.cycle_tab(1);
        assert_eq!(s.workspaces[0].active_tab, 1);

        s.workspaces[0].view = WorkspaceView::Task(t1);
        let _tp1 = s.add_task_tab(t1, "/tmp/wt1".into()).unwrap();
        let _tp2 = s.add_task_tab(t1, "/tmp/wt2".into()).unwrap();
        assert_eq!(s.task(t1).unwrap().active_tab, 1);
        s.cycle_tab(1);
        assert_eq!(s.task(t1).unwrap().active_tab, 1);

        assert!(s.toggle_dashboard());
        assert!(!s.dashboard);
        s.set_view(WorkspaceView::Principal);
        assert_eq!(s.focused_pane(), Some(p2));
        assert_ne!(p1, p2);
    }

    #[test]
    fn vista_global_salidas_por_cada_camino() {
        let mut s = Session::new();
        let p_a = s.add_workspace("/tmp/alfa".into());
        let p_b = s.add_workspace("/tmp/beta".into());
        let t_b = s.add_task("tb".into(), String::new(), 1).unwrap();
        let id_a = s.workspaces[0].id;
        let id_b = s.workspaces[1].id;

        assert!(s.toggle_dashboard());
        s.set_view(WorkspaceView::Task(TaskId(9999)));
        assert!(s.dashboard);
        s.set_view(WorkspaceView::Task(t_b));
        assert!(!s.dashboard);
        assert_eq!(s.workspaces[1].view, WorkspaceView::Task(t_b));

        assert!(s.toggle_dashboard());
        assert!(!s.focus_pane(PaneId(9999)));
        assert!(s.dashboard);
        assert!(s.focus_pane(p_a));
        assert!(!s.dashboard);
        assert_eq!(s.active, 0);
        assert_eq!(s.focused_pane(), Some(p_a));

        assert!(s.toggle_dashboard());
        assert_eq!(s.open_folder("/tmp/beta".into()), None);
        assert!(!s.dashboard);
        assert_eq!(s.active, 1);
        assert_eq!(s.focused_pane(), Some(p_b));

        assert!(s.toggle_dashboard());
        let p_c = s.add_workspace("/tmp/gamma".into());
        let id_c = s.workspaces[2].id;
        assert!(!s.dashboard);
        assert_eq!(s.active, 2);
        assert_eq!(s.focused_pane(), Some(p_c));

        assert!(s.toggle_dashboard());
        s.cycle_workspace(1);
        assert!(!s.dashboard);
        assert_eq!(s.active, 0);

        assert!(s.toggle_dashboard());
        assert!(s.remove_workspace(id_c));
        assert!(s.dashboard);
        assert!(s.remove_workspace(id_b));
        assert!(s.dashboard);
        assert!(s.remove_workspace(id_a));
        assert!(s.workspaces.is_empty());
        assert!(!s.dashboard);
    }

    #[test]
    fn vista_global_toggle_task_list_no_alterna_y_guarda_prev_view() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();

        assert!(s.toggle_dashboard());
        assert!(s.toggle_task_list());
        assert!(!s.dashboard);
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);
        assert_eq!(s.workspaces[0].prev_view, WorkspaceView::Principal);

        s.set_view(WorkspaceView::Task(tid));
        assert!(s.toggle_dashboard());
        assert!(s.toggle_task_list());
        assert!(!s.dashboard);
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);
        assert_eq!(s.workspaces[0].prev_view, WorkspaceView::Task(tid));

        assert!(s.toggle_dashboard());
        assert!(s.toggle_task_list());
        assert!(!s.dashboard);
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);
        assert_eq!(s.workspaces[0].prev_view, WorkspaceView::Task(tid));

        assert!(s.toggle_task_list());
        assert_eq!(s.workspaces[0].view, WorkspaceView::Task(tid));
    }

    #[test]
    fn vista_global_no_se_serializa_en_json() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        assert!(s.toggle_dashboard());
        assert!(s.dashboard);

        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("dashboard"));

        let loaded: Session = serde_json::from_str(&json).unwrap();
        assert!(!loaded.dashboard);
    }

    #[test]
    fn vista_global_add_tab_con_proyecto_en_tarea_crea_en_principal() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();
        s.set_view(WorkspaceView::Task(tid));
        assert!(s.toggle_dashboard());

        let new_pane = s.add_tab("/tmp/alfa/sub".into()).unwrap();
        assert!(!s.dashboard);
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);
        assert_eq!(s.workspaces[0].tabs.len(), 2);
        assert_eq!(s.workspaces[0].active_tab, 1);
        assert!(s.task(tid).unwrap().tabs.is_empty());
        assert_eq!(s.focused_pane(), Some(new_pane));
    }

    #[test]
    fn vista_global_activate_workspace_con_mismo_y_otro_indice() {
        let mut s = Session::new();
        assert!(!s.activate_workspace(0));

        s.add_workspace("/tmp/alfa".into());
        s.add_workspace("/tmp/beta".into());
        assert_eq!(s.active, 1);

        assert!(!s.activate_workspace(2));
        assert!(!s.activate_workspace(1));
        assert!(!s.dashboard);

        assert!(s.toggle_dashboard());
        assert!(s.activate_workspace(1));
        assert!(!s.dashboard);
        assert_eq!(s.active, 1);

        assert!(s.activate_workspace(0));
        assert!(!s.dashboard);
        assert_eq!(s.active, 0);

        assert!(s.toggle_dashboard());
        assert!(s.activate_workspace(1));
        assert!(!s.dashboard);
        assert_eq!(s.active, 1);
    }

    #[test]
    fn vista_global_open_task_view_de_otro_proyecto() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let t_alfa = s.add_task("en alfa".into(), String::new(), 1).unwrap();
        s.add_workspace("/tmp/beta".into());
        assert_eq!(s.active, 1);
        assert!(s.toggle_dashboard());

        assert!(!s.open_task_view(TaskId(9999)));
        assert!(s.dashboard);
        assert_eq!(s.active, 1);

        assert!(s.open_task_view(t_alfa));
        assert!(!s.dashboard);
        assert_eq!(s.active, 0);
        assert_eq!(s.workspaces[0].view, WorkspaceView::Task(t_alfa));
    }

    #[test]
    fn add_task_to_en_proyecto_especifico_y_delegacion_de_add_task() {
        let mut s = Session::new();
        assert_eq!(
            s.add_task_to(WorkspaceId(1), "sin".into(), String::new(), 1),
            None
        );

        s.add_workspace("/tmp/alfa".into());
        s.add_workspace("/tmp/beta".into());
        let id_alfa = s.workspaces[0].id;
        assert_eq!(s.active, 1);
        assert!(s.toggle_dashboard());

        let next_before = s.next_id;
        assert_eq!(
            s.add_task_to(WorkspaceId(9999), "nada".into(), String::new(), 2),
            None
        );
        assert_eq!(s.next_id, next_before);

        let t_alfa = s
            .add_task_to(id_alfa, "en alfa".into(), "desc".into(), 10)
            .unwrap();
        assert_eq!(s.active, 1);
        assert!(s.dashboard);
        assert_eq!(s.workspaces[0].tasks.len(), 1);
        assert_eq!(s.workspaces[0].tasks[0].id, t_alfa);
        assert_eq!(s.workspaces[0].tasks[0].title, "en alfa");
        assert!(s.workspaces[1].tasks.is_empty());

        let t_beta = s.add_task("en beta".into(), String::new(), 20).unwrap();
        assert_eq!(s.workspaces[1].tasks.len(), 1);
        assert_eq!(s.workspaces[1].tasks[0].id, t_beta);
    }

    #[test]
    fn vista_revision_abrir_cerrar_y_operaciones_bloqueadas() {
        let mut s = Session::new();
        assert_eq!(s.screen, None);
        assert!(!s.open_screen(MainScreen::Review(ReviewTarget::Task(TaskId(999)))));
        assert!(!s.close_screen());

        let _p1 = s.add_workspace("/tmp/alfa".into());
        let p2 = s.add_tab("/tmp/alfa/sub".into()).unwrap();
        let t_alfa = s.add_task("alfa".into(), String::new(), 1).unwrap();
        let p_beta = s.add_workspace("/tmp/beta".into());
        assert_eq!(s.active, 1);
        assert_eq!(s.focused_pane(), Some(p_beta));

        assert!(!s.open_screen(MainScreen::Review(ReviewTarget::Task(TaskId(9999)))));
        assert_eq!(s.screen, None);
        assert_eq!(s.focused_pane(), Some(p_beta));

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_alfa))));
        assert_eq!(
            s.screen,
            Some(MainScreen::Review(ReviewTarget::Task(t_alfa)))
        );
        assert_eq!(s.active, 1);
        assert_eq!(s.workspaces[1].view, WorkspaceView::Principal);
        assert!(!s.dashboard);
        assert!(s.active_workspace().is_some());
        assert!(s.active_tab().is_none());
        assert!(s.active_tab_mut().is_none());
        assert!(s.focused_pane().is_none());

        let next_before = s.next_id;
        assert!(
            s.split_focused(SplitDir::Horizontal, "/tmp/beta".into())
                .is_none()
        );
        assert_eq!(s.next_id, next_before);

        assert!(s.close_screen());
        assert_eq!(s.screen, None);
        assert!(!s.close_screen());
        assert_eq!(s.focused_pane(), Some(p_beta));

        assert!(s.activate_workspace(0));
        assert_eq!(s.workspaces[0].active_tab, 1);
        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_alfa))));
        s.cycle_tab(1);
        assert_eq!(s.workspaces[0].active_tab, 1);
        assert!(s.close_screen());
        assert_eq!(s.focused_pane(), Some(p2));
    }

    #[test]
    fn vista_revision_cerrar_vuelve_a_vista_global() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();

        assert!(s.toggle_dashboard());
        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(tid))));
        assert!(s.dashboard);
        assert_eq!(s.screen, Some(MainScreen::Review(ReviewTarget::Task(tid))));
        assert!(s.active_tab().is_none());

        assert!(s.close_screen());
        assert_eq!(s.screen, None);
        assert!(s.dashboard);
        assert!(s.active_tab().is_none());
    }

    #[test]
    fn vista_revision_salidas_por_cada_camino() {
        let mut s = Session::new();
        let p_a = s.add_workspace("/tmp/alfa".into());
        let t_a = s.add_task("ta".into(), String::new(), 1).unwrap();
        let p_b = s.add_workspace("/tmp/beta".into());
        let t_b = s.add_task("tb".into(), String::new(), 2).unwrap();
        let t_b2 = s.add_task("tb2".into(), String::new(), 3).unwrap();

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_b))));
        s.set_view(WorkspaceView::Task(TaskId(9999)));
        assert_eq!(s.screen, Some(MainScreen::Review(ReviewTarget::Task(t_b))));
        s.set_view(WorkspaceView::Task(t_b));
        assert_eq!(s.screen, None);
        assert_eq!(s.workspaces[1].view, WorkspaceView::Task(t_b));

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_b))));
        assert!(!s.activate_workspace(99));
        assert_eq!(s.screen, Some(MainScreen::Review(ReviewTarget::Task(t_b))));
        assert!(s.activate_workspace(1));
        assert_eq!(s.screen, None);
        assert_eq!(s.active, 1);

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_b))));
        assert!(s.activate_workspace(0));
        assert_eq!(s.screen, None);
        assert_eq!(s.active, 0);

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_a))));
        assert!(!s.open_task_view(TaskId(9999)));
        assert_eq!(s.screen, Some(MainScreen::Review(ReviewTarget::Task(t_a))));
        assert!(s.open_task_view(t_b));
        assert_eq!(s.screen, None);
        assert_eq!(s.active, 1);
        assert_eq!(s.workspaces[1].view, WorkspaceView::Task(t_b));

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_b))));
        assert!(!s.focus_pane(PaneId(9999)));
        assert_eq!(s.screen, Some(MainScreen::Review(ReviewTarget::Task(t_b))));
        assert!(s.focus_pane(p_a));
        assert_eq!(s.screen, None);
        assert_eq!(s.active, 0);
        assert_eq!(s.focused_pane(), Some(p_a));

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_a))));
        s.cycle_workspace(1);
        assert_eq!(s.screen, None);
        assert_eq!(s.active, 1);

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_b))));
        assert_eq!(s.open_folder("/tmp/beta".into()), None);
        assert_eq!(s.screen, None);
        assert_eq!(s.active, 1);
        assert_eq!(s.focused_pane(), Some(p_b));

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_b))));
        let p_new = s.add_tab("/tmp/beta/sub".into()).unwrap();
        assert_eq!(s.screen, None);
        assert_eq!(s.focused_pane(), Some(p_new));

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_b))));
        let p_c = s.add_workspace("/tmp/gamma".into());
        assert_eq!(s.screen, None);
        assert_eq!(s.active, 2);
        assert_eq!(s.focused_pane(), Some(p_c));

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_b))));
        assert!(s.remove_task(t_b2).is_some());
        assert_eq!(s.screen, Some(MainScreen::Review(ReviewTarget::Task(t_b))));
        assert!(s.remove_task(t_b).is_some());
        assert_eq!(s.screen, None);
    }

    #[test]
    fn vista_revision_toggle_dashboard_y_toggle_task_list() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(tid))));
        assert!(s.toggle_dashboard());
        assert_eq!(s.screen, None);
        assert!(s.dashboard);

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(tid))));
        assert!(s.toggle_dashboard());
        assert_eq!(s.screen, None);
        assert!(s.dashboard);

        assert!(s.toggle_dashboard());
        assert!(!s.dashboard);

        s.set_view(WorkspaceView::Task(tid));
        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(tid))));
        assert!(s.toggle_task_list());
        assert_eq!(s.screen, None);
        assert!(!s.dashboard);
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);
        assert_eq!(s.workspaces[0].prev_view, WorkspaceView::Task(tid));

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(tid))));
        assert!(s.toggle_task_list());
        assert_eq!(s.screen, None);
        assert!(!s.dashboard);
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);
        assert_eq!(s.workspaces[0].prev_view, WorkspaceView::Task(tid));

        assert!(s.toggle_task_list());
        assert_eq!(s.workspaces[0].view, WorkspaceView::Task(tid));
    }

    #[test]
    fn vista_revision_add_task_tab_la_conserva() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(tid))));
        let pane = s.add_task_tab(tid, "/tmp/wt".into()).unwrap();
        assert_eq!(s.screen, Some(MainScreen::Review(ReviewTarget::Task(tid))));
        assert_eq!(s.task(tid).unwrap().tabs.len(), 1);
        assert_eq!(s.task(tid).unwrap().tabs[0].focused, pane);
        assert!(s.active_tab().is_none());
    }

    #[test]
    fn vista_revision_no_se_serializa_en_json() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();
        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(tid))));
        assert_eq!(s.screen, Some(MainScreen::Review(ReviewTarget::Task(tid))));

        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("review"));
        assert!(!json.contains("screen"));

        let loaded: Session = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.screen, None);
    }

    #[test]
    fn vista_revision_proyecto_inexistente_no_abre() {
        let mut s = Session::new();
        assert!(!s.open_screen(MainScreen::Review(ReviewTarget::Project(WorkspaceId(999)))));
        assert_eq!(s.screen, None);
        assert_eq!(s.review_task(), None);

        let p_a = s.add_workspace("/tmp/alfa".into());
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();
        s.add_task_tab(tid, "/tmp/wt".into()).unwrap();
        s.set_view(WorkspaceView::Task(tid));
        assert!(s.workspaces[0].open_task_card());

        assert!(!s.open_screen(MainScreen::Review(ReviewTarget::Project(WorkspaceId(9999)))));
        assert_eq!(s.screen, None);
        assert_eq!(s.review_task(), None);
        assert_eq!(s.active, 0);
        assert!(s.workspaces[0].task_card);

        s.set_view(WorkspaceView::Principal);
        assert_eq!(s.focused_pane(), Some(p_a));
    }

    #[test]
    fn vista_revision_proyecto_inactivo_lo_deja_activo() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let id_alfa = s.workspaces[0].id;
        s.set_view(WorkspaceView::List);

        s.add_workspace("/tmp/beta".into());
        let t_beta = s.add_task("tb".into(), String::new(), 1).unwrap();
        s.add_task_tab(t_beta, "/tmp/wtb".into()).unwrap();
        s.set_view(WorkspaceView::Task(t_beta));
        assert!(s.workspaces[1].open_task_card());
        assert_eq!(s.active, 1);

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Project(id_alfa))));
        assert_eq!(s.active, 0);
        assert_eq!(
            s.screen,
            Some(MainScreen::Review(ReviewTarget::Project(id_alfa)))
        );
        assert_eq!(s.review_task(), None);
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);
        assert!(!s.dashboard);
        assert!(!s.workspaces[1].task_card);
        assert!(s.active_tab().is_none());
        assert!(s.focused_pane().is_none());

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_beta))));
        assert_eq!(s.review_task(), Some(t_beta));
    }

    #[test]
    fn vista_revision_proyecto_cerrar_vuelve_a_vista_anterior() {
        let mut s = Session::new();
        let p_a = s.add_workspace("/tmp/alfa".into());
        let id_alfa = s.workspaces[0].id;
        let t_a = s.add_task("ta".into(), String::new(), 1).unwrap();
        s.add_workspace("/tmp/beta".into());

        assert!(s.activate_workspace(0));
        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Project(id_alfa))));
        assert!(s.close_screen());
        assert_eq!(s.screen, None);
        assert_eq!(s.workspaces[0].view, WorkspaceView::Principal);
        assert_eq!(s.focused_pane(), Some(p_a));

        s.set_view(WorkspaceView::List);
        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Project(id_alfa))));
        assert!(s.close_screen());
        assert_eq!(s.workspaces[0].view, WorkspaceView::List);

        s.set_view(WorkspaceView::Task(t_a));
        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Project(id_alfa))));
        assert!(s.close_screen());
        assert_eq!(s.workspaces[0].view, WorkspaceView::Task(t_a));

        assert!(s.activate_workspace(1));
        assert!(s.toggle_dashboard());
        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Project(id_alfa))));
        assert!(s.dashboard);
        assert_eq!(s.active, 0);
        assert_eq!(
            s.screen,
            Some(MainScreen::Review(ReviewTarget::Project(id_alfa)))
        );
        assert!(s.active_tab().is_none());

        assert!(s.close_screen());
        assert_eq!(s.screen, None);
        assert!(s.dashboard);
        assert_eq!(s.active, 0);
        assert!(s.active_tab().is_none());
    }

    #[test]
    fn vista_revision_se_cierra_al_quitar_proyecto_o_tarea_correspondiente() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let id_alfa = s.workspaces[0].id;
        let t_a1 = s.add_task("ta1".into(), String::new(), 1).unwrap();
        let t_a2 = s.add_task("ta2".into(), String::new(), 2).unwrap();
        s.add_workspace("/tmp/beta".into());
        let id_beta = s.workspaces[1].id;
        let t_b = s.add_task("tb".into(), String::new(), 3).unwrap();

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Project(id_alfa))));
        assert!(s.remove_task(t_a1).is_some());
        assert_eq!(
            s.screen,
            Some(MainScreen::Review(ReviewTarget::Project(id_alfa)))
        );
        assert!(s.remove_task(t_b).is_some());
        assert_eq!(
            s.screen,
            Some(MainScreen::Review(ReviewTarget::Project(id_alfa)))
        );
        assert!(s.remove_workspace(id_beta));
        assert_eq!(
            s.screen,
            Some(MainScreen::Review(ReviewTarget::Project(id_alfa)))
        );
        assert!(s.remove_workspace(id_alfa));
        assert_eq!(s.screen, None);

        s.add_workspace("/tmp/gamma".into());
        let id_gamma = s.workspaces[0].id;
        let t_g1 = s.add_task("tg1".into(), String::new(), 4).unwrap();
        let t_g2 = s.add_task("tg2".into(), String::new(), 5).unwrap();
        s.add_workspace("/tmp/delta".into());
        let id_delta = s.workspaces[1].id;

        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_g1))));
        assert!(s.remove_task(t_g2).is_some());
        assert_eq!(s.screen, Some(MainScreen::Review(ReviewTarget::Task(t_g1))));
        assert!(s.remove_workspace(id_delta));
        assert_eq!(s.screen, Some(MainScreen::Review(ReviewTarget::Task(t_g1))));
        assert!(s.remove_workspace(id_gamma));
        assert_eq!(s.screen, None);

        assert!(!s.open_screen(MainScreen::Review(ReviewTarget::Task(t_a2))));
        s.add_workspace("/tmp/epsilon".into());
        let t_e1 = s.add_task("te1".into(), String::new(), 6).unwrap();
        let t_e2 = s.add_task("te2".into(), String::new(), 7).unwrap();
        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_e1))));
        assert!(s.remove_task(t_e2).is_some());
        assert_eq!(s.screen, Some(MainScreen::Review(ReviewTarget::Task(t_e1))));
        assert!(s.remove_task(t_e1).is_some());
        assert_eq!(s.screen, None);
    }

    #[test]
    fn pantallas_de_archivos_y_busqueda_tapan_la_terminal_sin_ser_el_visor() {
        let mut s = Session::new();
        let pane = s.add_workspace("/tmp/alfa".into());
        let id_alfa = s.workspaces[0].id;
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();

        for target in [ReviewTarget::Project(id_alfa), ReviewTarget::Task(tid)] {
            for screen in [MainScreen::Files(target), MainScreen::Search(target)] {
                assert!(s.open_screen(screen));
                assert_eq!(s.screen, Some(screen));
                assert!(s.active_tab().is_none());
                assert_eq!(s.focused_pane(), None);
                assert_eq!(s.review(), None);
                assert_eq!(s.review_task(), None);

                assert!(s.close_screen());
                assert_eq!(s.screen, None);
                assert!(!s.close_screen());
                assert_eq!(s.focused_pane(), Some(pane));
            }
        }
    }

    #[test]
    fn abrir_busqueda_reemplaza_al_arbol_de_archivos() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let target = ReviewTarget::Project(s.workspaces[0].id);

        assert!(s.open_screen(MainScreen::Files(target)));
        assert!(s.open_screen(MainScreen::Search(target)));
        assert_eq!(s.screen, Some(MainScreen::Search(target)));

        assert!(s.close_screen());
        assert_eq!(s.screen, None);
    }

    #[test]
    fn archivos_y_busqueda_se_cierran_al_quitar_su_proyecto_o_tarea() {
        for wrap in [MainScreen::Files, MainScreen::Search] {
            let mut s = Session::new();
            s.add_workspace("/tmp/alfa".into());
            let id_alfa = s.workspaces[0].id;
            let t_a1 = s.add_task("ta1".into(), String::new(), 1).unwrap();
            let t_a2 = s.add_task("ta2".into(), String::new(), 2).unwrap();
            let t_a3 = s.add_task("ta3".into(), String::new(), 3).unwrap();
            s.add_workspace("/tmp/beta".into());
            let id_beta = s.workspaces[1].id;
            s.add_workspace("/tmp/gamma".into());
            let id_gamma = s.workspaces[2].id;

            let of_task = wrap(ReviewTarget::Task(t_a1));
            assert!(s.open_screen(of_task));
            assert!(s.remove_task(t_a2).is_some());
            assert_eq!(s.screen, Some(of_task));
            assert!(s.remove_task(t_a1).is_some());
            assert_eq!(s.screen, None);

            let of_task = wrap(ReviewTarget::Task(t_a3));
            assert!(s.open_screen(of_task));
            assert!(s.remove_workspace(id_beta));
            assert_eq!(s.screen, Some(of_task));

            let of_project = wrap(ReviewTarget::Project(id_gamma));
            assert!(s.open_screen(of_project));
            assert!(s.remove_task(t_a3).is_some());
            assert_eq!(s.screen, Some(of_project));
            assert!(s.remove_workspace(id_alfa));
            assert_eq!(s.screen, Some(of_project));
            s.add_workspace("/tmp/delta".into());
            assert!(s.open_screen(of_project));
            assert!(s.remove_workspace(id_gamma));
            assert_eq!(s.screen, None);

            let id_delta = s.workspaces[0].id;
            let t_d = s.add_task("td".into(), String::new(), 4).unwrap();
            s.add_workspace("/tmp/epsilon".into());
            assert!(s.open_screen(wrap(ReviewTarget::Task(t_d))));
            assert!(s.remove_workspace(id_delta));
            assert_eq!(s.screen, None);
        }
    }

    #[test]
    fn abrir_pantalla_de_un_destino_inexistente_no_cambia_nada() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let id_alfa = s.workspaces[0].id;
        s.add_workspace("/tmp/beta".into());
        let missing = [
            ReviewTarget::Task(TaskId(9999)),
            ReviewTarget::Project(WorkspaceId(9999)),
        ];
        let wraps = [MainScreen::Review, MainScreen::Files, MainScreen::Search];

        let closed = s.clone();
        for wrap in wraps {
            for target in missing {
                assert!(!s.open_screen(wrap(target)));
                assert_eq!(s, closed);
            }
        }

        assert!(s.open_screen(MainScreen::Files(ReviewTarget::Project(id_alfa))));
        let open = s.clone();
        for wrap in wraps {
            for target in missing {
                assert!(!s.open_screen(wrap(target)));
                assert_eq!(s, open);
            }
        }
    }

    #[test]
    fn ficha_de_tarea_solo_abre_en_vista_task_con_tabs() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();

        assert!(!s.workspaces[0].open_task_card());
        assert!(!s.workspaces[0].task_card);

        s.set_view(WorkspaceView::List);
        assert!(!s.workspaces[0].open_task_card());
        assert!(!s.workspaces[0].task_card);

        s.set_view(WorkspaceView::Task(tid));
        assert!(!s.workspaces[0].open_task_card());
        assert!(!s.workspaces[0].task_card);

        s.add_task_tab(tid, "/tmp/wt".into()).unwrap();
        assert!(s.workspaces[0].open_task_card());
        assert!(s.workspaces[0].task_card);
        assert!(!s.workspaces[0].open_task_card());
    }

    #[test]
    fn ficha_de_tarea_oculta_active_tab_y_restaura_al_cerrar() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();
        let pane = s.add_task_tab(tid, "/tmp/wt".into()).unwrap();
        s.set_view(WorkspaceView::Task(tid));

        assert_eq!(s.active_tab().map(|t| t.focused), Some(pane));
        assert_eq!(s.workspaces[0].showing_task_card(), None);

        assert!(s.workspaces[0].open_task_card());
        assert_eq!(s.workspaces[0].showing_task_card(), Some(tid));
        assert!(s.active_tab().is_none());
        assert!(s.active_tab_mut().is_none());

        assert!(s.workspaces[0].close_task_card());
        assert!(!s.workspaces[0].close_task_card());
        assert_eq!(s.workspaces[0].showing_task_card(), None);
        assert_eq!(s.active_tab().map(|t| t.focused), Some(pane));
        assert_eq!(s.active_tab_mut().map(|t| t.focused), Some(pane));
    }

    #[test]
    fn ficha_de_tarea_se_cierra_con_set_current_active() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();
        s.add_task_tab(tid, "/tmp/wt1".into()).unwrap();
        s.add_task_tab(tid, "/tmp/wt2".into()).unwrap();
        s.set_view(WorkspaceView::Task(tid));

        assert!(s.workspaces[0].open_task_card());
        assert!(!s.workspaces[0].set_current_active(5));
        assert!(s.workspaces[0].task_card);

        assert!(s.workspaces[0].set_current_active(1));
        assert!(!s.workspaces[0].task_card);
        assert_eq!(s.workspaces[0].current_active_index(), Some(1));

        assert!(s.workspaces[0].open_task_card());
        assert!(s.workspaces[0].set_current_active(0));
        assert!(!s.workspaces[0].task_card);
        assert_eq!(s.workspaces[0].current_active_index(), Some(0));
    }

    #[test]
    fn ficha_de_tarea_se_limpia_al_cambiar_de_vista_o_agregar_tab() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let t_a = s.add_task("ta".into(), String::new(), 1).unwrap();
        s.add_task_tab(t_a, "/tmp/wta".into()).unwrap();
        s.add_workspace("/tmp/beta".into());
        let t_b = s.add_task("tb".into(), String::new(), 2).unwrap();
        s.add_task_tab(t_b, "/tmp/wtb".into()).unwrap();

        s.set_view(WorkspaceView::Task(t_b));
        assert!(s.workspaces[1].open_task_card());
        s.set_view(WorkspaceView::Principal);
        assert!(!s.workspaces[1].task_card);

        s.set_view(WorkspaceView::Task(t_b));
        assert!(s.workspaces[1].open_task_card());
        assert!(s.open_task_view(t_a));
        assert!(!s.workspaces[1].task_card);
        assert!(!s.workspaces[0].task_card);

        assert!(s.workspaces[0].open_task_card());
        assert!(s.activate_workspace(1));
        assert!(!s.workspaces[0].task_card);

        s.set_view(WorkspaceView::Task(t_b));
        assert!(s.workspaces[1].open_task_card());
        assert!(s.toggle_dashboard());
        assert!(!s.workspaces[1].task_card);
        assert!(s.toggle_dashboard());

        assert!(s.workspaces[1].open_task_card());
        assert!(s.open_screen(MainScreen::Review(ReviewTarget::Task(t_b))));
        assert!(!s.workspaces[1].task_card);
        assert!(s.close_screen());

        assert!(s.workspaces[1].open_task_card());
        s.add_task_tab(t_b, "/tmp/wtb2".into()).unwrap();
        assert!(!s.workspaces[1].task_card);
    }

    #[test]
    fn ficha_de_tarea_no_se_serializa_en_json() {
        let mut s = Session::new();
        s.add_workspace("/tmp/alfa".into());
        let tid = s.add_task("t1".into(), String::new(), 1).unwrap();
        s.add_task_tab(tid, "/tmp/wt".into()).unwrap();
        s.set_view(WorkspaceView::Task(tid));
        assert!(s.workspaces[0].open_task_card());

        let json = serde_json::to_string(&s.workspaces[0]).unwrap();
        assert!(!json.contains("task_card"));

        let loaded: Workspace = serde_json::from_str(&json).unwrap();
        assert!(!loaded.task_card);
    }

    #[test]
    fn la_tab_del_refinador_no_es_la_principal_y_se_limpia_al_cerrarla() {
        let mut s = Session::new();
        s.add_workspace("/tmp/repo".into());
        let tid = s.add_task("t".into(), String::new(), 1).unwrap();
        s.set_view(WorkspaceView::Task(tid));
        s.workspaces[0].task_card = true;
        assert_eq!(s.add_refine_tab(TaskId(9999), "/tmp/repo".into()), None);

        let refiner = s.add_refine_tab(tid, "/tmp/repo".into()).unwrap();
        assert!(!s.workspaces[0].task_card);
        let task = s.task(tid).unwrap();
        let refine_tab = task.tabs[0].id;
        assert_eq!(task.active_tab, 0);
        assert_eq!(task.main_tab, None);
        assert_eq!(task.refine_tab, Some(refine_tab));
        assert_eq!(
            s.pane_meta(refiner).unwrap().cwd,
            PathBuf::from("/tmp/repo")
        );

        let agent = s.add_task_tab(tid, "/tmp/wt".into()).unwrap();
        let task = s.task(tid).unwrap();
        assert_eq!(task.active_tab, 1);
        assert_eq!(task.main_tab, Some(task.tabs[1].id));
        assert_eq!(task.refine_tab, Some(refine_tab));

        assert_eq!(s.refine_task_of_pane(refiner), Some(tid));
        assert_eq!(s.refine_task_of_pane(agent), None);
        assert_eq!(s.refine_task_of_pane(PaneId(9999)), None);

        assert!(s.remove_pane(refiner));
        let task = s.task(tid).unwrap();
        assert_eq!(task.refine_tab, None);
        assert_eq!(task.main_tab, Some(task.tabs[0].id));
        assert_eq!(s.refine_task_of_pane(refiner), None);
    }

    #[test]
    fn abrir_una_pendiente_con_propuesta_y_tabs_muestra_primero_su_ficha() {
        let mut s = Session::new();
        s.add_workspace("/tmp/repo".into());
        let tid = s.add_task("t".into(), String::new(), 1).unwrap();
        let proposal = crate::task::Proposal::new("qué", "", &[], 1).unwrap();
        let card = |s: &mut Session| {
            s.set_view(WorkspaceView::List);
            assert!(s.open_task_view(tid));
            assert_eq!(s.workspaces[0].view, WorkspaceView::Task(tid));
            s.workspaces[0].showing_task_card()
        };

        assert_eq!(card(&mut s), None);
        s.task_mut(tid).unwrap().proposal = Some(proposal.clone());
        assert_eq!(card(&mut s), None);

        s.add_refine_tab(tid, "/tmp/repo".into()).unwrap();
        assert_eq!(card(&mut s), Some(tid));
        s.task_mut(tid).unwrap().proposal = None;
        assert_eq!(card(&mut s), None);

        let task = s.task_mut(tid).unwrap();
        task.proposal = Some(proposal);
        task.status = TaskStatus::Active;
        assert_eq!(card(&mut s), None);
    }

    #[test]
    fn dividir_la_tab_del_refinador_la_conserva_hasta_cerrar_el_ultimo_pane() {
        let mut s = Session::new();
        s.add_workspace("/tmp/repo".into());
        let tid = s.add_task("t".into(), String::new(), 1).unwrap();
        s.set_view(WorkspaceView::Task(tid));
        let first = s.add_refine_tab(tid, "/tmp/repo".into()).unwrap();
        let second = s
            .split_focused(SplitDir::Horizontal, "/tmp/repo".into())
            .unwrap();
        assert_eq!(s.refine_task_of_pane(second), Some(tid));

        assert!(s.remove_pane(first));
        assert_eq!(s.refine_task_of_pane(second), Some(tid));
        assert!(s.remove_pane(second));
        assert_eq!(s.task(tid).unwrap().refine_tab, None);
    }

    #[test]
    fn sanitize_quita_una_tab_de_refinador_inexistente_y_conserva_la_valida() {
        let mut s = Session::new();
        s.add_workspace("/tmp/repo".into());
        let tid = s.add_task("t".into(), String::new(), 1).unwrap();
        s.add_refine_tab(tid, "/tmp/repo".into()).unwrap();
        let refine_tab = s.task(tid).unwrap().refine_tab;
        s.sanitize();
        assert_eq!(s.task(tid).unwrap().refine_tab, refine_tab);

        s.task_mut(tid).unwrap().refine_tab = Some(TabId(9999));
        s.sanitize();
        assert_eq!(s.task(tid).unwrap().refine_tab, None);
    }
}
