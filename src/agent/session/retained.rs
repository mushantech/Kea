//! Read-only inspection and reversible, versioned edits between requests.
//! Only the host can reconstruct an original exchange. New text is always
//! an untrusted note and can never create a tool, system or user message.
use super::{
    Memory, Profile, Result, STALE, State, committed, library, read, storage, timeline, write,
};
use crate::config::Config;
use crate::error::{BUSY, INVALID, Problem, STORAGE};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Item {
    Keep { index: usize },
    Recover { source: String },
    Note { text: String },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextChange {
    version: String,
    operation: String,
    items: Vec<Item>,
}

fn view(name: &str, head: Option<&str>, memory: &[Memory]) -> Value {
    let mut messages = vec![];
    for item in memory {
        item.messages(&mut messages);
    }
    json!({"session":name,"mode":"retained","head":head,
        "messages":messages,
        "items":memory.iter().map(Memory::view).collect::<Vec<_>>(),
        "sources":memory.iter().map(Memory::source).collect::<Vec<_>>(),
        "unlinked":memory.iter().any(|m|matches!(m,Memory::Exchange{source:None,..})),
    })
}

fn version(name: &str, state: &State) -> String {
    let head = state.entries.last();
    let n = head
        .and_then(|e| e["_edits"].as_array())
        .map_or(0, Vec::len);
    let value = json!([
        name,
        head.map(|e| &e["id"]),
        n,
        state.memory.iter().map(Memory::view).collect::<Vec<_>>()
    ]);
    storage::hash(value.to_string().as_bytes())
}

pub fn working_context(profile: &Profile, name: &str) -> Result<Value> {
    let mut state = committed(profile, name)?;
    state.link_memory()?;
    let head = state.entries.last().and_then(|e| e["id"].as_str());
    let mut data = view(name, head, &state.memory);
    data["version"] = json!(version(name, &state));
    Ok(data)
}

pub fn checkpoint(profile: &Profile, name: &str, at: &str) -> Result<Value> {
    let mut state = committed(profile, name)?;
    state.link_memory()?;
    let i = state
        .entries
        .iter()
        .position(|e| e["id"] == at)
        .ok_or(INVALID)?;
    if state.entries[i]["status"] == "running" {
        return Err(BUSY);
    }
    let (memory, partial) = state.at(i + 1)?;
    let mut data = view(name, Some(at), &memory);
    data["mode"] = json!("checkpoint");
    data["partialContext"] = json!(partial);
    Ok(data)
}

fn materialize(state: &State, items: Vec<Item>, config: &Config) -> Result<Vec<Memory>> {
    let mut result = Vec::with_capacity(items.len());
    let mut sources = HashSet::new();
    let mut indexes = HashSet::new();
    for item in items {
        let slot = match item {
            Item::Keep { index } => {
                storage::ensure(indexes.insert(index))?;
                state.memory.get(index).ok_or(INVALID)?.clone()
            }
            Item::Recover { source } => {
                let entry = state
                    .entries
                    .iter()
                    .find(|e| e["id"] == source && e["status"] == "answered")
                    .ok_or(INVALID)?;
                Memory::Exchange {
                    request: entry["request"].as_str().ok_or(INVALID)?.into(),
                    answer: entry["answer"].as_str().ok_or(INVALID)?.into(),
                    source: Some(source),
                }
            }
            Item::Note { text } => {
                storage::ensure(!text.trim().is_empty() && !text.contains('\0'))?;
                config.check_prompt(&text)?;
                Memory::Note { text }
            }
        };
        if let Some(id) = slot.source() {
            storage::ensure(sources.insert(id.to_owned()))?;
        }
        result.push(slot)
    }
    Ok(result)
}

/// Apply a selection relative to one exact committed view. A lost receipt
/// can be retried with the same operation ID without replaying the mutation.
pub fn set_context(profile: &Profile, name: &str, change: ContextChange) -> Result<Value> {
    storage::ensure(
        change.operation.len() == 32 && change.operation.bytes().all(|c| c.is_ascii_hexdigit()),
    )?;
    let path = profile.session(name)?;
    let _lock = storage::lock(&path)?;
    if library::archived(&path)? {
        return Err(library::ARCHIVED);
    }
    let file = path.join("state.json");
    let mut state = read(&file)?;
    let fingerprint = storage::hash(&serde_json::to_vec(&change).map_err(|_| INVALID)?);
    for e in state.entries.iter().rev() {
        if let Some(old) = e["_edits"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["id"] == change.operation)
        {
            storage::ensure(old["fingerprint"] == fingerprint)?;
            return Ok(old["receipt"].clone());
        }
    }
    state.link_memory()?;
    if version(name, &state) != change.version {
        return Err(STALE);
    }
    let next = materialize(&state, change.items, &Config::load(profile)?)?;
    state.anchor();
    let delta = timeline::delta(&state.memory, &next, &state.entries);
    let receipt = json!({"id":change.operation,"before":state.memory.len(),"after":next.len()});
    let last = state.entries.last_mut().ok_or(Problem(
        StatusCode::CONFLICT,
        "Send a message before editing the retained context.",
    ))?;
    if last["status"] == "running" {
        last["status"] = json!("interrupted");
    }
    // An explicit user edit supersedes an interrupted working selection.
    last.as_object_mut().ok_or(STORAGE)?.remove("_resume");
    if last["_edits"].is_null() {
        last["_edits"] = json!([]);
    }
    last["_edits"].as_array_mut().ok_or(STORAGE)?.push(json!({
        "id":change.operation,"fingerprint":fingerprint,"receipt":receipt,"change":delta
    }));
    state.memory = next;
    write(&file, &state)?;
    Ok(receipt)
}
