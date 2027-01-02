//! Request-scoped background windows share the desktop parent's private pipe.
//! A reply can only settle its own pending operation. No HTTP control endpoint.
use crate::{
    error::{CONFIG, Problem, Result},
    storage::new_id,
};
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::Write,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::oneshot;

static ENABLED: AtomicBool = AtomicBool::new(false);
static PENDING: LazyLock<Mutex<HashMap<String, oneshot::Sender<Value>>>> =
    LazyLock::new(Mutex::default);
const LOST: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "The window stopped responding. Inspect its state before repeating any action.",
);
const UNSUPPORTED: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "Use the desktop app to open a background web window, or use the native desktop controls.",
);

pub fn enable() {
    ENABLED.store(true, Ordering::Release)
}
pub(crate) fn available() -> bool {
    ENABLED.load(Ordering::Acquire)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Reply {
    surface_reply: String,
    result: Value,
}

/// Consume only the reserved wire format. A late reply never acknowledges
/// an account update or a later action.
pub fn consume(line: &str) -> bool {
    if !available() || !line.starts_with("{\"surfaceReply\":") {
        return false;
    }
    if let Ok(reply) = serde_json::from_str::<Reply>(line)
        && let Ok(mut map) = PENDING.lock()
        && let Some(tx) = map.remove(&reply.surface_reply)
    {
        let _ = tx.send(reply.result);
    }
    true
}
fn emit(event: Value) -> Result<()> {
    writeln!(std::io::stdout().lock(), "{event}").map_err(|_| LOST)
}

struct Pending(String);
impl Pending {
    fn register() -> Result<(Self, oneshot::Receiver<Value>)> {
        let id = new_id()?;
        let (tx, rx) = oneshot::channel();
        PENDING.lock().map_err(|_| CONFIG)?.insert(id.clone(), tx);
        Ok((Self(id), rx))
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        if let Ok(mut map) = PENDING.lock() {
            map.remove(&self.0);
        }
    }
}

#[derive(Default)]
pub(crate) struct Window(Option<String>);
impl Window {
    pub(crate) fn started(&self) -> bool {
        self.0.is_some()
    }

    pub(crate) async fn run(&mut self, command: Value) -> Result<Value> {
        if !available() {
            return Err(UNSUPPORTED);
        }
        if self.0.is_none() {
            if command["action"] != "browse" {
                return Ok(
                    json!({"error":"Start this task's background window with browse and a URL in value."}),
                );
            }
            self.0 = Some(new_id()?);
        }
        let (pending, rx) = Pending::register()?;
        emit(json!({"kind":"surface","window":self.0,"id":pending.0,"command":command}))?;
        let result = tokio::time::timeout(Duration::from_secs(30), rx).await;
        drop(pending);
        match result {
            Ok(Ok(value)) if value.is_object() => Ok(value),
            _ => {
                self.close();
                Err(LOST)
            }
        }
    }
    fn close(&mut self) {
        if let Some(id) = self.0.take() {
            let _ = emit(json!({"kind":"surface","window":id,"close":true}));
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        self.close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn replies_are_correlated_and_dropped_on_cancellation() -> Result<()> {
        enable();
        assert!(!consume(r#"{"channel":"test"}"#));
        let (a, one) = Pending::register()?;
        let (b, two) = Pending::register()?;
        let late = format!(r#"{{"surfaceReply":"{}","result":{{"ok":false}}}}"#, a.0);
        drop(a);
        assert!(one.await.is_err());
        assert!(consume(&late));
        assert!(consume(&format!(
            r#"{{"surfaceReply":"{}","result":{{"ok":true}}}}"#,
            b.0
        )));
        assert_eq!(two.await.unwrap(), json!({"ok":true}));
        assert!(consume(&late));
        Ok(())
    }
}
