pub mod adapter;
pub mod ask;
mod dialog_text;
pub mod pane;
pub mod plan;
pub mod subagents;
mod tail;
#[cfg(any(windows, test))]
pub mod termhost;
pub mod tmux;
pub mod transcript;
pub mod winsettings;

pub use adapter::{AdapterConfig, ClaudeCodeEngine};
