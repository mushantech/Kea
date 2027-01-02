//! One inbox per running request. Sending and the final empty check share a
//! lock so that an accepted user message cannot race past the last answer.
use crate::error::{INVALID, Problem, Result};
use serde_json::{Value, json};
use std::sync::Mutex;

const FINISHED: Problem = Problem(
    reqwest::StatusCode::CONFLICT,
    "This reply has finished. Your draft is saved. Send it as a new message.",
);

#[derive(Default)]
struct Inbox {
    queue: Vec<Value>,
    bytes: usize,
    closed: bool,
}

#[derive(Default)]
pub struct Steering(Mutex<Inbox>);

impl Steering {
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
        inbox.bytes += text.len() + 2;
        let event = json!({"kind":"steer","id":id,"text":text,"pending":true});
        inbox.queue.push(event.clone());
        Ok(event)
    }

    /// Reserve the end of the turn only when there is no new input.
    pub(super) fn ready(&self, finish: bool) -> bool {
        let mut inbox = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !inbox.queue.is_empty() {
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
        std::mem::take(&mut inbox.queue)
    }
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
