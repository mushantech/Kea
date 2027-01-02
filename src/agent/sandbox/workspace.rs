//! Temporary state and tools stay separate from the selected project.
use crate::error::{INVALID, Problem, Result};
use reqwest::StatusCode;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::{
    fs::{self, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

pub(in crate::agent) const FILES: Problem = Problem(
    StatusCode::BAD_REQUEST,
    "Use a small directory of plain files without links. Remove build outputs and retry.",
);
const MAX_FILES: usize = 256;
const MAX_BYTES: u64 = 8 * 1024 * 1024;
/// Per-project binaries take precedence over the user's shared tools.
/// Host and sandbox roots are disjoint even for the same project.
pub(in crate::agent) struct ToolPaths {
    pub project: PathBuf,
    pub global: PathBuf,
}
impl ToolPaths {
    pub fn open(profile: &crate::Profile, project: &Path, host: bool) -> Result<Self> {
        use crate::storage::{hash, private_dir};
        let root = private_dir(&profile.path().join("tools"))?;
        let root = private_dir(&root.join(if host { "host" } else { "sandbox" }))?;
        let global = private_dir(&root.join("global"))?;
        let projects = private_dir(&root.join("projects"))?;
        let project = private_dir(&projects.join(hash(project.as_os_str().as_encoded_bytes())))?;
        for path in [&global, &project] {
            private_dir(&path.join("bin"))?;
        }
        Ok(Self { project, global })
    }
}
pub(crate) struct Workspace {
    _root: TempDir,
    pub(in crate::agent) work: PathBuf,
    pub(in crate::agent) scratch: PathBuf,
    pub(in crate::agent) tools: PathBuf,
    pub(in crate::agent) context: PathBuf,
    pub(in crate::agent) harness: PathBuf,
    pub(in crate::agent) ui: Option<PathBuf>,
    pub(in crate::agent) extensions: Option<ToolPaths>,
    pub(in crate::agent) full_access: bool,
    pub(in crate::agent) persistent: bool,
    pub(in crate::agent) node: Option<PathBuf>,
    pub(in crate::agent) web: Option<super::web::Gateway>,
}

// The operator provides a read-only sysroot. Never expose a home directory,
// Cargo credentials, rustup configuration or an account-selected executable.
#[cfg(unix)]
pub(in crate::agent) fn rust_runtime() -> Option<PathBuf> {
    let root = crate::runtime::rust()?;
    let dir = root.canonicalize().ok()?;
    if !root.is_absolute() || !dir.join("bin/rustc").is_file() || !dir.join("lib/rustlib").is_dir()
    {
        return None;
    }
    Some(dir)
}

impl Workspace {
    pub fn new(node: Option<&Path>) -> Result<Self> {
        #[cfg(target_os = "linux")]
        let parent = super::linux::tasks()?;
        #[cfg(target_os = "macos")]
        let parent = "/tmp";
        #[cfg(windows)]
        let parent = std::env::temp_dir();
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        builder.permissions(fs::Permissions::from_mode(0o700));
        let root = builder.prefix("kea-run-").tempdir_in(parent)?;
        let canonical = root.path().canonicalize()?;
        let work = canonical.join("work");
        let tools = canonical.join("tools");
        fs::create_dir(&work)?;
        fs::create_dir(canonical.join("scratch"))?;
        fs::create_dir(&tools)?;
        // Setting the process title in npm invokes a macOS system service
        // outside the sandbox. Keep its cosmetic change local to Node.
        #[cfg(target_os = "macos")]
        fs::write(
            tools.join("node-runtime.cjs"),
            "delete process.title; process.title = 'node'\n",
        )?;
        let node = node.map(Path::canonicalize).transpose()?;
        if let Some(p) = &node
            && (!p.is_file()
                || p.file_name()
                    .is_none_or(|n| n != if cfg!(windows) { "node.exe" } else { "node" }))
        {
            return Err(INVALID);
        }
        Ok(Self {
            _root: root,
            work,
            scratch: canonical.join("scratch"),
            tools,
            context: canonical.join("context"),
            harness: canonical.join("harness"),
            persistent: false,
            ui: None,
            extensions: None,
            full_access: false,
            web: None,
            node,
        })
    }

    #[cfg(test)]
    pub fn read(&self, name: &str, bound: u64) -> Result<String> {
        if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\', ':']) {
            return Err(FILES);
        }
        read_text(&self.work.join(name), bound)
    }

    pub fn seed(&self, name: &str, text: &str) -> Result<()> {
        use std::io::Write;
        if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\', ':']) {
            return Err(FILES);
        }
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        options.mode(0o600);
        options
            .write(true)
            .create_new(true)
            .open(self.work.join(name))?
            .write_all(text.as_bytes())?;
        Ok(())
    }
}

pub(in crate::agent) fn read_text(path: &Path, bound: u64) -> Result<String> {
    let file = crate::storage::open_plain(path, bound).map_err(|_| FILES)?;
    let mut text = String::new();
    file.take(bound + 1)
        .read_to_string(&mut text)
        .map_err(|_| FILES)?;
    if text.len() as u64 > bound || text.contains('\0') {
        return Err(FILES);
    }
    Ok(text)
}

pub(in crate::agent) fn within_quota(dir: &Path) -> bool {
    scan(dir, None, false).is_ok()
}

// Walk with directory descriptors, even while the sandbox is active. A racing
// rename or symlink must never cause a host path to be opened for the agent.
pub(in crate::agent) fn scan(
    dir: &Path,
    mut contents: Option<&mut std::collections::BTreeMap<String, String>>,
    text_only: bool,
) -> Result<()> {
    #[cfg(unix)]
    use rustix::fs::{self as fd, Dir, Mode, OFlags};
    #[cfg(unix)]
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    #[cfg(windows)]
    let root = dir.to_path_buf();
    #[cfg(unix)]
    let root = fd::open(dir, flags | OFlags::DIRECTORY, Mode::empty()).map_err(|_| FILES)?;
    let scratch = dir.file_name().is_some_and(|p| p == "scratch") && contents.is_none();
    let mut pending = vec![(String::new(), root, scratch)];
    let (mut dependencies, mut dependency_bytes) = (0, 0);
    let (mut count, mut bytes) = (0, 0);
    let max_bytes = if dir.file_name().is_some_and(|p| p == "context") {
        crate::agent::context::HARD as u64 + super::shell::MAX_SCRIPT as u64
    } else {
        MAX_BYTES
    };
    while let Some((prefix, dir, dependency)) = pending.pop() {
        #[cfg(unix)]
        let entries = Dir::read_from(&dir).map_err(|_| FILES)?;
        #[cfg(windows)]
        let _pins = crate::storage::pin_directory(&dir).map_err(|_| FILES)?;
        #[cfg(windows)]
        let entries = fs::read_dir(&dir).map_err(|_| FILES)?;
        for item in entries {
            let entry = item.map_err(|_| FILES)?;
            let file_name = entry.file_name();
            #[cfg(unix)]
            let part = file_name.to_str().map_err(|_| FILES)?;
            #[cfg(windows)]
            let part = file_name.to_str().ok_or(FILES)?;
            if matches!(part, "." | "..") {
                continue;
            }
            // Dependencies and repository internals stay in the sandbox. Count
            // them separately, but never serialize them or resolve their links.
            let transient =
                dependency || part.eq_ignore_ascii_case(".git") || part == "node_modules";
            if transient && contents.is_some() {
                continue;
            }
            if transient {
                dependencies += 1;
                if dependencies > 60000 {
                    return Err(FILES);
                }
            } else {
                count += 1;
                if count > MAX_FILES {
                    return Err(FILES);
                }
            }
            let name = format!("{prefix}{part}");
            #[cfg(windows)]
            let file = {
                use std::os::windows::fs::MetadataExt;
                let path = entry.path();
                let info = match path.symlink_metadata() {
                    Ok(info) => info,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound && contents.is_none() => {
                        continue;
                    }
                    Err(_) => return Err(FILES),
                };
                if info.file_attributes() & 0x400 != 0 {
                    if transient {
                        continue;
                    }
                    return Err(FILES);
                }
                if info.is_dir() {
                    pending.push((format!("{name}/"), path, transient));
                    continue;
                }
                crate::storage::open_plain(&path, u64::MAX).map_err(|_| FILES)?
            };
            #[cfg(unix)]
            let handle = match fd::openat(&dir, entry.file_name(), flags, Mode::empty()) {
                Ok(h) => h,
                Err(rustix::io::Errno::NOENT) if contents.is_none() => continue,
                Err(rustix::io::Errno::LOOP) if transient => continue,
                Err(_) => return Err(FILES),
            };
            #[cfg(unix)]
            let file = fs::File::from(handle);
            let info = file.metadata()?;
            #[cfg(unix)]
            if info.is_dir() {
                pending.push((format!("{name}/"), file.into(), transient));
                continue;
            }
            if transient && info.is_file() {
                dependency_bytes += info.len();
                if dependency_bytes > 128 * 1024 * 1024 {
                    return Err(FILES);
                }
                continue;
            }
            // A compiler may unlink a temporary file between openat and
            // fstat. Only a live quota walk may ignore this vanished entry.
            #[cfg(unix)]
            if contents.is_none() && info.nlink() == 0 {
                continue;
            }
            #[cfg(unix)]
            if !info.is_file() || info.nlink() != 1 {
                return Err(FILES);
            }
            bytes += info.len();
            if bytes > max_bytes {
                return Err(FILES);
            }
            if let Some(data) = contents.as_deref_mut() {
                let mut text = String::new();
                let read = file.take(1024 * 1024 + 1).read_to_string(&mut text);
                if text_only
                    && (read
                        .as_ref()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::InvalidData)
                        || text.len() as u64 != info.len()
                        || text.contains('\0'))
                {
                    continue;
                }
                if read.is_err() || text.len() as u64 != info.len() {
                    return Err(FILES);
                }
                data.insert(name, text);
            }
        }
    }
    Ok(())
}
