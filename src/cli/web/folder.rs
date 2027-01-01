//! Web file inputs deliberately omit filesystem paths. Use the desktop's
//! own chooser, launched only by the trusted local window.
use axum::http::StatusCode;
use kea::error::{Problem, Result};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
};

const UNAVAILABLE: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "Could not open the system folder picker. Use a desktop session or run kea web --workspace . in the project directory.",
);

#[cfg(target_os = "macos")]
const PICKERS: &[(&str, &[&str])] = &[(
    "/usr/bin/osascript",
    &[
        "-e",
        "try\nreturn POSIX path of (choose folder with prompt \"Open a folder in Kea\")\non error number -128\nreturn \"\"\nend try",
    ],
)];
#[cfg(not(target_os = "macos"))]
const PICKERS: &[(&str, &[&str])] = &[
    (
        "/usr/bin/zenity",
        &[
            "--file-selection",
            "--directory",
            "--title=Open a folder in Kea",
        ],
    ),
    ("/usr/bin/kdialog", &["--getexistingdirectory"]),
];

pub(super) fn choose() -> Result<Option<PathBuf>> {
    for &(cmd, args) in PICKERS {
        let Ok(result) = Command::new(cmd)
            .args(args)
            .current_dir("/")
            .stdin(Stdio::null())
            .output()
        else {
            continue;
        };
        if !result.status.success() {
            if cfg!(target_os = "linux")
                && result.status.code() == Some(1)
                && result.stderr.is_empty()
            {
                return Ok(None);
            }
            continue;
        }
        let mut path = String::from_utf8(result.stdout).map_err(|_| UNAVAILABLE)?;
        if path.ends_with('\n') {
            path.pop();
        }
        return Ok((!path.is_empty()).then(|| PathBuf::from(path)));
    }
    Err(UNAVAILABLE)
}
