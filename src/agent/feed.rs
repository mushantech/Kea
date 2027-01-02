//! Clients can consume incremental events without parsing terminal output.
use serde_json::Value;
use std::cell::RefCell;

pub(super) struct Feed<'a> {
    sink: &'a dyn Fn(&Value),
    entries: RefCell<Vec<Value>>,
    pub(super) working: Option<&'a dyn Fn(Value)>,
    pub(super) recovery: Option<&'a super::Recovery>,
}
impl<'a> Feed<'a> {
    pub(super) fn observe(sink: &'a dyn Fn(&Value)) -> Self {
        Self {
            sink,
            entries: RefCell::default(),
            working: None,
            recovery: None,
        }
    }
    #[cfg(test)]
    pub(super) fn new() -> Self {
        Self::observe(&|_| {})
    }
    pub(super) fn emit(&self, event: Value) {
        (self.sink)(&event);
        append_event(&mut self.entries.borrow_mut(), event);
    }
    /// Snapshot the journal before announcing an action or result to clients.
    pub(super) fn snapshot(&self, next: Option<&Value>) -> Value {
        let mut records = self.entries.borrow().clone();
        records.extend(next.cloned());
        Value::Array(records)
    }
    pub(super) fn history(&self) -> Vec<Value> {
        self.entries.take()
    }
}

/// Use the same coalescing and draft rules for live reconnects and the journal.
pub fn append_event(entries: &mut Vec<Value>, event: Value) {
    if event["kind"] == "draft" {
        return;
    }
    if matches!(event["kind"].as_str(), Some("text" | "summary"))
        && let Some(last) = entries.last_mut()
        && last["kind"] == event["kind"]
        && last["turn"] == event["turn"]
        && let Value::String(s) = &mut last["text"]
    {
        s.push_str(event["text"].as_str().unwrap_or(""));
    } else {
        entries.push(event)
    }
}
