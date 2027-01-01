//! Only migrate known, unmodified 0.2 and 0.3 sources. A customized
//! workspace can use the bridge separately or run with --builtin.
use super::{FILES, builtin, open_asset};
use crate::{error::Result, storage};
use std::{io::Read, path::Path};

/// Whole-file SHA-256 values from the released bundles. New files have no
/// previous version. Keep this list independent of the personal Git repo.
fn previous(name: &str) -> &'static [&'static str] {
    match name {
        "API.md" => &[
            "46bbd90d2d115287e8123edf885bd6a7b62e037bf684fae7102ee3cd6129de10",
            "472965a542f46b4171469e15e72e282385289b3abab026116cb7f4e61cba6bb5",
        ],
        "bridge.js" => &[
            "fa8d616491be9e73f57d7153aeabd3b2dfcf2b166e2e7d5bcef5021d8281fccf",
            "a465bc54c387d916febec7b2fde34ec277c879b575e4e840d2d7d68b76266f7c",
        ],
        "index.html" => &[
            "3f53f73e5c02be6b6526830d6a6edcad58e65d33b45c5f80ce25a4a34dca4357",
            "e7797855ab8475d34d72583231da97c2f1cb532beed1e5d8440f8b8938db49b5",
        ],
        "chat.js" => &[
            "20b22a5e7183798ad58dd23d236342291abe7c1fdf6de9987f9d46234f9a4e5c",
            "be3a9b29460dc67e1a8f100f2731124ed74ca03d4fc6c754bd7fd4ef77a4b1d4",
        ],
        "format.js" => &["e1499908ff9c5b8927a0c9cb384bb1e6d6eca7ca2bdf44941b00608e6e67a423"],
        "style.css" => &["4c6c544dd530039161ca66edbf3fd996a59b5f5f7e57e8a9e3ff6a5c09169d14"],
        "turns.js" => &["22cc4b4507bef1f199e4b60361a53a060733508bc2f155aeecc70769a169e5de"],
        "turns.css" => &["cb2cea2bbd6d28cc02a7b99bd8681063569152ed3d7ecfe29a8613a11e469ae5"],
        _ => &[],
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Current,
    Legacy,
    Missing,
    Personal,
}

fn source(root: &Path, name: &str, body: &str) -> Source {
    let Ok(input) = open_asset(root, name) else {
        return match root.join(name).symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Source::Missing,
            _ => Source::Personal,
        };
    };
    // All previous sources were under 16 KiB. Never hash a truncated prefix.
    let max = body.len().max(16 * 1024);
    let mut bytes = Vec::new();
    if input.take(max as u64 + 1).read_to_end(&mut bytes).is_err() || bytes.len() > max {
        return Source::Personal;
    }
    if bytes == body.as_bytes() {
        Source::Current
    } else if previous(name).contains(&storage::hash(&bytes).as_str()) {
        Source::Legacy
    } else {
        Source::Personal
    }
}

pub(super) fn migrate(root: &Path) -> Result<()> {
    for name in ["API.md", "bridge.js"] {
        let body = builtin(name)?;
        if source(root, name, body) == Source::Legacy {
            storage::save(&root.join(name), body.as_bytes())?;
        }
    }
    let index = builtin("index.html")?;
    if source(root, "index.html", index) != Source::Legacy {
        return Ok(());
    }
    if upgrade_layout(root)? && source(root, "index.html", index) == Source::Legacy {
        // Commit the entry point last. Interrupted upgrades can resume.
        storage::save(&root.join("index.html"), index.as_bytes())?;
    }
    Ok(())
}

fn upgrade_layout(root: &Path) -> Result<bool> {
    let mut changes = vec![];
    for &(name, body) in FILES {
        if matches!(name, "index.html" | "API.md" | "kea.svg" | "kea-coral.svg") {
            continue;
        }
        let state = source(root, name, body);
        match state {
            Source::Current => continue,
            Source::Legacy => (),
            Source::Missing if previous(name).is_empty() || name.starts_with("turns.") => (),
            _ => return Ok(false),
        }
        changes.push((name, body, state));
    }
    // Check the full set for conflicts before touching any layout source.
    for (name, body, state) in changes {
        if source(root, name, body) != state {
            return Ok(false);
        }
        storage::save(&root.join(name), body.as_bytes())?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_preflight_preserves_custom_files_and_resumes_partial_installs() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        for name in [
            "bridge.js",
            "style.css",
            "format.js",
            "chat.js",
            "metrics.js",
        ] {
            storage::save(&root.join(name), builtin(name)?.as_bytes())?;
        }
        let conflict = root.join("project-files.css");
        storage::save(&conflict, b"personal")?;
        assert!(!upgrade_layout(&root)?);
        assert_eq!(std::fs::read(&conflict)?, b"personal");
        assert!(!root.join("turns.js").exists());
        std::fs::remove_file(&conflict)?;
        std::os::unix::fs::symlink("unavailable", &conflict)?;
        assert!(!upgrade_layout(&root)?);
        assert!(conflict.is_symlink());
        std::fs::remove_file(&conflict)?;
        assert!(upgrade_layout(&root)?);
        assert!(upgrade_layout(&root)?);
        assert_eq!(
            std::fs::read_to_string(conflict)?,
            builtin("project-files.css")?
        );
        Ok(())
    }
}
