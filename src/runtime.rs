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
        .map(|dir| dir.join(format!("{name}{}", env::consts::EXE_SUFFIX)))
        .find(|exe| exe.is_file())?
        .canonicalize()
        .ok()
}
pub(crate) fn bundled_rust() -> Option<PathBuf> {
    setting("RUST_RUNTIME")
        .map(PathBuf::from)
        .or_else(|| bundled("rust"))
        .filter(|dir| dir.is_absolute())
}
pub(crate) fn rust() -> Option<PathBuf> {
    static SYSROOT: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
        if let Some(root) = bundled_rust() {
            return Some(root);
        }
        // Keep the rustup proxy name when resolving the active toolchain.
        // Finder and Windows Start may not inherit the terminal's rustup PATH.
        let user_bin = env::home_dir().map(|home| home.join(".cargo/bin"));
        let p = env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .chain(user_bin)
            .filter(|d| d.is_absolute())
            .map(|d| d.join(format!("rustc{}", env::consts::EXE_SUFFIX)))
            .find(|p| p.is_file())?;
        let mut command = Command::new(p);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command
                .current_dir(system_root()?)
                .creation_flags(NO_WINDOW);
        }
        #[cfg(unix)]
        command.current_dir("/");
        let result = command.args(["--print", "sysroot"]).output().ok()?;
        if !result.status.success() {
            return None;
        }
        Some(PathBuf::from(String::from_utf8(result.stdout).ok()?.trim()))
    });
    SYSROOT.clone()
}
#[cfg(target_os = "macos")]
pub(crate) fn input_helper() -> Option<PathBuf> {
    bundled("bin/kea-input").filter(|path| path.is_file())
}
pub(crate) fn node() -> Option<PathBuf> {
    setting("NODE")
        .map(PathBuf::from)
        .or_else(|| bundled(&format!("bin/node{}", env::consts::EXE_SUFFIX)))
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

#[cfg(windows)]
pub(crate) const NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
pub(crate) fn system_root() -> Option<PathBuf> {
    env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

#[cfg(windows)]
pub(crate) fn powershell() -> crate::error::Result<Command> {
    use std::os::windows::process::CommandExt;
    let system = system_root().ok_or(crate::error::STORAGE)?.join("System32");
    let mut cmd = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    cmd.current_dir(&system).creation_flags(NO_WINDOW).args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-STA",
        "-Command",
    ]);
    Ok(cmd)
}

// Git for Windows, .NET Framework and WSL cannot interpret Windows extended
// path syntax. Keep paths verbatim for Rust I/O and convert at these boundaries.
#[cfg(windows)]
pub(crate) fn drive_path(path: &Path) -> crate::error::Result<&str> {
    use crate::error::INVALID;
    let path = path.to_str().ok_or(INVALID)?;
    let p = path.strip_prefix(r"\\?\").unwrap_or(path);
    match Path::new(p).components().next() {
        Some(std::path::Component::Prefix(pre))
            if matches!(pre.kind(), std::path::Prefix::Disk(_)) && Path::new(p).is_absolute() =>
        {
            Ok(p)
        }
        _ => Err(INVALID),
    }
}
