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
#[cfg(windows)]
pub(super) mod wsl;
pub(super) use workspace::Workspace;

#[cfg(windows)]
pub(super) fn local_bash_exists() -> bool {
    host::executable().is_ok()
}
