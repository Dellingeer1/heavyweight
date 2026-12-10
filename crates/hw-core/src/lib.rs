//! Núcleo de Heavyweight: modelo de sesión, layout de panes, configuración,
//! persistencia y protocolo IPC. No depende de ninguna API de plataforma,
//! para que en el futuro pueda correr dentro de un daemon.

pub mod agent;
pub mod config;
pub mod env;
pub mod ipc;
pub mod layout;
pub mod model;
pub mod paths;
pub mod persist;
pub mod resume;
pub mod theme;
pub mod update;

pub use agent::{AgentState, AgentStatus};
pub use layout::{Direction, PaneTree, Rect, SplitDir};
pub use model::{
    PaneId, PaneMeta, Session, Tab, TabId, Workspace, WorkspaceId, project_name, project_root,
};
