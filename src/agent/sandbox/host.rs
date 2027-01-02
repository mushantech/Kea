//! Trusted local entry point only. The sandbox never falls back here.
use super::Workspace;
use crate::error::{INVALID, Result};
use std::{
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) fn command(exe: impl AsRef<OsStr>) -> Command {
    let mut cmd = Command::new(exe);
    cmd.env_clear();
    // Use the operator's environment for desktop integration and local
    // tools, without forwarding arbitrary env credentials to child processes.
    for name in [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TZ",
        "TMPDIR",
        "DISPLAY",
        "XAUTHORITY",
        "DBUS_SESSION_BUS_ADDRESS",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "XDG_CURRENT_DESKTOP",
        "SSH_AUTH_SOCK",
        "DEVELOPER_DIR",
    ] {
        if let Some(v) = env::var_os(name) {
            cmd.env(name, v);
        }
    }
    #[cfg(windows)]
    for name in [
        "SystemRoot",
        "SystemDrive",
        "WINDIR",
        "COMSPEC",
        "PATHEXT",
        "USERPROFILE",
        "USERNAME",
        "HOMEDRIVE",
        "HOMEPATH",
        "TEMP",
        "TMP",
        "LOCALAPPDATA",
        "APPDATA",
        "PROGRAMDATA",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "PROCESSOR_ARCHITECTURE",
        "NUMBER_OF_PROCESSORS",
    ] {
        if let Some(value) = env::var_os(name) {
            cmd.env(name, value);
        }
    }
    cmd
}

#[cfg(windows)]
pub(super) fn executable() -> Result<PathBuf> {
    let exe = if let Some(path) = env::var_os("KEA_BASH") {
        Some(PathBuf::from(path))
    } else {
        [
            ("ProgramFiles", "Git"),
            ("ProgramW6432", "Git"),
            ("LOCALAPPDATA", "Programs/Git"),
        ]
        .into_iter()
        .filter_map(|(key, dir)| {
            Some(
                PathBuf::from(env::var_os(key)?)
                    .join(dir)
                    .join("bin/bash.exe"),
            )
        })
        .find(|p| p.is_absolute() && p.is_file())
    };
    exe.filter(|p| p.is_absolute() && p.is_file())
        .ok_or(super::shell::HOST_BASH)
}

fn shell_path(path: &Path) -> Result<PathBuf> {
    #[cfg(windows)]
    return Ok(PathBuf::from(
        crate::runtime::drive_path(path)?.replace('\\', "/"),
    ));
    #[cfg(unix)]
    Ok(path.to_path_buf())
}

pub(super) fn bash(ws: &Workspace) -> Result<Command> {
    if !ws.full_access {
        return Err(INVALID);
    }
    #[cfg(unix)]
    let mut cmd = command("/bin/bash");
    #[cfg(windows)]
    let bash = executable()?;
    #[cfg(windows)]
    let mut cmd = command(&bash);
    let original = env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    let mut paths = vec![ws.tools.clone()];
    if let Some(tools) = &ws.extensions {
        paths.extend([tools.project.join("bin"), tools.global.join("bin")]);
        cmd.env("KEA_TOOLS", shell_path(&tools.project)?)
            .env("KEA_PROJECT_TOOLS", shell_path(&tools.project)?)
            .env("KEA_GLOBAL_TOOLS", shell_path(&tools.global)?)
            .env("npm_config_prefix", shell_path(&tools.project)?)
            .env("CARGO_INSTALL_ROOT", shell_path(&tools.project)?);
    }
    #[cfg(windows)]
    {
        let git = bash.parent().and_then(Path::parent).ok_or(INVALID)?;
        paths.extend(
            ["usr/bin", "cmd", "ucrt64/bin", "mingw64/bin", "bin"].map(|dir| git.join(dir)),
        );
        if let Some(home) = env::home_dir() {
            cmd.env("HOME", shell_path(&home)?);
        }
        cmd.env("MSYSTEM", "MINGW64")
            .env("CHERE_INVOKING", "1")
            .env("LANG", "C.UTF-8");
    }
    paths.extend(env::split_paths(&original));
    if let Some(dir) = ws.node.as_ref().and_then(|p| p.parent()) {
        paths.push(dir.into())
    }
    #[cfg(unix)]
    // Local Bash already inherits the user's PATH. Do not start a rustup
    // proxy (which may download a toolchain) before an unrelated command.
    if let Some(dir) = crate::runtime::bundled_rust() {
        paths.push(dir.join("bin"))
    }
    if let Some(dir) = crate::runtime::packages() {
        paths.push(dir.join("node_modules/.bin"))
    }
    #[cfg(windows)]
    let paths = paths
        .iter()
        .filter(|p| p.is_absolute())
        .filter_map(|p| shell_path(p).ok())
        .collect::<Vec<_>>();
    cmd.current_dir(shell_path(&ws.work)?)
        .args(["--noprofile", "--norc", "-s"])
        .env("PATH", env::join_paths(paths).map_err(|_| INVALID)?)
        .env("KEA_SCRATCH", shell_path(&ws.scratch)?)
        .env("KEA_HARNESS", shell_path(&ws.harness)?)
        .env(
            "KEA_CONTEXT",
            shell_path(&ws.context.join("transcript.json"))?,
        );
    if let Some(ui) = &ws.ui {
        cmd.env("KEA_UI", shell_path(ui)?);
    }
    Ok(cmd)
}
