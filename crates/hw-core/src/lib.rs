//! Núcleo de Heavyweight: modelo de sesión, layout de panes, configuración,
//! persistencia y protocolo IPC. No depende de ninguna API de plataforma,
//! para que en el futuro pueda correr dentro de un daemon.

pub mod agent;
pub mod ci;
pub mod config;
pub mod diff;
pub mod editor;
pub mod env;
pub mod files;
pub mod fuzzy;
pub mod git;
pub mod git_status;
pub mod ipc;
pub mod launch;
pub mod layout;
pub mod missing;
pub mod model;
pub mod note;
pub mod paths;
pub mod persist;
pub mod pr;
pub mod profile;
pub mod project;
pub mod recipe;
pub mod refine;
pub mod resume;
pub mod reviewer;
pub mod search;
pub mod task;
pub mod theme;
pub mod tree;
pub mod update;
pub mod verify;

pub use agent::{AgentState, AgentStatus};
pub use launch::{
    LaunchArgs, LaunchSpec, LaunchSpecs, PermissionsSpec, RefineArgs, RefineSpec, ReviewArgs,
    ReviewSpec, agent_warning, integration_source, merge_permissions, review_permissions,
};
pub use layout::{Direction, PaneTree, Rect, SplitDir};
pub use model::{
    MainScreen, PaneCtx, PaneId, PaneLoc, PaneMeta, ReviewTarget, Session, Tab, TabId, Workspace,
    WorkspaceId, project_name, project_root,
};
pub use note::{NoteSide, ReviewNote, notes_message};
pub use pr::{PrChecks, PrNeed, PrPhase, PrStatus};
pub use profile::{DEFAULT_PROFILE, Profile, RolesConfig};
pub use reviewer::{AgentReview, CriterionReport, CriterionResult, Importance, ReviewOutcome};
pub use task::{
    Conversation, MAX_DESCRIPTION_CHARS, PrInfo, ProjectTasks, Proposal, Task, TaskId, TaskKind,
    TaskOutcome, TaskStatus, TasksStore, WorkspaceView, list_rank, sort_finished, sort_for_list,
};
