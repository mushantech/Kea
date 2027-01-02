//! A systemd user unit owns the resource limits. A new bubblewrap namespace
//! owns the process tree, private network and mount table. No host fallback.
use super::{
    Workspace,
    shell::{ISOLATION, START},
};
use crate::error::Result;
use rustix::process::getuid;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

pub(in crate::agent) fn runtime() -> PathBuf {
    PathBuf::from(format!("/run/user/{}", getuid().as_raw()))
}

// Large dependency trees must not fill the login session's shared tmpfs.
// Only task-specific subdirectories are ever bound into the namespace.
pub(in crate::agent) fn tasks() -> Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let dir = std::env::home_dir()
        .ok_or(ISOLATION)?
        .join(".cache/kea/tasks");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)?;
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.uid() != getuid().as_raw() || meta.mode() & 0o077 != 0 {
        return Err(ISOLATION);
    }
    Ok(dir.canonicalize()?)
}

pub(in crate::agent) fn user_manager(path: &str) -> Command {
    let mut cmd = Command::new(path);
    let dir = runtime();
    cmd.env_clear()
        .env("XDG_RUNTIME_DIR", &dir)
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}/bus", dir.display()),
        )
        .env("LANG", "C.UTF-8");
    cmd
}

fn mount(cmd: &mut Command, path: impl AsRef<OsStr>) {
    cmd.arg("--ro-bind").arg(&path).arg(&path);
}

pub(in crate::agent) fn command(ws: &Workspace, unit: &str, timeout: Duration) -> Result<Command> {
    if getuid().is_root() || !ws.scratch.starts_with(tasks()?) {
        return Err(ISOLATION);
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
        if ws.persistent {
            "MemoryMax=1G"
        } else {
            "MemoryMax=256M"
        },
        "MemorySwapMax=0",
        "CPUQuota=80%",
        "TasksMax=32",
        if ws.persistent {
            "LimitNOFILE=1024"
        } else {
            "LimitNOFILE=96"
        },
        "LimitCORE=0",
        "UMask=0077",
        "NoNewPrivileges=yes",
        "TimeoutStopSec=1",
        "KillMode=control-group",
    ] {
        cmd.arg("-p").arg(limit);
    }
    cmd.arg("-p")
        .arg(format!("RuntimeMaxSec={}", timeout.as_secs() + 1))
        .args([
            "--",
            "/usr/bin/bwrap",
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--hostname",
            "worker",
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
            "67108864",
            "--tmpfs",
            "/tmp",
        ]);
    for lib in ["/usr/lib", "/usr/lib64", "/usr/share/nodejs"] {
        if Path::new(lib).is_dir() {
            mount(&mut cmd, lib);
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
    ]);
    for exe in [
        "bash",
        "esbuild",
        "sh",
        "cat",
        "chmod",
        "cp",
        "date",
        "echo",
        "expr",
        "ls",
        "ln",
        "mkdir",
        "mv",
        "pwd",
        "rm",
        "rmdir",
        "sleep",
        "test",
        "awk",
        "basename",
        "cmp",
        "cut",
        "diff",
        "dirname",
        "du",
        "env",
        "find",
        "fold",
        "grep",
        "head",
        "od",
        "paste",
        "printf",
        "sed",
        "sort",
        "sqlite3",
        "tail",
        "tee",
        "touch",
        "tr",
        "uniq",
        "wc",
        "xargs",
        "python3",
        "stat",
        "true",
        "false",
        "seq",
        "sha256sum",
        "sha512sum",
        "base64",
        "readlink",
        "realpath",
        "file",
        "split",
        "truncate",
        "mktemp",
        "install",
        "make",
        "unzip",
        "zip",
        "gzip",
        "gunzip",
        "tar",
        "xz",
        "bzip2",
        "git",
        "curl",
        "wget",
        "rg",
        "fdfind",
        "perl",
        "timeout",
        "rev",
        "nl",
        "comm",
        "join",
        "expand",
        "unexpand",
        "tac",
        "column",
        "patch",
        "nproc",
        "uname",
        "id",
        "whoami",
        "getconf",
        "which",
        "clear",
    ] {
        let path = Path::new("/usr/bin").join(exe);
        if path.is_file() {
            mount(&mut cmd, path);
        }
    }
    if Path::new("/usr/bin/fdfind").is_file() {
        cmd.args(["--symlink", "fdfind", "/usr/bin/fd"]);
    }
    if let Some(runtime) = super::workspace::rust_runtime() {
        for dir in ["/usr/libexec/gcc", "/usr/include"] {
            if Path::new(dir).is_dir() {
                mount(&mut cmd, dir)
            }
        }
        for folder in ["lib", "bin"] {
            cmd.arg("--ro-bind")
                .arg(runtime.join(folder))
                .arg(format!("/rust/{folder}"));
        }
        for name in ["cc", "gcc", "ld", "as", "ar", "strip", "objcopy", "ranlib"] {
            let exe = Path::new("/usr/bin").join(name);
            if exe.is_file() {
                mount(&mut cmd, exe)
            }
        }
        cmd.args(["--setenv", "KEA_RUST_BIN", "/rust/bin"]);
    }
    if let Some(tools) = &ws.extensions {
        cmd.arg("--bind").arg(&tools.project).args([
            "/project-tools",
            "--setenv",
            "KEA_PROJECT_TOOLS",
            "/project-tools",
        ]);
        cmd.arg("--bind").arg(&tools.global).args([
            "/global-tools",
            "--setenv",
            "KEA_GLOBAL_TOOLS",
            "/global-tools",
        ]);
    }
    if let Some(ui) = &ws.ui {
        cmd.arg("--bind")
            .arg(ui)
            .args(["/ui", "--setenv", "KEA_UI", "/ui"]);
    }
    if ws.harness.is_dir() {
        cmd.arg("--bind").arg(&ws.harness).args([
            "/harness",
            "--setenv",
            "KEA_HARNESS",
            "/harness",
        ]);
    }
    if let Some(node) = &ws.node {
        cmd.arg("--ro-bind").arg(node).arg("/usr/bin/node");
    }
    if let Some(gateway) = &ws.web {
        cmd.arg("--ro-bind").arg(&gateway.dir).arg("/gateway");
        for path in [
            "/etc/ssl/certs/ca-certificates.crt",
            "/etc/ssl/openssl.cnf",
            "/usr/share/git-core/templates",
        ] {
            if Path::new(path).exists() {
                mount(&mut cmd, path);
            }
        }
        cmd.args([
            "--setenv",
            "GIT_SSL_CAINFO",
            "/etc/ssl/certs/ca-certificates.crt",
            "--setenv",
            "SSL_CERT_FILE",
            "/etc/ssl/certs/ca-certificates.crt",
            "--setenv",
            "KEA_RELAY",
            "/gateway/relay.cjs",
        ]);
    }
    if ws.context.is_dir() {
        cmd.arg("--bind").arg(&ws.context).args([
            "/context",
            "--setenv",
            "KEA_CONTEXT",
            "/context/transcript.json",
        ]);
    }
    if let Some(runtime) = crate::runtime::packages() {
        let package = runtime.join("node_modules/npm");
        if package.is_dir() {
            cmd.arg("--ro-bind")
                .arg(package)
                .arg("/libraries/node_modules/npm");
        }
        if runtime.join("node_modules/npm/bin/npm-cli.js").is_file() {
            for name in ["npm", "npx"] {
                cmd.arg("--symlink")
                    .arg(format!("/libraries/node_modules/npm/bin/{name}-cli.js"))
                    .arg(format!("/usr/bin/{name}"));
            }
        }
        cmd.args([
            "--setenv",
            "NODE_PATH",
            "/libraries/node_modules",
            "--setenv",
            "GOMAXPROCS",
            "1",
        ]);
    }
    cmd.arg("--bind")
        .arg(&ws.scratch)
        .arg("/scratch")
        .arg("--bind")
        .arg(&ws.work)
        .arg("/work")
        .arg("--ro-bind")
        .arg(&ws.tools)
        .arg("/tools")
        .args([
            "--remount-ro",
            "/",
            "--setenv",
            "PATH",
            "/tools:/usr/bin:/bin",
            "--setenv",
            "HOME",
            "/work",
            "--setenv",
            "TMPDIR",
            "/scratch",
            "--setenv",
            "LANG",
            "C.UTF-8",
            "--setenv",
            "PYTHONDONTWRITEBYTECODE",
            "1",
            "--setenv",
            "NODE_OPTIONS",
            if ws.persistent {
                ""
            } else {
                "--max-old-space-size=128 --no-addons"
            },
            "--chdir",
            "/work",
            "/bin/bash",
            "--noprofile",
            "--norc",
            "-c",
            START,
            "bootstrap",
            "96",
        ]);
    Ok(cmd)
}

pub(in crate::agent) fn stop(unit: &str) {
    let _ = user_manager("/usr/bin/systemctl")
        .args(["--user", "stop", unit])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}
