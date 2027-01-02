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

const REVEAL_FAILED: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "Could not select this file. Check that the folder is still available and try again.",
);

/// Select a single file without executing it, even when its name looks
/// like a URL, shell command or application.
pub(super) fn reveal(path: &std::path::Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut cmd = Command::new("/usr/bin/open");
        cmd.arg("-R").arg(path);
        cmd
    };
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let path = path.to_str().ok_or(REVEAL_FAILED)?;
        let path = path.strip_prefix(r"\\?\").unwrap_or(path);
        if !path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            || !path.get(1..).is_some_and(|s| s.starts_with(":\\"))
            || path.contains('"')
            || path.chars().any(char::is_control)
        {
            return Err(REVEAL_FAILED);
        }
        let root = PathBuf::from(std::env::var_os("SystemRoot").ok_or(REVEAL_FAILED)?);
        let mut cmd = Command::new(root.join("explorer.exe"));
        cmd.current_dir(root)
            .raw_arg(format!("/select,\"{}\"", path.replace('/', "\\")));
        cmd
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let uri = reqwest::Url::from_file_path(path).map_err(|_| REVEAL_FAILED)?;
        let mut cmd = Command::new("/usr/bin/gdbus");
        cmd.args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(format!("['{}']", uri.as_str().replace('\'', "%27")))
        .arg("");
        cmd
    };
    let mut process = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| REVEAL_FAILED)?;
    #[cfg(windows)]
    {
        // Explorer can keep a process alive for the lifetime of the new window.
        std::thread::spawn(move || {
            let _ = process.wait();
        });
        Ok(())
    }
    #[cfg(unix)]
    if process.wait().is_ok_and(|s| s.success()) {
        Ok(())
    } else {
        Err(REVEAL_FAILED)
    }
}
