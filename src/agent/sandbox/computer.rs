//! Native desktop controls exist only for an explicitly trusted local run.
//! No model-supplied code is evaluated by the native input helper.
#[cfg(unix)]
use super::host;
use super::{Workspace, process::Process};
use crate::{
    error::{INVALID, Problem, Result},
    storage::ensure,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::StatusCode;

use serde_json::{Value, json};
use std::{
    io::{Read, Seek, Write},
    process::{Command, Stdio},
    time::Duration,
};

const DESKTOP: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "Desktop action unavailable. Check screen recording and accessibility permissions for Kea or your terminal, or use a supported graphical session.",
);
mod plan;
use crate::config::desktop::surface;
pub(crate) use plan::Plan;
pub(in crate::agent) use plan::tool;
use std::time::Instant;
static NATIVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn execute(mut cmd: Command, input: &[u8]) -> Result<Vec<u8>> {
    let mut args = tempfile::tempfile()?;
    args.write_all(input)?;
    args.rewind()?;
    let mut output = tempfile::tempfile()?;
    cmd.stdin(Stdio::from(args))
        .stdout(output.try_clone()?)
        .stderr(Stdio::null());
    let exit = Process::spawn(cmd, String::new(), Duration::from_secs(45))
        .map_err(|_| DESKTOP)?
        .wait_async(|| false)
        .await?;
    ensure(!exit.timed_out && exit.status.success()).map_err(|_| DESKTOP)?;
    let mut bytes = Vec::new();
    output.rewind()?;
    output.take(8 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    ensure(bytes.len() <= 8 * 1024 * 1024)?;
    Ok(bytes)
}

/// Ask the task's own renderer what the proposed targets point to. Only
/// control labels and the origin leave the desktop. Never send a screenshot,
/// page body, field value, URL path or the local stamp to the reviewer.
pub(in crate::agent) async fn review_targets(
    plan: &mut Plan,
    window: &mut surface::Window,
) -> Result<Option<Value>> {
    if !window.started() || plan.window.as_deref() != Some("web") || plan.action() == "screenshot" {
        return Ok(None);
    }
    let steps = if plan.steps.is_empty() {
        std::slice::from_ref(&plan.single)
    } else {
        &plan.steps
    };
    let mut targets = serde_json::to_value(steps).map_err(|_| INVALID)?;
    for target in targets.as_array_mut().ok_or(INVALID)? {
        target.as_object_mut().ok_or(INVALID)?.remove("value");
    }
    let result = window
        .run(json!({"window":"web","action":"reviewTargets","targets":targets}))
        .await?;
    let stamp = result["stamp"].as_str().ok_or(INVALID)?;
    let origin = result["origin"].as_str().ok_or(INVALID)?;
    let targets = result["targets"].as_array().ok_or(INVALID)?;
    ensure(
        stamp.len() == 64
            && stamp.bytes().all(|c| c.is_ascii_hexdigit())
            && !origin.is_empty()
            && targets.len() == steps.len(),
    )?;
    plan.review_stamp = Some(stamp.to_owned());
    Ok(Some(json!({"origin":origin,"targets":targets})))
}

pub(in crate::agent) async fn run(
    ws: &Workspace,
    plan: &Plan,
    window: &mut surface::Window,
) -> Result<Value> {
    ensure(ws.full_access)?;
    plan.validate()?;
    let start = Instant::now();
    let mut result = if plan.web() {
        window
            .run(serde_json::to_value(plan).map_err(|_| INVALID)?)
            .await?
    } else {
        let _lock = NATIVE.lock().await;
        native(ws, plan).await?
    };
    ensure(result.is_object())?;
    if plan.action() == "status" {
        result["backgroundWeb"] = json!(surface::available());
    }
    result["elapsedMs"] = json!(start.elapsed().as_millis());
    Ok(result)
}

async fn native(ws: &Workspace, plan: &Plan) -> Result<Value> {
    #[cfg(unix)]
    if plan.action() == "open" {
        #[cfg(target_os = "macos")]
        let mut cmd = host::command("/usr/bin/open");
        #[cfg(not(target_os = "macos"))]
        let mut cmd = host::command("/usr/bin/xdg-open");
        cmd.arg(plan.single.value.as_deref().ok_or(INVALID)?);
        execute(cmd, &[]).await?;
        return Ok(json!({"action":"open","dispatched":true}));
    }
    platform(ws, plan).await
}

#[cfg(any(target_os = "macos", windows))]
async fn platform(ws: &Workspace, plan: &Plan) -> Result<Value> {
    let dir = tempfile::tempdir_in(ws.scratch.parent().ok_or(INVALID)?)?;
    #[cfg(target_os = "macos")]
    let cmd = {
        let mut cmd = match std::env::var_os("KEA_INPUT_HELPER")
            .or_else(|| crate::runtime::input_helper().map(Into::into))
        {
            Some(helper) => {
                let path = std::path::PathBuf::from(helper);
                ensure(path.is_absolute() && path.is_file()).map_err(|_| DESKTOP)?;
                host::command(path)
            }
            None => {
                let mut cmd = host::command("/usr/bin/swift");
                cmd.args([
                    "-e",
                    concat!(
                        include_str!("computer/macOS/Window.swift"),
                        "\n",
                        include_str!("computer/macOS/Accessibility.swift"),
                        "\n",
                        include_str!("computer/macOS/Input.swift"),
                        "\n",
                        include_str!("computer/macOS/Snapshot.swift"),
                        "\n",
                        include_str!("computer/macOS/main.swift")
                    ),
                ]);
                cmd
            }
        };
        cmd.current_dir(dir.path());
        cmd
    };
    #[cfg(windows)]
    let cmd = {
        let mut cmd = crate::runtime::powershell()?;
        cmd.current_dir(crate::runtime::drive_path(dir.path())?)
            .arg(concat!(
                include_str!("computer/start.ps1"),
                "\nAdd-Type -TypeDefinition @'\n",
                include_str!("computer/windows.cs"),
                "\n'@\n",
                include_str!("computer/windows.ps1")
            ));
        cmd
    };
    let out = execute(cmd, &serde_json::to_vec(plan).map_err(|_| INVALID)?).await?;
    let mut value: Value = serde_json::from_slice(&out).map_err(|_| DESKTOP)?;
    if plan.image() && value.get("error").is_none() {
        let bytes = std::fs::read(dir.path().join("display.jpg")).map_err(|_| DESKTOP)?;
        ensure(bytes.starts_with(&[0xff, 0xd8]) && bytes.len() <= 8 * 1024 * 1024)?;
        value["jpeg"] = json!(STANDARD.encode(bytes));
    }
    Ok(value)
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn platform(_ws: &Workspace, plan: &Plan) -> Result<Value> {
    if plan.window.is_some() || plan.action() == "windows" {
        return Ok(
            json!({"error":"Native X11 uses main-display coordinates. Use screenshot, then batch without a window."}),
        );
    }
    let mut result = json!({});
    let steps = if plan.steps.is_empty() {
        std::slice::from_ref(&plan.single)
    } else {
        &plan.steps
    };
    if steps.iter().any(|s| {
        !matches!(
            s.action.as_str(),
            "status"
                | "screenshot"
                | "move"
                | "click"
                | "double_click"
                | "right_click"
                | "type"
                | "key"
                | "scroll"
                | "wait"
                | "drag"
        )
    }) {
        return Err(INVALID);
    }
    for (i, step) in steps.iter().enumerate() {
        result = match x11(step).await {
            Ok(v) => v,
            Err(e) => return Ok(json!({"error":e.1,"completed":i})),
        };
    }
    if plan.capture && plan.action() != "screenshot" {
        let screenshot: plan::Step =
            serde_json::from_value(json!({"action":"screenshot"})).map_err(|_| INVALID)?;
        result = x11(&screenshot).await?;
    }
    if !plan.steps.is_empty() {
        result["completed"] = json!(steps.len());
    }
    Ok(result)
}
#[cfg(all(unix, not(target_os = "macos")))]
async fn x11(plan: &plan::Step) -> Result<Value> {
    let x11 = std::env::var_os("DISPLAY").is_some();
    if plan.action == "status" {
        return Ok(
            json!({"display":x11,"input":x11 && std::path::Path::new("/usr/bin/xdotool").is_file(),
            "screen":x11 && std::path::Path::new("/usr/bin/import").is_file(),"backend":"X11"}),
        );
    }
    if !x11 {
        return Err(DESKTOP);
    }
    if plan.action == "screenshot" {
        let mut cmd = host::command("/usr/bin/import");
        cmd.args(["-window", "root", "-quality", "72", "jpg:-"]);
        let bytes = execute(cmd, &[]).await?;
        ensure(bytes.starts_with(&[0xff, 0xd8]))?;
        return Ok(json!({"jpeg":STANDARD.encode(bytes),"screen":"X11"}));
    }
    let mut cmd = host::command("/usr/bin/xdotool");
    let mut input = &[][..];
    match plan.action.as_str() {
        "type" => {
            cmd.args(["type", "--clearmodifiers", "--file", "-"]);
            input = plan.value.as_deref().ok_or(INVALID)?.as_bytes();
        }
        "key" => {
            cmd.args([
                "key",
                "--clearmodifiers",
                plan.value.as_deref().ok_or(INVALID)?,
            ]);
        }
        "wait" => {
            tokio::time::sleep(Duration::from_millis(u64::from(plan.ms.ok_or(INVALID)?))).await;
            return Ok(json!({"action":"wait","dispatched":true}));
        }
        "drag" => {
            cmd.args([
                "mousemove",
                "--",
                &plan.x.ok_or(INVALID)?.to_string(),
                &plan.y.ok_or(INVALID)?.to_string(),
                "mousedown",
                "1",
                "mousemove",
                "--",
                &plan.end_x.ok_or(INVALID)?.to_string(),
                &plan.end_y.ok_or(INVALID)?.to_string(),
                "mouseup",
                "1",
            ]);
        }
        "scroll" => {
            if let (Some(x), Some(y)) = (plan.x, plan.y) {
                cmd.args(["mousemove", "--", &x.to_string(), &y.to_string()]);
            }
            let n = plan.lines.ok_or(INVALID)?;
            cmd.args([
                "click",
                "--repeat",
                &n.unsigned_abs().to_string(),
                if n > 0 { "4" } else { "5" },
            ]);
        }
        act => {
            cmd.args([
                "mousemove",
                "--",
                &plan.x.ok_or(INVALID)?.to_string(),
                &plan.y.ok_or(INVALID)?.to_string(),
            ]);
            if act != "move" {
                cmd.args([
                    "click",
                    "--repeat",
                    if act == "double_click" { "2" } else { "1" },
                    if act == "right_click" { "3" } else { "1" },
                ]);
            }
        }
    }
    execute(cmd, input).await?;
    Ok(json!({"action":plan.action,"dispatched":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn desktop_requires_host_grant_and_validated_input() -> Result<()> {
        let ws = Workspace::new(None)?;
        for value in [
            json!({"action":"open","value":"file:///etc/hosts"}),
            json!({"action":"click","x":-1}),
            json!({"action":"key","value":"cmd+l; rm"}),
            json!({"action":"scroll","lines":999}),
        ] {
            assert!(
                serde_json::from_value::<Plan>(value)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
        let p = serde_json::from_value::<Plan>(json!({"action":"status"})).unwrap();
        assert_eq!(
            run(&ws, &p, &mut surface::Window::default()).await,
            Err(INVALID)
        );
        Ok(())
    }
}
