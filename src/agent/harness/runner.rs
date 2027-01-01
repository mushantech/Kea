//! The compiler and the resulting program run in different offline sandboxes.
//! Never run a candidate in the account process, reuse an evaluation workspace,
//! pass labels on stdin, or mount user projects, Git history or credentials.
use super::{Fields, Workspace};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    time::Duration,
};

pub(super) type Trial<T> = Result<T, String>;
pub(super) struct Program(Vec<u8>);

// macOS may spend several seconds checking a newly created executable
// before main. Every evaluation still gets its own fresh offline process.
const RUN_SECONDS: u64 = if cfg!(target_os = "macos") { 8 } else { 3 };

fn execute(ws: &Workspace, script: &str, seconds: u64) -> Trial<String> {
    let run = ws
        .bash(script, Duration::from_secs(seconds))
        .map_err(|_| "Sandbox unavailable. Retry.")?;
    if !run.success() || run.truncated {
        let details = run.stderr.chars().take(1536).collect::<String>();
        return Err(format!(
            "Isolated Rust command failed (exit {:?}, timeout {}, quota {}, truncated {}). {details}",
            run.exit_code, run.timed_out, run.quota_exceeded, run.truncated
        ));
    }
    Ok(run.stdout)
}
fn fresh() -> Trial<Workspace> {
    Workspace::new(None).map_err(|_| "Unable to prepare the isolated method workspace.".into())
}
impl Program {
    pub fn build(files: &Fields, optimizer: bool) -> Trial<Self> {
        let ws = fresh()?;
        for (name, source) in files {
            if optimizer != (name == "improve.rs") {
                continue;
            }
            ws.seed(name, source)
                .map_err(|_| "Invalid Rust module name.")?;
        }
        let entry = if optimizer { "improve.rs" } else { "main.rs" };
        // The entry is a host constant. Keep linker intermediates and the
        // executable in scratch, separate from the source snapshot.
        execute(
            &ws,
            &format!(
                "rustc --edition=2021 -F unsafe-code -C strip=symbols -C debuginfo=0 -C codegen-units=1 {entry} -o \"$KEA_SCRATCH/runner\""
            ),
            15,
        )?;
        let bin = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(ws.scratch.join("runner"))
            .map_err(|_| "No Rust executable was produced.")?;
        let info = bin.metadata().map_err(|_| "Unreadable Rust executable.")?;
        if !info.is_file() || info.nlink() != 1 || info.len() > 4 * 1024 * 1024 {
            return Err("Rust executable too large or invalid.".into());
        }
        let mut bytes = Vec::new();
        bin.take(info.len())
            .read_to_end(&mut bytes)
            .map_err(|_| "Rust executable incomplete.")?;
        Ok(Self(bytes))
    }
    fn worker(&self) -> Trial<Workspace> {
        let ws = fresh()?;
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o500)
            .open(ws.tools.join("kea-method"))
            .and_then(|mut f| f.write_all(&self.0))
            .map_err(|_| "Cannot install isolated method.")?;
        Ok(ws)
    }
    pub fn propose(&self, files: &Fields, misses: &str) -> Trial<Fields> {
        let ws = self.worker()?;
        for (name, text) in files {
            ws.seed(name, text)
                .map_err(|_| "Cannot prepare generation.")?
        }
        ws.seed("feedback.tsv", misses)
            .map_err(|_| "Cannot prepare feedback.")?;
        execute(&ws, "kea-method </dev/null", RUN_SECONDS)?;
        super::sources(&ws.work)
    }
    pub fn invoke(&self, request: &str) -> Trial<String> {
        let ws = self.worker()?;
        ws.seed("input.txt", request)
            .map_err(|_| "Cannot prepare input.")?;
        let reply = execute(&ws, "kea-method < input.txt", RUN_SECONDS)?;
        if reply.len() > 4096 || reply.contains('\0') {
            return Err("Keep the method output under 4096 bytes.".into());
        }
        Ok(reply.trim().to_string())
    }
}
