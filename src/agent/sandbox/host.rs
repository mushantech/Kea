//! Trusted local entry point only. The sandbox never falls back here.
use super::Workspace;
use crate::error::{INVALID, Result};
use std::{env, process::Command};

pub(super) fn command(exe: &str) -> Command {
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
    cmd
}

pub(super) fn bash(ws: &Workspace) -> Result<Command> {
    if !ws.full_access {
        return Err(INVALID);
    }
    let mut cmd = command("/bin/bash");
    let original = env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    let mut paths = vec![ws.tools.clone()];
    if let Some(tools) = &ws.extensions {
        paths.extend([tools.project.join("bin"), tools.global.join("bin")]);
        cmd.env("KEA_TOOLS", &tools.project)
            .env("KEA_PROJECT_TOOLS", &tools.project)
            .env("KEA_GLOBAL_TOOLS", &tools.global)
            .env("npm_config_prefix", &tools.project)
            .env("CARGO_INSTALL_ROOT", &tools.project);
    }
    paths.extend(env::split_paths(&original));
    if let Some(dir) = ws.node.as_ref().and_then(|p| p.parent()) {
        paths.push(dir.into())
    }
    if let Some(dir) = super::workspace::rust_runtime() {
        paths.push(dir.join("bin"))
    }
    if let Some(dir) = crate::runtime::packages() {
        paths.push(dir.join("node_modules/.bin"))
    }
    cmd.current_dir(&ws.work)
        .args(["--noprofile", "--norc", "-s"])
        .env("PATH", env::join_paths(paths).map_err(|_| INVALID)?)
        .env("KEA_SCRATCH", &ws.scratch)
        .env("KEA_HARNESS", &ws.harness)
        .env("KEA_CONTEXT", ws.context.join("transcript.json"));
    if let Some(ui) = &ws.ui {
        cmd.env("KEA_UI", ui);
    }
    Ok(cmd)
}
