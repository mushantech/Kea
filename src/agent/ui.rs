//! Personal web sources. The sandbox gets only the working tree. The
//! privileged HTTP shell, provider settings and journals live elsewhere.
mod upgrade;
use crate::{
    Profile,
    error::{INVALID, Result},
    storage,
};
use git2::{Repository, RepositoryInitOptions, Signature};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const FILES: &[(&str, &str)] = &[
    ("index.html", include_str!("../ui/index.html")),
    ("style.css", include_str!("../ui/style.css")),
    ("kea.svg", include_str!("../ui/kea.svg")),
    ("kea-coral.svg", include_str!("../ui/kea-coral.svg")),
    ("chat.js", include_str!("../ui/chat.js")),
    ("format.js", include_str!("../ui/format.js")),
    ("bridge.js", include_str!("../ui/bridge.js")),
    ("fork.js", include_str!("../ui/fork.js")),
    ("editors.css", include_str!("../ui/editors.css")),
    ("turns.js", include_str!("../ui/turns.js")),
    ("turns.css", include_str!("../ui/turns.css")),
    ("theme.js", include_str!("../ui/theme.js")),
    ("metrics.js", include_str!("../ui/metrics.js")),
    ("workflow.js", include_str!("../ui/workflow.js")),
    ("marked.umd.js", include_str!("../ui/marked.umd.js")),
    ("marked.LICENSE.md", include_str!("../ui/marked.LICENSE.md")),
    ("sidebar.js", include_str!("../ui/sidebar.js")),
    ("sidebar.css", include_str!("../ui/sidebar.css")),
    ("inspector.js", include_str!("../ui/inspector.js")),
    ("inspector.css", include_str!("../ui/inspector.css")),
    ("workspace.js", include_str!("../ui/workspace.js")),
    ("workspace.css", include_str!("../ui/workspace.css")),
    ("project-files.js", include_str!("../ui/project-files.js")),
    ("project-files.css", include_str!("../ui/project-files.css")),
    ("API.md", include_str!("../ui/API.md")),
];

/// Stage only the built-in sources. Never open a repository that an agent
/// has already been able to modify from the host.
pub fn open(profile: &Profile) -> Result<PathBuf> {
    let path = profile.path().join("ui");
    if !path.try_exists()? {
        let mut staging = tempfile::Builder::new();
        #[cfg(unix)]
        staging.permissions(fs::Permissions::from_mode(0o700));
        let stage = staging.prefix(".ui-").tempdir_in(profile.path())?;
        {
            let repo = Repository::init_opts(
                stage.path(),
                RepositoryInitOptions::new()
                    .external_template(false)
                    .initial_head("main")?,
            )?;
            let mut index = repo.index()?;
            for &(name, body) in FILES {
                storage::save(&stage.path().join(name), body.as_bytes())?;
                index.add_path(Path::new(name))?;
            }
            index.write()?;
            let tree = repo.find_tree(index.write_tree()?)?;
            let sig = Signature::now("Kea", "local@localhost")?;
            repo.commit(
                Some("HEAD"),
                &sig,
                &sig,
                "Initialize personal chat interface",
                &tree,
                &[],
            )?;
        }
        if let Err(e) = fs::rename(stage.path(), &path)
            && !path.try_exists()?
        {
            return Err(e.into());
        }
    }
    let root = storage::private_dir(&path)?;
    upgrade::migrate(&root)?;
    Ok(root)
}

/// Unmodified personal sources can run from the immutable bundle.
pub fn is_builtin(root: &Path) -> bool {
    FILES.iter().all(|(name, body)| {
        let Ok(file) = open_asset(root, name) else {
            return false;
        };
        let mut bytes = Vec::with_capacity(body.len() + 1);
        file.take(body.len() as u64 + 1)
            .read_to_end(&mut bytes)
            .is_ok()
            && bytes == body.as_bytes()
    })
}

/// A local change detector, not a trust signal. Ignore version control and
/// dependency trees and never open or return the contents of personal files.
pub fn revision(root: &Path) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut dirs = vec![root.to_owned()];
    let mut stamps = Vec::new();
    while let Some(dir) = dirs.pop() {
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.as_encoded_bytes().starts_with(b".") || name == "node_modules" {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            #[cfg(windows)]
            if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0 {
                continue;
            }
            if meta.is_dir() {
                dirs.push(entry.path());
            } else if meta.is_file() && name != "API.md" {
                stamps.push((entry.path(), meta.len(), meta.modified().ok()));
            }
        }
    }
    stamps.sort_unstable();
    let mut hash = DefaultHasher::new();
    stamps.hash(&mut hash);
    format!("{:016x}", hash.finish())
}

pub fn builtin(name: &str) -> Result<&'static str> {
    FILES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, s)| *s)
        .ok_or(INVALID)
}

/// Read each component relative to an already open directory. A racing
/// symlink or hard link must never expose data from outside this tree.
pub fn open_asset(root: &Path, name: &str) -> Result<fs::File> {
    storage::ensure(!name.split('/').any(|p| p == "node_modules"))?;
    storage::open_relative(root, name)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_sources_persist_without_host_file_access() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let p = Profile::at(&tmp.path().join("profile"))?;
        let root = open(&p)?;
        let outside = p.path().join("config.json");
        fs::write(&outside, b"fixture")?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(p.path(), root.join("escape"))?;
        fs::hard_link(&outside, root.join("secret.js"))?;
        for name in [
            "../config.json",
            "escape/config.json",
            ".git/config",
            "secret.js",
            "/config.json",
        ] {
            assert!(open_asset(&root, name).is_err());
        }
        fs::write(root.join("index.html"), "Personal")?;
        assert_eq!(
            std::io::read_to_string(open_asset(&open(&p)?, "index.html")?)?,
            "Personal"
        );
        assert_ne!(builtin("index.html")?, "Personal");
        assert!(!is_builtin(&root));
        Ok(())
    }
}
