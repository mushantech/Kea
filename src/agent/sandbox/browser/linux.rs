//! No workspace mount. An external page gets the isolated proxy socket. The
//! external cgroup bounds the entire browser tree, including hung renderers.
use super::{Command, OFFLINE, Path, Result};
use crate::agent::sandbox::linux::{tasks, user_manager};
use rustix::process::getuid;

pub(in crate::agent) fn command(
    dir: &Path,
    node: &Path,
    scripts: &Path,
    unit: &str,
    gateway: Option<&crate::agent::sandbox::web::Gateway>,
) -> Result<Command> {
    if getuid().is_root() || !scripts.starts_with(tasks()?) {
        return Err(OFFLINE);
    }
    let mut cmd = user_manager("/usr/bin/systemd-run");
    cmd.args([
        "--user",
        "--pipe",
        "--wait",
        "--collect",
        "--quiet",
        "--service-type=exec",
        "--unit",
        unit,
    ]);
    for limit in [
        "MemoryMax=384M",
        "MemorySwapMax=0",
        "CPUQuota=90%",
        "TasksMax=128",
        "LimitNOFILE=1024",
        "LimitCORE=0",
        "LimitFSIZE=8388608",
        "UMask=0077",
        "NoNewPrivileges=yes",
        "RuntimeMaxSec=24",
        "TimeoutStopSec=1",
        "KillMode=control-group",
    ] {
        cmd.arg("-p").arg(limit);
    }
    cmd.args([
        "--",
        "/usr/bin/bwrap",
        "--unshare-all",
        "--unshare-user",
        "--disable-userns",
        "--hostname",
        "kea-browser",
        "--cap-drop",
        "ALL",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--size",
        "100663296",
        "--tmpfs",
        "/tmp",
        "--size",
        "16777216",
        "--tmpfs",
        "/dev/shm",
    ]);
    if let Some(gateway) = gateway {
        cmd.arg("--ro-bind")
            .arg(&gateway.dir)
            .arg("/gateway")
            .args(["--setenv", "KEA_RELAY", "/gateway/relay.cjs"]);
        for file in ["/etc/ssl/certs/ca-certificates.crt", "/etc/ssl/openssl.cnf"] {
            if Path::new(file).exists() {
                cmd.args(["--ro-bind", file, file]);
            }
        }
    }
    for lib in [
        "/usr/lib",
        "/usr/lib64",
        "/usr/share/nodejs",
        "/usr/share/fonts",
        "/usr/share/fontconfig",
        "/etc/fonts",
        "/var/cache/fontconfig",
        "/usr/share/icu",
        "/usr/share/zoneinfo",
    ] {
        if Path::new(lib).is_dir() {
            cmd.args(["--ro-bind", lib, lib]);
        }
    }
    cmd.args([
        "--symlink",
        "usr/lib",
        "lib",
        "--symlink",
        "usr/lib64",
        "lib64",
        "--symlink",
        "usr/bin",
        "bin",
        "--ro-bind",
    ])
    .arg(node)
    .arg("/usr/bin/node")
    .arg("--ro-bind")
    .arg(dir.join("node_modules/playwright-core"))
    .arg("/runner/node_modules/playwright-core")
    .arg("--ro-bind")
    .arg(scripts)
    .arg("/runner/src")
    .args([
        "--remount-ro",
        "/",
        "--setenv",
        "PATH",
        "/usr/bin",
        "--setenv",
        "LANG",
        "C.UTF-8",
        "--setenv",
        "HOME",
        "/tmp",
        "--setenv",
        "TMPDIR",
        "/tmp",
        "--setenv",
        "NODE_OPTIONS",
        "--max-old-space-size=112",
        "--setenv",
        "KEA_CHROMIUM",
        "/usr/lib/chromium/chromium-headless-shell",
        "--chdir",
        "/tmp",
        "/usr/bin/node",
        "/runner/src/worker.cjs",
    ]);
    Ok(cmd)
}
