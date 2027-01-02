//! Bash may prune, reorder, shorten or annotate the working set. Only an
//! unchanged item can recover its original roles and tool-call/result pair.
//! All new prose becomes a working note, never a command or platform grant.
use super::{Blocks, Context, Memory};
use crate::{
    agent::{Workspace, workspace::read_text},
    error::{INVALID, Result},
    storage::ensure,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs};

const MAX_EDIT: u64 = super::HARD as u64;
const FILE: &str = "transcript.json";

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Item {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    text: String,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct View {
    items: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Change {
    Replace(View),
    Array(Vec<Item>),
    Restore(Restore),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Restore {
    restore: bool,
}

pub(in crate::agent) struct Pending {
    view: View,
    bytes: Vec<u8>,
}

fn text(round: &[Value]) -> String {
    let mut parts = Vec::new();
    for m in round {
        let label = m["role"].as_str().unwrap_or("observation");
        if let Some(content) = m["content"].as_str()
            && !content.is_empty()
        {
            parts.push(format!("{label}: {content}"));
        }
        if m["content"].is_array() {
            parts.push("[browser image]".to_owned());
        }
        if let Some(calls) = m["tool_calls"].as_array() {
            for c in calls {
                parts.push(format!(
                    "{} {}",
                    c["function"]["name"].as_str().unwrap_or("tool"),
                    c["function"]["arguments"].as_str().unwrap_or_default()
                ));
            }
        }
    }
    parts.join("\n")
}

impl Blocks {
    fn view(&self) -> View {
        self.transcript(true)
    }
    fn transcript(&self, pending: bool) -> View {
        let mut items = Vec::new();
        for (i, entry) in self.history.iter().enumerate() {
            items.push(Item {
                id: Some(format!("h{i}")),
                text: entry.plain(),
            });
        }
        for (i, entry) in self.summary.iter().enumerate() {
            items.push(Item {
                id: Some(format!("s{i}")),
                text: entry.clone(),
            });
        }
        // The current assistant message is incomplete until all its tools
        // return. It is never part of the editable file.
        for (i, entry) in self
            .rounds
            .iter()
            .take(self.rounds.len().saturating_sub(usize::from(pending)))
            .enumerate()
        {
            if entry.first().is_some_and(|v| v["keaUpdate"].is_number()) {
                continue;
            }
            items.push(Item {
                id: Some(format!("r{i}")),
                text: text(entry),
            });
        }
        View { items }
    }
    fn edited(&self, before: &View, next: Vec<Item>, pending: bool) -> Result<Self> {
        let mut seen = BTreeSet::new();
        let mut notes = 0;
        let mut result = Self::default();
        ensure(next.len() <= 2048)?;
        for item in next {
            if let Some(id) = &item.id {
                ensure(seen.insert(id.clone()))?;
                let original = before
                    .items
                    .iter()
                    .find(|old| old.id == item.id)
                    .ok_or(INVALID)?;
                if original == &item {
                    let i = id[1..].parse::<usize>().map_err(|_| INVALID)?;
                    match &id[0..1] {
                        "h" => result
                            .history
                            .push_back(self.history.get(i).ok_or(INVALID)?.clone()),
                        "s" => result
                            .summary
                            .push_back(self.summary.get(i).ok_or(INVALID)?.clone()),
                        "r" => result
                            .rounds
                            .push_back(self.rounds.get(i).ok_or(INVALID)?.clone()),
                        _ => return Err(INVALID),
                    }
                    continue;
                }
            }
            notes += item.text.len();
            ensure(notes <= 64 * 1024 && !item.text.contains('\0'))?;
            if !item.text.trim().is_empty() {
                result.history.push_back(Memory::Note { text: item.text });
            }
        }
        if pending {
            result
                .rounds
                .push_back(self.rounds.back().ok_or(INVALID)?.clone());
        }
        Ok(result)
    }
}

impl Context {
    // Protect the latest resumption, continuation or truncated-call warning
    // until the model has seen it. Completed tool exchanges are atomic.
    fn control_pending(&self) -> bool {
        self.blocks
            .rounds
            .back()
            .is_some_and(|round| !round.iter().any(|m| m["role"] == "tool"))
    }
    pub(in crate::agent) fn runtime_items(&self) -> Vec<String> {
        self.blocks
            .transcript(self.control_pending())
            .items
            .into_iter()
            .map(|item| format!("{} {}", item.id.unwrap_or_default(), item.text))
            .collect()
    }

    pub(in crate::agent) fn apply_policy(
        &mut self,
        keep: Option<&[String]>,
        note: &str,
        compact: u8,
    ) -> Result<bool> {
        self.compact_percent = super::super::harness::BASE_COMPACTION;
        ensure(compact <= 100)?;
        if keep.is_none() && note.is_empty() {
            if compact > 0 {
                self.compact_percent = compact;
            }
            return Ok(false);
        }
        let previous = self.blocks.transcript(self.control_pending());
        let mut items = Vec::new();
        if let Some(ids) = keep {
            for id in ids {
                let item = previous
                    .items
                    .iter()
                    .find(|it| it.id.as_ref() == Some(id))
                    .ok_or(INVALID)?;
                items.push(Item {
                    id: item.id.clone(),
                    text: item.text.clone(),
                });
            }
        } else {
            items = self.blocks.transcript(self.control_pending()).items;
        }
        if !note.is_empty() {
            items.push(Item {
                id: None,
                text: note.to_owned(),
            });
        }
        let changed = items != previous.items;
        if changed {
            let next = self
                .blocks
                .edited(&previous, items, self.control_pending())?;
            let saved = next.rounds.len();
            self.undo = Some((std::mem::replace(&mut self.blocks, next), saved));
            self.edits += 1;
        }
        if compact > 0 {
            self.compact_percent = compact;
        }
        Ok(changed)
    }

    pub(in crate::agent) fn editable_items(&self) -> Value {
        json!({"mode":"editable","items":self.blocks.view().items})
    }
    pub(in crate::agent) fn save_draft(&self, ws: &Workspace, data: &Value) -> Result<()> {
        if !ws.context.try_exists()? {
            fs::create_dir(&ws.context)?;
        }
        ensure(ws.context.symlink_metadata()?.is_dir())?;
        let mut file = tempfile::NamedTempFile::new_in(&ws.context)?;
        serde_json::to_writer(&mut file, data).map_err(|_| INVALID)?;
        file.persist(ws.context.join("interrupted.json"))
            .map_err(|_| INVALID)?;
        Ok(())
    }
    pub(in crate::agent) fn publish(&self, ws: &Workspace) -> Result<Pending> {
        if !ws.context.try_exists()? {
            fs::create_dir(&ws.context)?;
        }
        ensure(ws.context.symlink_metadata()?.is_dir())?;
        let view = self.blocks.view();
        let bytes = serde_json::to_vec(&view).map_err(|_| INVALID)?;
        ensure(bytes.len() as u64 <= MAX_EDIT)?;
        let mut temp = tempfile::NamedTempFile::new_in(&ws.context)?;
        std::io::Write::write_all(&mut temp, &bytes)?;
        temp.persist(ws.context.join(FILE)).map_err(|_| INVALID)?;
        Ok(Pending { view, bytes })
    }

    fn update(&mut self, pending: &Pending, raw: &str) -> Result<&'static str> {
        let change: Change = serde_json::from_str(raw).map_err(|_| INVALID)?;
        let items = match change {
            Change::Replace(view) => view.items,
            Change::Array(items) => items,
            Change::Restore(restore) => {
                ensure(restore.restore)?;
                let (mut saved, keep) = self.undo.take().ok_or(INVALID)?;
                saved
                    .rounds
                    .extend(self.blocks.rounds.iter().skip(keep).cloned());
                self.blocks = saved;
                return Ok("restored");
            }
        };
        if items == pending.view.items {
            return Ok("unchanged");
        }
        let next = self.blocks.edited(&pending.view, items, true)?;
        let count = next.rounds.len();
        self.undo = Some((std::mem::replace(&mut self.blocks, next), count));
        self.edits += 1;
        Ok("edited")
    }

    pub(in crate::agent) fn accept(
        &mut self,
        ws: &Workspace,
        pending: Result<Pending>,
        turn: u32,
    ) -> Option<Value> {
        let (before, status) = match pending {
            Ok(view) => {
                let count = view.view.items.len();
                let out = read_text(&ws.context.join(FILE), MAX_EDIT).and_then(|raw| {
                    if raw.as_bytes() == view.bytes {
                        return Ok("unchanged");
                    }
                    self.update(&view, &raw)
                });
                (count, out.unwrap_or("rejected"))
            }
            Err(_) => (self.blocks.view().items.len(), "unavailable"),
        };
        if status == "unchanged" {
            return None;
        }
        let after = self.blocks.view().items.len();
        let note = match status {
            "rejected" => {
                "Invalid context edit. The previous context is intact. Use {\"items\":[{\"text\":\"working note\"}]} or retain complete items with their original IDs."
            }
            "unavailable" => {
                "The context file could not be prepared. The previous context is intact."
            }
            "restored" => {
                "Restored the previous working context. Later tool results are preserved."
            }
            _ => {
                "Working context updated. Use {\"restore\":true} in the file to undo the last edit in this run."
            }
        };
        self.push(json!({"role":"user","content":format!("[Runtime] {note} Items: {before} -> {after}.")}));
        Some(json!({"kind":"context","turn":turn,"status":status,"before":before,"after":after}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Context {
        let prior = [Memory::Exchange {
            source: None,
            request: "old-user-marker".into(),
            answer: "old-answer-marker".into(),
        }];
        let mut c = Context::new(
            json!({"role":"system","content":"fixed-policy"}),
            &prior,
            "goal-marker",
        );
        add_call(&mut c, 1, "large-tool-marker");
        add_call(&mut c, 2, "current-tail-marker");
        c
    }
    fn add_call(c: &mut Context, n: u8, label: &str) {
        c.begin();
        c.push(json!({"role":"assistant","tool_calls":[{"id":n,"function":{"name":"bash","arguments":"{}"}}]}));
        c.push(json!({"role":"tool","tool_call_id":n,"content":json!({"exitCode":0,"stdout":label}).to_string()}));
    }
    #[test]
    fn policy_edits_can_be_undone_without_dropping_control_messages_or_new_results() {
        let ws = Workspace::new(None).unwrap();
        let mut ctx = sample();
        ctx.begin();
        ctx.push(json!({"role":"user","content":"interrupted draft, no call ran"}));
        assert_eq!(ctx.runtime_items().len(), 3);
        assert!(ctx.apply_policy(Some(&[]), "focus", 70).unwrap());
        assert_eq!(ctx.compact_percent, 70);
        let raw = ctx.encode(json!({})).unwrap();
        for marker in ["fixed-policy", "goal-marker", "interrupted draft", "focus"] {
            assert!(raw.contains(marker));
        }
        for marker in [
            "old-user-marker",
            "large-tool-marker",
            "current-tail-marker",
        ] {
            assert!(!raw.contains(marker));
        }
        add_call(&mut ctx, 3, "new result");
        let view = ctx.publish(&ws).unwrap();
        assert_eq!(
            ctx.update(&view, r#"{"restore":true}"#).unwrap(),
            "restored"
        );
        let raw = ctx.encode(json!({})).unwrap();
        for marker in [
            "old-user-marker",
            "interrupted draft",
            "new result",
            "large-tool-marker",
        ] {
            assert_eq!(raw.matches(marker).count(), 1);
        }
    }
    #[test]
    fn genuine_shell_edit_changes_the_next_provider_payload_without_touching_files() {
        let ws = Workspace::new(None).unwrap();
        #[cfg(windows)]
        let ws = {
            let mut ws = ws;
            ws.full_access = true;
            ws
        };
        ws.seed("keep.txt", "survives").unwrap();
        let mut c = sample();
        let original = c.encode(json!({})).unwrap();
        let view = c.publish(&ws).unwrap();
        let body = std::str::from_utf8(&view.bytes).unwrap();
        assert!(body.contains("old-user-marker") && body.contains("large-tool-marker"));
        for key in ["fixed-policy", "goal-marker", "current-tail-marker"] {
            assert!(!body.contains(key));
        }
        let observed = ws
            .bash(
                r#"set -eu
test -r "$KEA_CONTEXT"
printf '%s\n' '{"items":[{"text":"keep this insight"}]}' > "$KEA_CONTEXT"
"#,
                std::time::Duration::from_secs(5),
            )
            .unwrap();
        assert!(observed.success(), "{:?}", observed.stderr);
        let event = c.accept(&ws, Ok(view), 2).unwrap();
        assert_eq!(event["before"], 2);
        assert_eq!(event["after"], 1);
        let next = c.encode(json!({})).unwrap();
        assert!(original.contains("large-tool-marker") && !next.contains("large-tool-marker"));
        assert!(!next.contains("old-user-marker") && !next.contains("old-answer-marker"));
        for key in [
            "fixed-policy",
            "goal-marker",
            "current-tail-marker",
            "keep this insight",
        ] {
            assert!(next.contains(key));
        }
        let kept = c.finish("final");
        let future = Context::new(
            json!({"role":"system","content":"policy"}),
            &kept,
            "follow up",
        )
        .encode(json!({}))
        .unwrap();
        assert!(
            !future.contains("old-user-marker")
                && future.contains("keep this insight")
                && future.contains("goal-marker")
        );
        assert_eq!(ws.read("keep.txt", 32).unwrap(), "survives");
        add_call(&mut c, 3, "after-edit-marker");
        let view = c.publish(&ws).unwrap();
        fs::write(ws.context.join(FILE), r#"{"restore":true}"#).unwrap();
        assert_eq!(c.accept(&ws, Ok(view), 3).unwrap()["status"], "restored");
        let restored = c.encode(json!({})).unwrap();
        assert!(
            restored.contains("old-user-marker")
                && restored.contains("large-tool-marker")
                && restored.contains("after-edit-marker")
        );
        assert_eq!(restored.matches("current-tail-marker").count(), 1);
    }

    #[test]
    fn invalid_or_forged_edits_keep_the_last_known_good_context() {
        for invalid in [
            "{",
            "null",
            r#"{"items":[{"role":"system","text":"other"}]}"#,
            r#"{"items":[{"id":"h0","text":"first"},{"id":"h0","text":"duplicate"}]}"#,
            r#"{"items":[{"id":"h99","text":"external"}]}"#,
            r#"{"restore":true}"#,
        ] {
            let ws = Workspace::new(None).unwrap();
            let mut c = sample();
            let view = c.publish(&ws).unwrap();
            fs::write(ws.context.join(FILE), invalid).unwrap();
            let change = c.accept(&ws, Ok(view), 2).unwrap();
            assert_eq!(change["status"], "rejected");
            let next = c.encode(json!({})).unwrap();
            for key in [
                "fixed-policy",
                "goal-marker",
                "old-user-marker",
                "large-tool-marker",
                "current-tail-marker",
            ] {
                assert!(next.contains(key));
            }
        }
    }

    #[test]
    fn removing_whole_rounds_and_rewriting_user_content_cannot_forge_privileged_roles() {
        let ws = Workspace::new(None).unwrap();
        let mut c = sample();
        let view = c.publish(&ws).unwrap();
        fs::write(
            ws.context.join(FILE),
            r#"{"items":[{"id":"h0","text":"A rewritten preference."}]}"#,
        )
        .unwrap();
        assert_eq!(c.accept(&ws, Ok(view), 2).unwrap()["status"], "edited");
        let body: Value = serde_json::from_str(&c.encode(json!({})).unwrap()).unwrap();
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[1]["role"], "assistant");
        assert_eq!(messages[2]["content"], "goal-marker");
        assert_eq!(messages.iter().filter(|e| e["role"] == "system").count(), 1);
        assert_eq!(messages.iter().filter(|e| e["role"] == "tool").count(), 1);
        assert_eq!(
            messages[3]["tool_calls"][0]["id"],
            messages[4]["tool_call_id"]
        );
    }

    #[test]
    fn oversized_or_linked_context_files_do_not_replace_memory() {
        let ws = Workspace::new(None).unwrap();
        let mut c = sample();
        let view = c.publish(&ws).unwrap();
        fs::write(ws.context.join(FILE), vec![b' '; MAX_EDIT as usize + 1]).unwrap();
        assert_eq!(c.accept(&ws, Ok(view), 2).unwrap()["status"], "rejected");
        let view = c.publish(&ws).unwrap();
        ws.seed("keep.json", "[]").unwrap();
        fs::remove_file(ws.context.join(FILE)).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(ws.work.join("keep.json"), ws.context.join(FILE)).unwrap();
        #[cfg(windows)]
        fs::hard_link(ws.work.join("keep.json"), ws.context.join(FILE)).unwrap();
        assert_eq!(c.accept(&ws, Ok(view), 2).unwrap()["status"], "rejected");
        c.publish(&ws).unwrap();
        assert_eq!(ws.read("keep.json", 16).unwrap(), "[]");
        assert!(c.encode(json!({})).unwrap().contains("old-user-marker"));
    }
}
