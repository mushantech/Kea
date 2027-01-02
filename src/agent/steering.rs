//! One inbox per running request. Sending and the final empty check share a
//! lock so that an accepted user message cannot race past the last answer.
use crate::{
    error::{INVALID, Problem, Result, STORAGE},
    storage,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

const FINISHED: Problem = Problem(
    reqwest::StatusCode::CONFLICT,
    "This reply has finished. Your draft is saved. Send it as a new message.",
);

// Acknowledging a correction must not depend on an in-flight tool or model
// returning. The side file holds only user text for the current request.
// The session writer folds it into the journal before retiring it.
const FILE: &str = "steering.json";
#[derive(Serialize, Deserialize)]
struct Update {
    id: String,
    text: String,
}
impl Update {
    fn event(&self) -> Value {
        json!({"kind":"steer","id":self.id,"text":self.text,"pending":true})
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Pending {
    target: String,
    messages: Vec<Update>,
}

#[derive(Default)]
struct Inbox {
    file: Option<PathBuf>,
    pending: Pending,
    taken: usize,
    bytes: usize,
    closed: bool,
}

#[derive(Default)]
pub struct Steering(Mutex<Inbox>);

impl Steering {
    pub(super) fn start(&self, state: &Path, target: &str) {
        let file = state.with_file_name(FILE);
        retire(state);
        let mut inbox = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *inbox = Inbox::default();
        inbox.file = Some(file);
        inbox.pending.target = target.to_owned();
    }

    pub fn submit(&self, id: &str, text: &str, original_bytes: usize) -> Result<Value> {
        let mut inbox = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if inbox.closed {
            return Err(FINISHED);
        }
        if id.len() != 32
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || text.trim().is_empty()
            || text.contains('\0')
            || original_bytes
                .saturating_add(inbox.bytes)
                .saturating_add(text.len() + 2)
                > super::context::HARD
        {
            return Err(INVALID);
        }
        let Some(file) = inbox.file.clone() else {
            return Err(Problem(
                reqwest::StatusCode::CONFLICT,
                "The task is starting. Your draft is saved. Send it when connected.",
            ));
        };
        let message = Update {
            id: id.to_owned(),
            text: text.to_owned(),
        };
        let event = message.event();
        inbox.pending.messages.push(message);
        let saved = serde_json::to_vec(&inbox.pending)
            .map_err(|_| STORAGE)
            .and_then(|bytes| storage::save(&file, &bytes));
        if let Err(error) = saved {
            inbox.pending.messages.pop();
            return Err(error);
        }
        inbox.bytes += text.len() + 2;
        Ok(event)
    }

    /// Reserve the end of the turn only when there is no new input.
    pub(super) fn ready(&self, finish: bool) -> bool {
        let mut inbox = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if inbox.taken < inbox.pending.messages.len() {
            return false;
        }
        if finish {
            inbox.closed = true;
        }
        true
    }
    pub(super) fn take(&self, close: bool) -> Vec<Value> {
        let mut inbox = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inbox.closed |= close;
        let events = inbox.pending.messages[inbox.taken..]
            .iter()
            .map(Update::event)
            .collect();
        inbox.taken = inbox.pending.messages.len();
        events
    }
}

pub(super) fn restore(path: &Path, entry: &mut Value) -> Result<()> {
    let file = path.with_file_name(FILE);
    if entry["status"] != "running" || !file.try_exists()? {
        return Ok(());
    }
    let data = match storage::read(&file, super::session::MAX_STATE) {
        Ok(data) => data,
        // A concurrent commit can retire the inbox between existence and open.
        Err(_) if !file.try_exists()? => return Ok(()),
        Err(e) => return Err(e),
    };
    let pending: Pending = serde_json::from_slice(&data).map_err(|_| STORAGE)?;
    if entry["id"] != pending.target {
        return Ok(());
    }
    if entry["events"].is_null() {
        entry["events"] = json!([]);
    }
    let events = entry["events"].as_array_mut().ok_or(STORAGE)?;
    for update in pending.messages {
        if !events
            .iter()
            .any(|e| e["kind"] == "steer" && e["id"] == update.id)
        {
            events.push(update.event());
        }
    }
    Ok(())
}

pub(super) fn retire(path: &Path) {
    let _ = std::fs::remove_file(path.with_file_name(FILE));
}

/// Retained exchanges and explicit resumes reference the exact user inputs.
/// Never splice in assistant messages, tool output or runtime suggestions.
pub fn effective_request(entry: &Value) -> Result<String> {
    let mut request = entry["request"].as_str().ok_or(INVALID)?.to_owned();
    for event in entry["events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["kind"] == "steer")
    {
        request.push_str("\n\n");
        request.push_str(event["text"].as_str().ok_or(INVALID)?);
    }
    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checkpoint_and_its_pending_inbox_are_merged_only_once() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("state.json");
        let inbox = Steering::default();
        inbox.start(&path, "request");
        let first = inbox.submit(&"0".repeat(32), "first", 10)?;
        assert_eq!(inbox.take(false), std::slice::from_ref(&first));
        let second = inbox.submit(&"1".repeat(32), "second", 10)?;
        let mut other = json!({"id":"other","status":"running"});
        restore(&path, &mut other)?;
        assert!(other["events"].is_null());
        let mut entry = json!({"id":"request","status":"running","events":[first]});
        entry["events"][0]["pending"] = json!(false);
        restore(&path, &mut entry)?;
        restore(&path, &mut entry)?;
        assert_eq!(entry["events"].as_array().unwrap().len(), 2);
        assert_eq!(entry["events"][0]["pending"], false);
        assert_eq!(entry["events"][1], second);
        retire(&path);
        assert!(!root.path().join(FILE).exists());
        Ok(())
    }
}
