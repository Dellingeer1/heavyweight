//! Terminales de Heavyweight: reactor de E/S (un hilo para todos los PTY),
//! emulación VT (alacritty_terminal), IPC y detección de agentes.

pub mod agents;
pub mod palette;
pub mod proc;
pub mod pty;
pub mod reactor;

pub use alacritty_terminal;
pub use reactor::{
    AgentSession, AgentSnapshot, Command, CommandSpec, Outbox, PaneHandle, Reactor, ReactorEvent,
    SharedTerm, SpawnOptions,
};
