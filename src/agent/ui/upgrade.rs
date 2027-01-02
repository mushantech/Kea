//! Only migrate exact, unmodified files from released bundles. A customized
//! workspace can use the bridge separately or run with --builtin.
use super::{FILES, builtin, open_asset};
use crate::{error::Result, storage};
use std::{io::Read, path::Path};

/// Whole-file SHA-256 values from the released bundles. New files have no
/// previous version. Keep this list independent of the personal Git repo.
fn previous(name: &str) -> &'static [&'static str] {
    match name {
        "API.md" => &[
            "d69e986dc113a805552ebf54185537bc65440bcc52f504d2c284f7bc9d70c831",
            "ac9b2ffe5a651a9266130dab632365956e1304bbe90783c2c37c3a6bb13945cb",
            "8332ad7652027e927c845122a69a235eb07d608eac49d9b74c204b6c6fbd0564",
            "eea004e857a503d1040c93a217df843c06b26f761ef8ae58b937f0ac5f20811e",
            "46bbd90d2d115287e8123edf885bd6a7b62e037bf684fae7102ee3cd6129de10",
            "472965a542f46b4171469e15e72e282385289b3abab026116cb7f4e61cba6bb5",
            "89c22919cfac322ed6ccfc4a8926a8dd6ec937e3361e4ce28193c38e8e7ff780",
        ],
        "bridge.js" => &[
            "4953f79eaa2be5c5fbf7cad8610f87c8892de50f9f86f73bf1b62021467ccfbc",
            "2de8c60bcd1d87afdc82aa3d744e29f10f2da6663fef1f640362784e88c9194f",
            "fa8d616491be9e73f57d7153aeabd3b2dfcf2b166e2e7d5bcef5021d8281fccf",
            "a465bc54c387d916febec7b2fde34ec277c879b575e4e840d2d7d68b76266f7c",
        ],
        "chat.js" => &[
            "11c2f58e51532ca1ed707e1162d12cf686e79d20dd88ebf7bf72edeb04c7daba",
            "193cef8ada13230c30143fa04d593214685b997de1560c8aa3f5c1d9c3be1634",
            "00c157d34e744971544cff5387aca236dd6a0c22c039611ecdc831eaae5cf714",
            "598c2aa3bec0c130dc63165f8a815d150308157eaa082a863bf85519bc481e30",
            "20b22a5e7183798ad58dd23d236342291abe7c1fdf6de9987f9d46234f9a4e5c",
            "be3a9b29460dc67e1a8f100f2731124ed74ca03d4fc6c754bd7fd4ef77a4b1d4",
        ],
        "format.js" => &[
            "d995c6e7dc3497b31f09331b2e9f2bc7260bf0748132f83b94f249bb874d3c49",
            "e1499908ff9c5b8927a0c9cb384bb1e6d6eca7ca2bdf44941b00608e6e67a423",
        ],
        "index.html" => &[
            "e546ff195610fe8420c8461ccf74c3705bb6dfbc20223ddcb0f6963f860bd399",
            "ae438295d421f78fb8c0bc76c83c92e5cb13e56ad8c7ac584631ece9410f3eb5",
            "7ecfa8ccbfc26b4cf51140ff0aa2a7ca70d632bcc09d6d4d28e86237ba593b2d",
            "3f53f73e5c02be6b6526830d6a6edcad58e65d33b45c5f80ce25a4a34dca4357",
            "e7797855ab8475d34d72583231da97c2f1cb532beed1e5d8440f8b8938db49b5",
            "604ac377738982b384549c700acd39f2696938e0d0149f3a8a39c3e7adeb0a2b",
        ],
        "inspector.js" => &[
            "3de5c7cc963c351f7ac8bf02407405ce7a48b75d3e48e01bb2a141a48a9dc3fa",
            "642a650c0e6076cbbb0696c45c9c6b5097b263ecd452f2b4b58479601ebbee13",
            "d2738243b861de6c7deb2f12cee2ce1d8b03c448bab0c574f79702469923a00f",
        ],
        "metrics.js" => &[
            "f7f517fafac1e257fa08b5d0597c32c66c558004bdc0131458012d93c74eaa1c",
            "8a13a9d971774b55774da205dce70d18bbc5c16f5ded366a7fa694ed62beafc7",
            "d8d1cf27f677870c6ed12d18d30d20ae392dc95759f9888fc0206855bec528ca",
            "565faae3e53023e864715cd45c1995fb615cf00437582b4684a4a12f68c49f3f",
        ],
        "sidebar.css" => &[
            "fc0fd0f39dea7808fd634db18a7bdfb592646c770b0fa26c601f081307fde497",
            "07776b5b87b50855884edf680e92c80ee1f2ba5fc81ce936a4e82ffacf2ecfed",
        ],
        "sidebar.js" => &[
            "519c4f778523d958a3c417afc4a099cd340158f2c82bbaa16e9e4c9880625ad9",
            "7c4927dc9de84c57eb12f24dde59ab6c0a328e5971d974b9612eddac564d9599",
        ],
        "style.css" => &[
            "f68395725c1102cb8de104cc884abe1f7d349fdf59c706ecf12786be6b365da4",
            "2181aaeaae5670f56e91e303ab17fda51926d9bea3ec55da60746080d873df8c",
            "41d498c97b61f4205d62601eaab46cd12c07640df93607cbd1acd21a7dcb1f31",
            "4c6c544dd530039161ca66edbf3fd996a59b5f5f7e57e8a9e3ff6a5c09169d14",
            "c4c191325dd87fe9aa54ac6fd381dc88fc853542f0261fecddbae2d1900dfdb5",
        ],
        "turns.css" => &[
            "cb2cea2bbd6d28cc02a7b99bd8681063569152ed3d7ecfe29a8613a11e469ae5",
            "10085a1e9d72b37c7a114a501cf6507395aa71727bbba88ab5215993dbc92cdb",
        ],
        "turns.js" => &[
            "22cc4b4507bef1f199e4b60361a53a060733508bc2f155aeecc70769a169e5de",
            "ff1ba7f62a3cebad59eb6b96e27fe2e3d4e213696c5548f319fd33853a475524",
        ],
        "workflow.js" => &[
            "d904e9cb612f77ea5bcad7b3a9b087574d94cacc70168a49571a3a1dbedfbf10",
            "fdf6f604a33312fd355906ae031993cdfc74d218cde31cac6e5912eec979f18a",
            "3607695ea321d9cb3a5b4ca2c1f428a1b29705879de10556f73b992725e79b4a",
        ],
        "workspace.css" => &[
            "5bb6f225a4c6a0dc2308d967e9cb1d9b39bd7da9df8c267a320498a0cabe8e26",
            "50efc098b9a3c9eec784f379108182e748dc71b03d32583170291f6b453a0df7",
            "803b16985a05a088ec408f9632d907d53adbe30e78282744bbe796a5284cf9ff",
        ],
        "workspace.js" => &[
            "ea0c8d954bc542f264b1729215ab01225e9d27fa7787a19cc92b19155e43de91",
            "44f60d0c3dcde849966417bafc8b2a2e89dc92211cc1176757c81460a0298c66",
            "86006f64149efe23318d3d17727736f2d32af11a8a23e1cde92cfe3629cca27b",
        ],
        "editors.css" => &[
            "6c3f1d5f06387f7420ec7c81e735429db3fc0f68a9653a9f5e78e449afa61f00",
            "2772cb37b799160708aad9728a85179b81969691a5b45ebaf7438e3eba8371e5",
        ],
        "project-files.css" => {
            &["34edffd407293c066270c06c92966cb070b4e85949300e640574aa00b1b10135"]
        }
        "project-files.js" => &["254350f47503265a67eb4f1df1681bc11f167c58e2234626561b839d81488ef9"],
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
    // Previously replaced files fit this bound. Never hash a truncated prefix.
    let max = body.len().max(64 * 1024);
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
        // Only these dependencies shipped with the original 0.2 layout.
        let base = matches!(name, "bridge.js" | "chat.js" | "format.js" | "style.css");
        match state {
            Source::Current => continue,
            Source::Legacy => (),
            Source::Missing if !base => (),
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
        let conflict = root.join("editors.css");
        storage::save(&conflict, b"personal")?;
        assert!(!upgrade_layout(&root)?);
        assert_eq!(std::fs::read(&conflict)?, b"personal");
        assert!(!root.join("fork.js").exists());
        std::fs::remove_file(&conflict)?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("unavailable", &conflict)?;
            assert!(!upgrade_layout(&root)?);
            assert!(conflict.is_symlink());
            std::fs::remove_file(&conflict)?;
        }
        assert!(upgrade_layout(&root)?);
        assert!(upgrade_layout(&root)?);
        assert_eq!(std::fs::read_to_string(conflict)?, builtin("editors.css")?);
        Ok(())
    }
}
