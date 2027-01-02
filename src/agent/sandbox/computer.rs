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
use serde::{Deserialize, Serialize};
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
const ACTIONS: [&str; 10] = [
    "status",
    "open",
    "screenshot",
    "move",
    "click",
    "double_click",
    "right_click",
    "scroll",
    "type",
    "key",
];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plan {
    pub action: String,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub value: Option<String>,
    pub lines: Option<i32>,
}

impl Plan {
    pub fn validate(&self) -> Result<()> {
        let value = self.value.as_deref().unwrap_or_default();
        ensure(
            ACTIONS.contains(&self.action.as_str()) && value.len() <= 8192 && !value.contains('\0'),
        )?;
        match self.action.as_str() {
            "move" | "click" | "double_click" | "right_click" => {
                ensure(self.x.is_some() && self.y.is_some())
            }
            "scroll" => ensure(
                self.lines
                    .is_some_and(|n| (-100..=100).contains(&n) && n != 0),
            ),
            "key" => ensure(
                !value.is_empty()
                    && value.len() <= 64
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'+'),
            ),
            "type" => ensure(!value.is_empty()),
            "open" => ensure(reqwest::Url::parse(value).is_ok_and(|u| {
                matches!(u.scheme(), "https" | "http")
                    && u.has_host()
                    && u.username().is_empty()
                    && u.password().is_none()
            })),
            _ => Ok(()),
        }
    }
}

pub(in crate::agent) fn tool() -> Value {
    json!({"type":"function","function":{"name":"computer",
        "description":"Control the user's actual computer. Check status first. Open an http(s) URL in the default browser. A screenshot shares the main display with the provider. Use only when relevant. Use screen coordinates from the screenshot. Scroll positive lines up. For type use value. For key use a chord like cmd+l, ctrl+c, shift+tab, return or escape. Confirm outcomes by observing the screen.",
        "parameters":{"type":"object","additionalProperties":false,"required":["action"],"properties":{
          "action":{"type":"string","enum":ACTIONS},"x":{"type":"integer"},"y":{"type":"integer"},
          "lines":{"type":"integer"},"value":{"type":"string"}
        }}
    }})
}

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

pub(in crate::agent) async fn run(ws: &Workspace, plan: &Plan) -> Result<Value> {
    ensure(ws.full_access)?;
    plan.validate()?;
    #[cfg(unix)]
    if plan.action == "open" {
        #[cfg(target_os = "macos")]
        let mut cmd = host::command("/usr/bin/open");
        #[cfg(not(target_os = "macos"))]
        let mut cmd = host::command("/usr/bin/xdg-open");
        cmd.arg(plan.value.as_deref().ok_or(INVALID)?);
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
        let mut cmd = match std::env::var_os("KEA_INPUT_HELPER") {
            Some(helper) => {
                let path = std::path::PathBuf::from(helper);
                ensure(path.is_absolute() && path.is_file()).map_err(|_| DESKTOP)?;
                host::command(path)
            }
            None => {
                let mut cmd = host::command("/usr/bin/swift");
                cmd.args(["-e", include_str!("computer/macos.swift")]);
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
            .arg(include_str!("computer/windows.ps1"));
        cmd
    };
    let out = execute(cmd, &serde_json::to_vec(plan).map_err(|_| INVALID)?).await?;
    let mut value: Value = serde_json::from_slice(&out).map_err(|_| DESKTOP)?;
    if plan.action == "screenshot" && value.get("error").is_none() {
        let bytes = std::fs::read(dir.path().join("display.jpg")).map_err(|_| DESKTOP)?;
        ensure(bytes.starts_with(&[0xff, 0xd8]) && bytes.len() <= 8 * 1024 * 1024)?;
        value["jpeg"] = json!(STANDARD.encode(bytes));
    }
    Ok(value)
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn platform(_ws: &Workspace, plan: &Plan) -> Result<Value> {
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
        "scroll" => {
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
        assert_eq!(run(&ws, &p).await, Err(INVALID));
        Ok(())
    }
}
