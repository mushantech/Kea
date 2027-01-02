//! The journal is append-only. A revision changes the selected path, not the
//! original receipts. Per-turn checkpoints refer to existing answers, so a
//! long conversation does not store an ever-growing copy of every prompt.
use super::{Memory, Result, STORAGE, State, storage};
use crate::error::{INVALID, Problem};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const STALE: Problem = Problem(
    StatusCode::CONFLICT,
    "This conversation changed. Review the latest messages and edit again.",
);

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    pub at: String,
    pub head: String,
}

pub(super) fn path(entries: &[Value]) -> Result<Vec<usize>> {
    let mut result: Vec<usize> = vec![];
    for (index, entry) in entries.iter().enumerate() {
        // A failed/stopped edit is visible, but does not discard its old suffix.
        if let Some(target) = entry["replaces"].as_str()
            && matches!(entry["status"].as_str(), Some("answered" | "running"))
        {
            let i = result
                .iter()
                .position(|&i| entries[i]["id"] == target)
                .ok_or(STORAGE)?;
            result.truncate(i);
        }
        result.push(index);
    }
    Ok(result)
}

fn matches_exchange(entry: &Value, request: &str, answer: &str) -> bool {
    entry["status"] == "answered"
        && crate::agent::effective_request(entry).is_ok_and(|saved| saved == request)
        && entry["answer"].as_str().is_some_and(|saved| {
            answer.strip_prefix(saved).is_some_and(|tail| {
                tail.is_empty() || tail.starts_with("\nRecorded tool outcomes: ")
            })
        })
}

fn identify_legacy(entries: &[Value], memory: &mut [Memory]) {
    // Never infer identity using just the question. Ambiguous repeats have
    // no provenance instead of claiming that the wrong entry was retained.
    for item in memory {
        if let Memory::Exchange {
            request,
            answer,
            source,
        } = item
        {
            let mut candidates = entries
                .iter()
                .filter(|e| matches_exchange(e, request, answer));
            if let Some(found) = candidates.next()
                && candidates.next().is_none()
            {
                *source = found["id"].as_str().map(str::to_owned);
            }
        }
    }
}

pub(super) fn delta(before: &[Memory], after: &[Memory], entries: &[Value]) -> Value {
    let keep = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let mut add = vec![];
    for item in &after[keep..] {
        if let Memory::Exchange {
            request,
            answer,
            source: Some(id),
        } = item
            && let Some(entry) = entries.iter().rev().find(|e| e["id"] == *id)
            && matches_exchange(entry, request, answer)
        {
            let n = entry["answer"].as_str().unwrap_or_default().len();
            add.push(json!({"ref":id,"suffix":&answer[n..]}));
        } else {
            add.push(json!(item));
        }
    }
    json!({"keep":keep,"add":add})
}

// Replay references first and materialize only the final selection. The old
// state.memory remains authoritative at the tip, including after a downgrade.
fn replay(entries: &[Value]) -> Result<Option<Vec<Memory>>> {
    let Some(start) = entries.iter().rposition(|e| e["_memory"]["keep"] == 0) else {
        return Ok(None);
    };
    let mut items = Vec::new();
    for entry in &entries[start..] {
        let change = &entry["_memory"];
        if change.is_null() {
            if entry["status"] == "answered" {
                return Ok(None);
            }
            continue;
        }
        let updates = entry["_edits"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| &e["change"]);
        for patch in std::iter::once(change).chain(updates) {
            let keep = patch["keep"].as_u64().ok_or(STORAGE)? as usize;
            if keep > items.len() {
                return Err(STORAGE);
            }
            items.truncate(keep);
            items.extend(patch["add"].as_array().ok_or(STORAGE)?);
        }
    }
    let index: HashMap<_, _> = entries
        .iter()
        .filter_map(|e| Some((e["id"].as_str()?, e)))
        .collect();
    let mut memory = Vec::with_capacity(items.len());
    for item in items {
        let item: &Value = item;
        if let Some(id) = item["ref"].as_str() {
            let e = index.get(id).ok_or(STORAGE)?;
            memory.push(Memory::Exchange {
                source: Some(id.to_owned()),
                request: crate::agent::effective_request(e)?,
                answer: format!(
                    "{}{}",
                    e["answer"].as_str().ok_or(STORAGE)?,
                    item["suffix"].as_str().ok_or(STORAGE)?
                ),
            })
        } else {
            memory.push(serde_json::from_value(item.clone()).map_err(|_| STORAGE)?);
        }
    }
    Ok(Some(memory))
}

impl State {
    pub(super) fn normalize(&mut self) -> Result<()> {
        let mut ids = HashSet::new();
        for (i, e) in self.entries.iter_mut().enumerate() {
            if !e.is_object() {
                return Err(STORAGE);
            }
            if e["id"].is_null() {
                // Stable for a legacy record even across a later metadata migration.
                let data = json!([i, e["at"], e["request"], e["answer"]]);
                e["id"] = json!(format!(
                    "legacy-{}",
                    &storage::hash(data.to_string().as_bytes())[..32]
                ));
            }
            let id = e["id"].as_str().ok_or(STORAGE)?;
            if id.is_empty() || !ids.insert(id.to_owned()) {
                return Err(STORAGE);
            }
        }
        Ok(())
    }

    pub(super) fn link_memory(&mut self) -> Result<()> {
        if let Some(restored) = replay(&self.entries)?
            && restored.len() == self.memory.len()
            && restored
                .iter()
                .zip(&self.memory)
                .all(|(a, b)| match (a, b) {
                    (
                        Memory::Exchange {
                            request: r,
                            answer: a,
                            ..
                        },
                        Memory::Exchange {
                            request: s,
                            answer: b,
                            ..
                        },
                    ) => r == s && a == b,
                    _ => a == b,
                })
        {
            self.memory = restored;
        } else {
            identify_legacy(&self.entries, &mut self.memory);
        }
        Ok(())
    }

    pub(super) fn anchor(&mut self) {
        if self.entries.last().is_some_and(|e| e["_memory"].is_null()) {
            let change = delta(&[], &self.memory, &self.entries);
            if let Some(last) = self.entries.last_mut() {
                last["_memory"] = change;
            }
        }
    }

    /// A historical version from before checkpoints may have lost context
    /// through Bash. Never rehydrate such a version from raw transcript text.
    pub(super) fn at(&self, count: usize) -> Result<(Vec<Memory>, bool)> {
        let prefix = self.entries.get(..count).ok_or(INVALID)?;
        if count == 0 {
            return Ok((vec![], false));
        }
        if count == self.entries.len() {
            return Ok((self.memory.clone(), false));
        }
        if let Some(prior) = replay(prefix)? {
            return Ok((prior, false));
        }
        let allowed: HashSet<_> = prefix.iter().filter_map(|e| e["id"].as_str()).collect();
        let kept = self
            .memory
            .iter()
            .filter(|m| m.source().is_some_and(|id| allowed.contains(id)))
            .cloned()
            .collect();
        Ok((kept, true))
    }

    pub(super) fn before_revision(&self, revision: &Revision) -> Result<(Vec<Memory>, bool)> {
        let selected = path(&self.entries)?;
        if self.entries.last().is_none_or(|e| e["id"] != revision.head) {
            return Err(STALE);
        }
        let offset = selected
            .iter()
            .position(|&i| self.entries[i]["id"] == revision.at)
            .ok_or(STALE)?;
        let count = offset.checked_sub(1).map_or(0, |i| selected[i] + 1);
        self.at(count)
    }
}
