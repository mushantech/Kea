//! Descriptor-based Unix file access. Refuse links and public state files.
use super::{INVALID, Result, STORAGE, ensure};
use rustix::process::getuid;
use std::{
    fs::{self, File, OpenOptions},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

pub(crate) fn private_dir(path: &Path) -> Result<PathBuf> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    let info = path.symlink_metadata()?;
    if !info.is_dir() || info.uid() != getuid().as_raw() || info.mode() & 0o077 != 0 {
        return Err(STORAGE);
    }
    Ok(path.canonicalize()?)
}
/// Walk a canonical root and its relative path using directory descriptors.
/// A replaced directory, symlink, device or hard link is never served by name.
pub(crate) fn open_relative(root: &Path, name: &str) -> Result<File> {
    use rustix::fs::{self as fd, Mode, OFlags};
    use std::path::Component;
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let directory = flags | OFlags::DIRECTORY;
    ensure(root.is_absolute() && !name.contains('\\') && !name.chars().any(char::is_control))?;
    let mut handle = fd::open("/", directory, Mode::empty()).map_err(|_| INVALID)?;
    for part in root.components().skip(1) {
        let Component::Normal(part) = part else {
            return Err(INVALID);
        };
        handle = fd::openat(&handle, part, directory, Mode::empty()).map_err(|_| INVALID)?;
    }
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        ensure(!part.is_empty() && !part.starts_with('.'))?;
        let mode = if parts.peek().is_some() {
            directory
        } else {
            flags
        };
        handle = fd::openat(&handle, part, mode, Mode::empty()).map_err(|_| INVALID)?;
    }
    let file = File::from(handle);
    let meta = file.metadata()?;
    ensure(meta.is_file() && meta.nlink() == 1)?;
    Ok(file)
}

pub(super) fn open_private(path: &Path, limit: u64) -> Result<File> {
    let file = open_plain(path, limit)?;
    let meta = file.metadata()?;
    if meta.uid() != getuid().as_raw() || meta.mode() & 0o077 != 0 {
        return Err(STORAGE);
    }
    Ok(file)
}

pub(crate) fn open_plain(path: &Path, limit: u64) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > limit {
        return Err(STORAGE);
    }
    Ok(file)
}

pub(super) fn open_lock(dir: &Path) -> Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join("lock"))?;
    let info = f.metadata()?;
    ensure(
        info.is_file()
            && info.nlink() == 1
            && info.uid() == getuid().as_raw()
            && info.mode() & 0o077 == 0,
    )?;
    Ok(f)
}
