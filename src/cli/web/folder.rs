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
#[cfg(all(unix, not(target_os = "macos")))]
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

#[cfg(windows)]
pub(super) fn choose() -> Result<Option<PathBuf>> {
    use std::os::windows::process::CommandExt;
    let root = PathBuf::from(std::env::var_os("SystemRoot").ok_or(UNAVAILABLE)?);
    let picker = root.join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let result = Command::new(picker)
        .current_dir(&root)
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .args([
            "-NoLogo",
            "-STA",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            r#"$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Windows.Forms
[System.Windows.Forms.Application]::EnableVisualStyles()
$dialog = New-Object System.Windows.Forms.FolderBrowserDialog
$dialog.Description = 'Open a folder in Kea'
try {
    if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
        [Console]::Write($dialog.SelectedPath)
    }
} finally { $dialog.Dispose() }"#,
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|_| UNAVAILABLE)?;
    if !result.status.success() {
        return Err(UNAVAILABLE);
    }
    let path = String::from_utf8(result.stdout).map_err(|_| UNAVAILABLE)?;
    Ok((!path.is_empty()).then(|| PathBuf::from(path)))
}

#[cfg(unix)]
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
