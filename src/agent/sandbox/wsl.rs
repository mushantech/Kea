//! Optional offline Linux execution for Windows. Git Bash is separate and
//! only runs after a local grant. Never fall back from WSL to a host command.
use super::{
    Workspace,
    shell::{ISOLATION, START},
};
use crate::{error::Result, runtime};
use std::{process::Command, time::Duration};

pub(in crate::agent) fn distribution() -> Option<String> {
    std::env::var("KEA_WSL_DISTRO").ok().filter(|name| {
        !name.is_empty()
            && name.len() <= 128
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    })
}

pub(super) fn command(ws: &Workspace, timeout: Duration) -> Result<Command> {
    let name = distribution().ok_or(ISOLATION)?;
    let root = runtime::system_root().ok_or(ISOLATION)?;
    let mut cmd = Command::new(root.join("System32/wsl.exe"));
    // Only host-generated paths and a static bootstrap become arguments.
    // Untrusted scripts are read on stdin by the inner bash after bwrap.
    cmd.current_dir(root).env_remove("WSLENV").args([
        "--distribution",
        &name,
        "--cd",
        "/",
        "--exec",
        "/usr/bin/env",
        "-i",
        "PATH=/usr/bin:/bin",
        "LANG=C.UTF-8",
        "/bin/bash",
        "--noprofile",
        "--norc",
        "-c",
        include_str!("wsl.sh"),
        "kea-wsl",
        START,
        &timeout.as_secs().max(1).to_string(),
    ]);
    let paths = [
        Some(ws.work.as_path()),
        Some(&ws.scratch),
        Some(&ws.tools),
        Some(ws.context.as_path()).filter(|p| p.is_dir()),
        Some(ws.harness.as_path()).filter(|p| p.is_dir()),
        ws.ui.as_deref(),
        ws.extensions.as_ref().map(|s| s.project.as_path()),
        ws.extensions.as_ref().map(|s| s.global.as_path()),
    ];
    for path in paths {
        if let Some(path) = path {
            let _parents = crate::storage::pin_directory(path)?;
            cmd.arg(runtime::drive_path(path)?);
        } else {
            cmd.arg("-");
        }
    }
    Ok(cmd)
}
