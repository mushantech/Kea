//! NTFS permits junctions, alternate data streams and hard links in addition
//! to symlinks. Hold each checked parent without FILE_SHARE_DELETE until the
//! final handle is open, and inspect that handle rather than a path snapshot.
use super::{INVALID, Result, STORAGE, ensure};
use std::{
    fs::{self, File, OpenOptions},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf, Prefix},
    process::Stdio,
};
use winapi_util::file;

const REPARSE_ATTRIBUTE: u32 = 0x400;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const SHARE_READ_WRITE: u32 = 3;
const READ_ATTRIBUTES: u32 = 0x80;

// Use a per-user inheritable DACL from the first creation. Refuse an existing
// shared state directory rather than changing the permissions of a user's path.
pub(super) fn profile(path: &Path) -> Result<()> {
    let mut cmd = crate::runtime::powershell()?;
    cmd.env("KEA_STATE_DIR", crate::runtime::drive_path(path)?)
        .arg(include_str!("profile.ps1"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if !cmd.status()?.success() {
        return Err(STORAGE);
    }
    Ok(())
}

pub(super) fn safe_name(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.contains(['\\', '/', ':', '<', '>', '"', '|', '?', '*'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        base.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

pub(crate) fn private_dir(path: &Path) -> Result<PathBuf> {
    fs::create_dir_all(path)?;
    let _parents = pin_directory(path)?;
    Ok(path.canonicalize()?)
}

fn directory(path: &Path) -> Result<File> {
    let handle = OpenOptions::new()
        .access_mode(READ_ATTRIBUTES)
        .share_mode(SHARE_READ_WRITE)
        .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS)
        .open(path)?;
    let meta = handle.metadata()?;
    ensure(meta.is_dir() && meta.file_attributes() & REPARSE_ATTRIBUTE == 0)?;
    Ok(handle)
}

pub(crate) fn pin_directory(root: &Path) -> Result<Vec<File>> {
    let mut parts = root.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Err(INVALID);
    };
    ensure(
        matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
            && parts.next() == Some(Component::RootDir),
    )?;
    let mut path = PathBuf::from(prefix.as_os_str());
    path.push(r"\");
    let mut handles = Vec::new();
    for part in parts {
        let Component::Normal(part) = part else {
            return Err(INVALID);
        };
        ensure(part.to_str().is_some_and(safe_name))?;
        path.push(part);
        handles.push(directory(&path)?);
    }
    Ok(handles)
}

fn plain(handle: File, limit: u64) -> Result<File> {
    let meta = handle.metadata()?;
    ensure(
        meta.is_file()
            && meta.len() <= limit
            && meta.file_attributes() & REPARSE_ATTRIBUTE == 0
            && file::typ(&handle)?.is_disk()
            && file::information(&handle)?.number_of_links() == 1,
    )?;
    Ok(handle)
}

pub(crate) fn open_plain(path: &Path, limit: u64) -> Result<File> {
    ensure(
        path.file_name()
            .and_then(|p| p.to_str())
            .is_some_and(safe_name),
    )?;
    let _parents = pin_directory(path.parent().ok_or(INVALID)?)?;
    plain(
        OpenOptions::new()
            .read(true)
            .custom_flags(OPEN_REPARSE_POINT)
            .open(path)?,
        limit,
    )
}

pub(super) fn open_private(path: &Path, limit: u64) -> Result<File> {
    open_plain(path, limit).map_err(|_| STORAGE)
}

pub(crate) fn open_relative(root: &Path, name: &str) -> Result<File> {
    let mut path = root.to_path_buf();
    for part in name.split('/') {
        ensure(!part.starts_with('.') && safe_name(part))?;
        path.push(part);
    }
    open_plain(&path, u64::MAX)
}

pub(super) fn open_lock(dir: &Path) -> Result<File> {
    let _parents = pin_directory(dir)?;
    plain(
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(OPEN_REPARSE_POINT)
            .share_mode(SHARE_READ_WRITE)
            .open(dir.join("lock"))?,
        u64::MAX,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reserved_names_streams_and_aliases_are_rejected() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        fs::write(tmp.path().join("photo.svg"), "data")?;
        for bad in [
            r"foo\photo.svg",
            "../photo.svg",
            "photo.svg:secret",
            "photo.svg.",
            "photo.svg ",
            "CON",
            "aux .csv",
            "LPT2.png",
            "com²",
            "C:/photo.svg",
            "//host/file",
        ] {
            assert!(open_relative(tmp.path(), bad).is_err(), "{bad}");
        }
        assert!(open_relative(tmp.path(), "photo.svg").is_ok());
        Ok(())
    }
}
