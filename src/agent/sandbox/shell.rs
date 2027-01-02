//! Only the selected Bash process parses scripts. Isolation failures never
//! fall back to a host shell. Host access is an explicit local choice.
use super::process::Process;
use super::workspace::{self, Workspace};
use crate::error::{INVALID, Problem, Result};
use reqwest::StatusCode;
use serde::Serialize;
#[cfg(target_os = "macos")]
use std::process::Command;
use std::{
    io::{self, PipeWriter, Read, Seek, Write},
    process::Stdio,
    sync::mpsc,
    time::Duration,
};

#[cfg(windows)]
pub(super) const HOST_BASH: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "Git Bash could not start. Repair Kea or install Git for Windows, then retry.",
);
#[cfg(windows)]
pub(in crate::agent) const ISOLATION: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "Isolated Bash requires KEA_WSL_DISTRO, a trusted WSL2 distribution with bubblewrap and Windows interop disabled. No command ran. The user can also choose Approve for me or Full access for local Bash.",
);
#[cfg(unix)]
pub(in crate::agent) const ISOLATION: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "Isolated Bash could not start. Run kea doctor and verify the sandbox prerequisites.",
);
const OUTPUT: u64 = 32768;
pub(in crate::agent) const MAX_SCRIPT: usize = 4 * 1024 * 1024;
pub(in crate::agent) const START: &str = r#"
umask 077
export GIT_ATTR_NOSYSTEM=1 GIT_TEMPLATE_DIR= GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0
export GIT_AUTHOR_NAME=Kea GIT_AUTHOR_EMAIL=agent@localhost
export GIT_COMMITTER_NAME="$GIT_AUTHOR_NAME" GIT_COMMITTER_EMAIL="$GIT_AUTHOR_EMAIL"
export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=init.defaultBranch GIT_CONFIG_VALUE_0=main
ulimit -c 0 && ulimit -u "$1" || exit 125
if [[ -z "${KEA_PROJECT_TOOLS:-}" ]]; then
    ulimit -n 96 && ulimit -t 20 || exit 125
fi
if [[ -n "${KEA_RELAY:-}" ]]; then
    read -rt 5 KEA_WEB_PROXY < <(/usr/bin/node "$KEA_RELAY") || exit 125
fi
if [[ -n "${KEA_WEB_PROXY:-}" ]]; then
    export http_proxy="$KEA_WEB_PROXY" https_proxy="$KEA_WEB_PROXY" HTTP_PROXY="$KEA_WEB_PROXY" HTTPS_PROXY="$KEA_WEB_PROXY"
    export npm_config_proxy="$KEA_WEB_PROXY" npm_config_https_proxy="$KEA_WEB_PROXY"
fi
if [[ -n "${KEA_RUST_BIN:-}" ]]; then
    export PATH="$KEA_RUST_BIN:$PATH"
    export CARGO_HOME="$TMPDIR/cargo" CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="$TMPDIR/target"
fi
export KEA_SCRATCH="$TMPDIR"
export npm_config_cache="$TMPDIR/npm-cache" npm_config_update_notifier=false npm_config_audit=false npm_config_fund=false
export npm_config_fetch_retries=1 npm_config_fetch_retry_mintimeout=800 npm_config_fetch_timeout=25000
export npm_config_prefix="$HOME/node_modules/.local" npm_config_userconfig=/dev/null
if [[ -n "${KEA_PROJECT_TOOLS:-}" ]]; then
    export KEA_TOOLS="$KEA_PROJECT_TOOLS"
    export npm_config_prefix="$KEA_TOOLS" CARGO_INSTALL_ROOT="$KEA_TOOLS"
    export PATH="$KEA_PROJECT_TOOLS/bin:$KEA_GLOBAL_TOOLS/bin:$PATH"
fi
export PATH="$PATH:$HOME/node_modules/.bin:$npm_config_prefix/bin"
exec /bin/bash --noprofile --norc -s
"#;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Outcome {
    pub exit_code: Option<i32>,
    signal: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub truncated: bool,
    pub quota_exceeded: bool,
}

impl Outcome {
    pub fn success(&self) -> bool {
        self.exit_code == Some(0) && !self.timed_out && !self.quota_exceeded
    }
}

// Drain both streams while Bash is running. Only the text returned to the
// model is bounded. A noisy tool must not fill the host's temporary volume.
type Capture = mpsc::Receiver<io::Result<Vec<u8>>>;

fn capture() -> Result<(PipeWriter, Capture)> {
    let (mut reader, writer) = io::pipe()?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("kea-output".into())
        .spawn(move || {
            let mut prefix = Vec::new();
            let result = reader.by_ref().take(OUTPUT + 1).read_to_end(&mut prefix);
            let truncated = prefix.len() as u64 > OUTPUT;
            let _ = tx.send(result.map(|_| prefix));
            if truncated {
                let _ = io::copy(&mut reader, &mut io::sink());
            }
        })?;
    Ok((writer, rx))
}
fn output(rx: Capture) -> Result<(String, bool)> {
    // A detached descendant may have inherited the writer. Never wait for
    // such a process after the foreground command has already finished.
    let Ok(result) = rx.recv_timeout(Duration::from_secs(1)) else {
        return Ok((String::new(), true));
    };
    let mut bytes = result?;
    let truncated = bytes.len() as u64 > OUTPUT;
    bytes.truncate(OUTPUT as usize);
    Ok((String::from_utf8_lossy(&bytes).into_owned(), truncated))
}

#[cfg(target_os = "macos")]
fn apple_toolchain() -> Option<(&'static std::path::Path, &'static std::path::Path)> {
    use std::{path::PathBuf, sync::LazyLock};
    fn developer_path(args: &[&str]) -> Option<PathBuf> {
        let result = Command::new("/usr/bin/xcrun")
            .env_clear()
            .args(args)
            .output()
            .ok()?;
        if !result.status.success() {
            return None;
        }
        PathBuf::from(String::from_utf8(result.stdout).ok()?.trim())
            .canonicalize()
            .ok()
    }
    // Missing optional build tools must not prevent Bash or Git from starting.
    static SDK: LazyLock<Option<PathBuf>> = LazyLock::new(|| developer_path(&["--show-sdk-path"]));
    static CLANG: LazyLock<Option<PathBuf>> =
        LazyLock::new(|| developer_path(&["--find", "clang"]));
    Some((SDK.as_deref()?, CLANG.as_deref()?.parent()?))
}

#[cfg(target_os = "macos")]
fn command(ws: &Workspace) -> Result<Command> {
    use rustix::process::getuid;
    let count = Command::new("/bin/ps")
        .env_clear()
        .args(["-U", &getuid().as_raw().to_string(), "-o", "pid="])
        .output()
        .map_err(|_| ISOLATION)?;
    if !count.status.success() {
        return Err(ISOLATION);
    }
    // RLIMIT_NPROC counts all of this uid's processes, including the desktop.
    let ceiling = count.stdout.iter().filter(|&&b| b == b'\n').count() + 24;
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    let node = ws
        .node
        .as_deref()
        .unwrap_or_else(|| std::path::Path::new("/bin/bash"));
    cmd.env_clear();
    let runtime = crate::runtime::packages();
    static GIT: std::sync::LazyLock<std::path::PathBuf> = std::sync::LazyLock::new(|| {
        Command::new("/usr/bin/xcrun")
            .env_clear()
            .args(["--find", "git"])
            .output()
            .ok()
            .filter(|r| r.status.success())
            .and_then(|r| String::from_utf8(r.stdout).ok())
            .map(|s| std::path::PathBuf::from(s.trim()))
            .unwrap_or_else(|| "/usr/bin/git".into())
    });
    let git_dir = GIT.parent().ok_or(INVALID)?;
    let git_core = git_dir.parent().ok_or(INVALID)?.join("libexec/git-core");
    cmd.env("GIT_EXEC_PATH", &git_core);
    let libraries = runtime
        .as_ref()
        .map(|dir| dir.join("node_modules"))
        .unwrap_or_else(|| ws.tools.clone());
    for (name, path) in [
        ("WORK", ws.work.as_path()),
        ("SCRATCH", &ws.scratch),
        ("ROOT", ws.scratch.parent().ok_or(INVALID)?),
        ("TOOLS", &ws.tools),
        ("CONTEXT", &ws.context),
        ("HARNESS", &ws.harness),
        ("GIT", GIT.as_path()),
        ("GIT_CORE", &git_core),
        ("LIBRARIES", &libraries),
        ("NODE", node),
    ] {
        cmd.arg("-D")
            .arg(format!("{name}={}", path.to_str().ok_or(INVALID)?));
    }
    // git and node canonicalize each component of their read-only roots.
    // Allow stat on those exact ancestors, never directory listings.
    let mut profile = include_str!("macos.sb").to_owned();
    // Only the Python framework shipped alongside Apple's developer tools.
    // Resolving the whole interpreter search path would expose private packages.
    static PYTHON: std::sync::LazyLock<Option<std::path::PathBuf>> =
        std::sync::LazyLock::new(|| {
            let bin = GIT.parent()?;
            let interpreter = bin.join("python3").canonicalize().ok()?;
            let framework = interpreter
                .ancestors()
                .find(|p| p.ends_with("Python3.framework"))?;
            let developer = bin.parent()?.parent()?;
            (framework == developer.join("Library/Frameworks/Python3.framework"))
                .then(|| framework.to_path_buf())
        });
    if let Some(framework) = PYTHON.as_ref() {
        cmd.arg("-D")
            .arg(format!("PYTHON={}", framework.display()))
            .arg("-D")
            .arg(format!("PYTHON_LINK={}", git_dir.join("python3").display()));
        profile.push_str(
            r#"
(allow file-read* file-map-executable process-exec (subpath (param "PYTHON")) (literal (param "PYTHON_LINK")))
"#,
        );
        cmd.env("PYTHONNOUSERSITE", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1");
    }
    if let Some(runtime) = workspace::rust_runtime()
        && let Some((sdk, bin)) = apple_toolchain()
    {
        let cc_lib = bin.parent().ok_or(INVALID)?.join("lib");
        for (name, p) in [
            ("CC_LIB", cc_lib.as_path()),
            ("RUST", runtime.as_path()),
            ("SDK", sdk),
            ("CC", bin),
        ] {
            cmd.arg("-D").arg(format!("{name}={}", p.display()));
        }
        profile.push_str(
            r#"
(allow file-read* (subpath (param "SDK")))
(allow file-read* file-map-executable (subpath (param "CC_LIB")))
(allow file-read* file-map-executable process-exec (subpath (param "RUST")) (subpath (param "CC")))
(allow file-map-executable process-exec (subpath (param "HARNESS")))
"#,
        );
        cmd.env(
            "KEA_RUST_BIN",
            format!("{}/bin:{}", runtime.display(), bin.display()),
        )
        .env("SDKROOT", sdk);
    }
    if let Some(tools) = &ws.extensions {
        for (name, path) in [
            ("KEA_PROJECT_TOOLS", &tools.project),
            ("KEA_GLOBAL_TOOLS", &tools.global),
        ] {
            cmd.arg("-D")
                .arg(format!("{name}={}", path.to_str().ok_or(INVALID)?))
                .env(name, path);
            profile.push_str(&format!("\n(allow file-read* file-write* process-exec file-map-executable (subpath (param \"{name}\")))"));
        }
    }
    if let Some(ui) = &ws.ui {
        cmd.arg("-D")
            .arg(format!("PERSONAL_UI={}", ui.to_str().ok_or(INVALID)?))
            .env("KEA_UI", ui);
        profile.push_str("\n(allow file-read* file-write* (subpath (param \"PERSONAL_UI\")))");
    }
    if ws.harness.is_dir() {
        cmd.env("KEA_HARNESS", &ws.harness);
    }
    let socket = ws.tools.join("model.sock");
    if socket.exists() {
        cmd.arg("-D")
            .arg(format!("MODEL_SOCKET={}", socket.to_str().ok_or(INVALID)?));
        profile.push_str("\n(allow network-outbound (literal (param \"MODEL_SOCKET\")))");
    }
    if let Some(gateway) = &ws.web {
        profile.push_str(&format!(
            "\n(allow network-outbound (remote ip \"localhost:{}\"))",
            gateway.port
        ));
        cmd.env(
            "KEA_WEB_PROXY",
            format!("http://127.0.0.1:{}", gateway.port),
        );
        cmd.env("GIT_SSL_CAINFO", "/private/etc/ssl/cert.pem")
            .env("CURL_CA_BUNDLE", "/private/etc/ssl/cert.pem");
    }
    let ancestors = [&libraries, &ws.work, &ws.tools, &ws.scratch, &*GIT]
        .into_iter()
        .chain(PYTHON.iter())
        .chain(ws.ui.iter())
        .chain(
            ws.extensions
                .iter()
                .flat_map(|roots| [&roots.project, &roots.global]),
        )
        .flat_map(|path| path.ancestors().skip(1))
        .collect::<std::collections::BTreeSet<_>>();
    for (index, ancestor) in ancestors.iter().enumerate() {
        let param = format!("PARENT{index}");
        cmd.arg("-D")
            .arg(format!("{param}={}", ancestor.to_str().ok_or(INVALID)?));
        profile.push_str(&format!(
            "\n(allow file-read-metadata (literal (param \"{param}\")))"
        ));
    }
    cmd.args([
        "-p",
        &profile,
        "/bin/bash",
        "--noprofile",
        "--norc",
        "-c",
        START,
        "bootstrap",
        &ceiling.to_string(),
    ]);
    let bins = libraries.join(".bin");
    let mut path = vec![ws.tools.as_path(), git_dir, &bins];
    if let Some(dir) = ws.node.as_ref().and_then(|p| p.parent()) {
        path.push(dir);
    }
    path.extend([
        std::path::Path::new("/usr/bin"),
        std::path::Path::new("/bin"),
    ]);
    cmd.current_dir(&ws.work)
        .env("PATH", std::env::join_paths(path).map_err(|_| INVALID)?)
        .env("HOME", &ws.work)
        .env("TMPDIR", &ws.scratch)
        .env("LANG", "C")
        .env(
            "NODE_OPTIONS",
            format!(
                "{}--require={}",
                if ws.persistent {
                    ""
                } else {
                    "--max-old-space-size=128 --no-addons "
                },
                ws.tools.join("node-runtime.cjs").display()
            ),
        );
    if ws.context.is_dir() {
        cmd.env("KEA_CONTEXT", ws.context.join("transcript.json"));
    }
    Ok(cmd)
}

impl Workspace {
    fn over_quota(&self) -> bool {
        (!self.persistent
            && (!workspace::within_quota(&self.work) || !workspace::within_quota(&self.scratch)))
            || (self.harness.is_dir() && !workspace::within_quota(&self.harness))
            || (self.context.is_dir() && !workspace::within_quota(&self.context))
    }
    fn launch(
        &self,
        script: &str,
        timeout: Duration,
        local: bool,
    ) -> Result<(Process, Capture, Capture)> {
        if script.trim().is_empty() || script.len() > MAX_SCRIPT || script.contains('\0') {
            return Err(INVALID);
        }
        let (mut cmd, unit) = if self.full_access {
            (super::host::bash(self)?, String::new())
        } else {
            let unit = format!("kea-run-{}.service", crate::storage::new_id()?);
            #[cfg(target_os = "macos")]
            let cmd = command(self)?;
            #[cfg(windows)]
            let cmd = super::wsl::command(self, timeout)?;
            #[cfg(target_os = "linux")]
            let cmd = super::linux::command(self, &unit, timeout)?;
            (cmd, unit)
        };
        if local {
            // Do not resolve a locally approved utility through a project
            // installation or a user-supplied PATH. Git Bash maps /usr/bin.
            #[cfg(unix)]
            cmd.env("PATH", "/usr/bin:/bin");
            #[cfg(windows)]
            cmd.env("PATH", "/usr/bin:/bin:/mingw64/bin");
        }
        let mut stdin = tempfile::tempfile()?;
        stdin.write_all(script.as_bytes())?;
        stdin.rewind()?;
        let (out, stdout) = capture()?;
        let (err, stderr) = capture()?;
        cmd.stdin(Stdio::from(stdin)).stdout(out).stderr(err);
        let process = Process::spawn(cmd, unit, timeout).map_err(|_| ISOLATION)?;
        Ok((process, stdout, stderr))
    }
    pub fn bash(&self, script: &str, timeout: Duration) -> Result<Outcome> {
        let (process, out, err) = self.launch(script, timeout, false)?;
        outcome(process.wait(|| self.over_quota())?, out, err)
    }
    pub async fn bash_async(&self, script: &str, timeout: Duration) -> Result<Outcome> {
        self.checked_bash(script, timeout, false).await
    }
    pub async fn checked_bash(
        &self,
        script: &str,
        timeout: Duration,
        local: bool,
    ) -> Result<Outcome> {
        let (process, out, err) = match self.launch(script, timeout, local) {
            #[cfg(windows)]
            Err(e) if e == ISOLATION || e == HOST_BASH => {
                let message = if self.full_access {
                    HOST_BASH
                } else {
                    ISOLATION
                };
                return Ok(Outcome {
                    exit_code: Some(125),
                    signal: None,
                    stdout: String::new(),
                    stderr: message.1.into(),
                    timed_out: false,
                    truncated: false,
                    quota_exceeded: false,
                });
            }
            other => other?,
        };
        outcome(process.wait_async(|| self.over_quota()).await?, out, err)
    }
}
fn outcome(exit: super::process::Exit, stdout: Capture, stderr: Capture) -> Result<Outcome> {
    let super::process::Exit {
        status,
        timed_out,
        over_quota: quota_exceeded,
    } = exit;
    let (stdout, out_cut) = output(stdout)?;
    let (stderr, err_cut) = output(stderr)?;
    Ok(Outcome {
        exit_code: status.code(),
        #[cfg(unix)]
        signal: std::os::unix::process::ExitStatusExt::signal(&status),
        #[cfg(windows)]
        signal: None,
        stdout,
        stderr,
        timed_out,
        truncated: out_cut || err_cut,
        quota_exceeded,
    })
}
