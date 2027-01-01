//! Per-invocation isolation. The workspace can persist, scratch space and processes cannot.
pub(super) mod browser;
pub(super) mod computer;
mod host;
#[cfg(target_os = "linux")]
pub(super) mod linux;
mod process;
pub(super) mod shell;
mod web;
pub(super) mod workspace;
pub(super) use workspace::Workspace;
