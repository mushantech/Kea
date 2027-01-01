//! Only operator-installed runtimes can enter the sandbox. Never use project binaries for host discovery.
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};
fn setting(name: &str) -> Option<std::ffi::OsString> {
    env::var_os(format!("KEA_{name}")).or_else(|| env::var_os(format!("FDE_AGENT_{name}")))
}
fn bundled(name: &str) -> Option<PathBuf> {
    let p = setting("RUNTIME")
        .map(PathBuf::from)
        .or_else(|| Some(crate::storage::default_directory()?.join("runtime")))?
        .join(name);
    p.is_absolute().then_some(p)?.canonicalize().ok()
}
fn installed(name: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|exe| exe.is_file())?
        .canonicalize()
        .ok()
}
pub(crate) fn rust() -> Option<PathBuf> {
    static SYSROOT: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
        if let Some(dir) = setting("RUST_RUNTIME") {
            return Some(dir.into());
        }
        if let Some(root) = bundled("rust") {
            return Some(root);
        }
        // Keep the rustup proxy name when resolving the active toolchain.
        let p = env::split_paths(&env::var_os("PATH")?)
            .filter(|d| d.is_absolute())
            .map(|d| d.join("rustc"))
            .find(|p| p.is_file())?;
        let result = Command::new(p)
            .current_dir("/")
            .args(["--print", "sysroot"])
            .output()
            .ok()?;
        if !result.status.success() {
            return None;
        }
        Some(PathBuf::from(String::from_utf8(result.stdout).ok()?.trim()))
    });
    SYSROOT.clone()
}
pub(crate) fn node() -> Option<PathBuf> {
    setting("NODE")
        .map(PathBuf::from)
        .or_else(|| bundled("bin/node"))
        .or_else(|| installed("node"))
        .filter(|p| p.is_absolute() && p.is_file())
}
pub(crate) fn packages() -> Option<PathBuf> {
    let path = setting("WEB_RUNTIME")
        .map(PathBuf::from)
        .or_else(|| bundled("web"))?;
    if !path.is_absolute() || !path.join("node_modules").is_dir() {
        return None;
    }
    path.canonicalize().ok()
}
#[cfg(target_os = "macos")]
pub(crate) fn browsers() -> Option<PathBuf> {
    env::var_os("PLAYWRIGHT_BROWSERS_PATH")
        .map(PathBuf::from)
        .or_else(|| bundled("browsers"))
        .filter(|p| p.is_absolute() && p.is_dir())
}
pub(crate) fn overlaps(path: &Path) -> bool {
    [rust(), packages(), node(), bundled("")]
        .into_iter()
        .flatten()
        .filter_map(|d| d.canonicalize().ok())
        .any(|d| path.starts_with(&d) || d.starts_with(path))
}
