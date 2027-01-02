//! Host-only storage. No config, session lock or Git object is placed inside the project.
use crate::error::{BUSY, INVALID, Result, STORAGE};
#[cfg_attr(unix, path = "storage/unix.rs")]
#[cfg_attr(windows, path = "storage/windows.rs")]
mod platform;
#[cfg(windows)]
pub(crate) use platform::pin_directory;
pub(crate) use platform::{open_plain, open_relative, private_dir};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub(crate) type Fields = BTreeMap<String, String>;
pub(crate) fn ensure(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(INVALID) }
}
pub(crate) fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub(crate) fn new_id() -> Result<String> {
    let mut data = [0u8; 16];
    getrandom::fill(&mut data).map_err(|_| STORAGE)?;
    let bytes = u128::from_le_bytes(data);
    Ok(format!("{bytes:032x}"))
}
pub(crate) fn valid_name(name: &str) -> bool {
    #[cfg(windows)]
    if !platform::safe_name(name) {
        return false;
    }
    (1..=80).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
pub(crate) fn read(path: &Path, limit: u64) -> Result<Zeroizing<Vec<u8>>> {
    let file = platform::open_private(path, limit)?;
    let mut data = Zeroizing::new(Vec::new());
    file.take(limit + 1).read_to_end(&mut data)?;
    ensure(data.len() as u64 <= limit)?;
    Ok(data)
}
pub(crate) fn save(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or(STORAGE)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|_| STORAGE)?;
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}
/// An explicit unlock releases the lease even while a concurrent fork is
/// still closing its inherited copy of the descriptor before exec.
pub(crate) struct Lock(File);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
#[cfg(test)]
#[test]
fn releasing_a_lock_is_independent_of_inherited_descriptors() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let first = lock(tmp.path())?;
    let _inherited = first.0.try_clone()?;
    assert_eq!(lock(tmp.path()).err(), Some(BUSY));
    drop(first);
    let _next = lock(tmp.path())?;
    Ok(())
}

pub(crate) fn lock(dir: &Path) -> Result<Lock> {
    let f = platform::open_lock(dir)?;
    f.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => BUSY,
        std::fs::TryLockError::Error(_) => STORAGE,
    })?;
    Ok(Lock(f))
}
#[derive(Clone)]
pub struct Profile {
    pub(crate) root: PathBuf,
}
// Existing journal paths are canonical and must not be moved on upgrade.
pub(crate) fn default_directory() -> Option<PathBuf> {
    let base = std::env::home_dir()?.join(".local/share");
    let current = base.join("kea");
    let legacy = base.join("fde-agent");
    Some(if !current.exists() && legacy.is_dir() {
        legacy
    } else {
        current
    })
}
impl Profile {
    pub fn open() -> Result<Self> {
        let path = match std::env::var_os("KEA_HOME").or_else(|| std::env::var_os("FDE_AGENT_HOME"))
        {
            Some(p) => PathBuf::from(p),
            None => default_directory().ok_or(STORAGE)?,
        };
        Self::at(&path)
    }
    pub fn at(path: &Path) -> Result<Self> {
        ensure(path.is_absolute())?;
        #[cfg(windows)]
        platform::profile(path)?;
        Ok(Self {
            root: private_dir(path)?,
        })
    }
    pub fn path(&self) -> &Path {
        &self.root
    }
    pub(crate) fn session(&self, name: &str) -> Result<PathBuf> {
        ensure(valid_name(name))?;
        private_dir(&private_dir(&self.root.join("sessions"))?.join(name))
    }
    pub fn sessions(&self) -> Result<Vec<String>> {
        let mut list = vec![];
        for entry in fs::read_dir(private_dir(&self.root.join("sessions"))?)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if valid_name(&name) && entry.file_type()?.is_dir() {
                list.push(name)
            }
        }
        list.sort();
        Ok(list)
    }
}
