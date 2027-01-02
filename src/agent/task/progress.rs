//! A bounded checkpoint for work verification and recovery. Removing a tool
//! round deletes its arguments and output from this checkpoint too. A receipt
//! can still say that an action in the user's current request was attempted.
use super::{Context, Session, Value, control::excerpt, json};
use crate::{agent::provider::Call, error::Result};
use std::collections::VecDeque;

// Spend the same space on many short receipts or a few detailed ones.
// Always keep the most recent in-flight action for crash recovery.
const CHECKPOINT_BYTES: usize = 48 * 1024;

#[derive(Default)]
pub(super) struct Progress {
    recent: VecDeque<Value>,
    revision: (u32, u32),
}
impl Progress {
    pub fn load(session: &Session) -> Self {
        let recent: VecDeque<Value> = session
            .progress()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        // Checkpoints before 0.6 contain no ordinals. Do not invent a total
        // if earlier records might already have been evicted.
        let mut checkpoint = Self {
            recent,
            ..Default::default()
        };
        checkpoint.fit();
        checkpoint
    }
    fn fit(&mut self) {
        let mut left = CHECKPOINT_BYTES - 2;
        let mut retained = 0;
        for record in self.recent.iter_mut().rev() {
            let mut size = record.to_string().len() + 1;
            // Keep earlier evidence useful by shortening verbose records before
            // evicting them. Plain receipts and explicit action references survive.
            if left < CHECKPOINT_BYTES / 2 && size > 1024 && retained > 0 {
                for key in ["proposal", "result"] {
                    if let Some(text) = record[key].as_str()
                        && text.len() > 512
                    {
                        record[key] = json!(excerpt(text, 448));
                    }
                }
                size = record.to_string().len() + 1;
            }
            if size > left && retained > 0 {
                break;
            }
            left = left.saturating_sub(size);
            retained += 1;
        }
        self.recent.drain(..self.recent.len() - retained);
    }
    pub fn recent(&self) -> &VecDeque<Value> {
        &self.recent
    }
    pub fn total(&self) -> Option<u64> {
        self.recent
            .back()
            .map_or(Some(0), |v| v["ordinal"].as_u64())
    }
    pub fn start(&mut self, goal: &str, call: &Call, event: &Value, denied: bool) {
        let ordinal = self.total().and_then(|n| n.checked_add(1));
        let mut note = json!({"tool":call.name(), "callId":call.id, "ordinal":ordinal});
        // Cite only a complete, literal command supplied in this request.
        // Never derive a label from arbitrary script excerpts or tool output.
        if let Some(command) = event["script"].as_str().map(str::trim)
            && (3..=512).contains(&command.len())
            && !command.contains('\n')
            && let Some(at) = goal.find(command)
        {
            let boundary = |c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-' | '.' | '/');
            let end = at + command.len();
            if goal[..at].chars().next_back().is_none_or(boundary)
                && (goal[end..].chars().next().is_none_or(boundary)
                    || goal[end..]
                        .strip_prefix('.')
                        .is_some_and(|s| s.is_empty() || s.starts_with(char::is_whitespace)))
            {
                note["requestedAction"] = json!(&goal[at..end]);
            }
        }
        if denied {
            note["status"] = json!("denied");
        } else {
            note["status"] = json!("started, outcome unknown");
            note["proposal"] = json!(excerpt(&json!(call).to_string(), 1024));
        }
        self.recent.push_back(note);
        self.fit();
    }
    pub fn finish(&mut self, ok: bool, raw: &str) {
        if let Some(note) = self.recent.back_mut() {
            if note["status"] != "denied" {
                note["status"] = json!(if ok { "returned" } else { "failed" });
            }
            note["result"] = json!(excerpt(raw, 2048));
        }
        self.fit();
    }
    pub fn sync(&mut self, ctx: &Context, session: &mut Session) -> Result<()> {
        let revision = (ctx.edits, ctx.compactions);
        if revision == self.revision {
            return Ok(());
        }
        self.revision = revision;
        let mut changed = false;
        for record in &mut self.recent {
            if record["observationRemoved"] == true
                || record["callId"]
                    .as_str()
                    .is_some_and(|id| ctx.retained_call(id))
            {
                continue;
            }
            if let Some(fields) = record.as_object_mut() {
                fields.retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "tool" | "ordinal" | "status" | "requestedAction"
                    )
                });
                fields.insert("observationRemoved".into(), json!(true));
                changed = true;
            }
        }
        if changed {
            self.fit();
            session.checkpoint(&self.recent)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_short_evidence_and_bounds_long_checkpoints() {
        let mut p = Progress::default();
        for n in 1..=32 {
            p.recent
                .push_back(json!({"ordinal":n,"tool":"bash","result":format!("proof {n}")}));
        }
        p.fit();
        assert_eq!(p.recent.front().unwrap()["result"], "proof 1");
        assert_eq!(p.total(), Some(32));
        for n in 33..=250 {
            p.recent
                .push_back(json!({"ordinal":n,"tool":"bash","result":"★".repeat(682)}));
        }
        p.fit();
        assert_eq!(p.total(), Some(250));
        assert!(p.recent.len() > 24);
        assert!(json!(p.recent()).to_string().len() <= CHECKPOINT_BYTES);
        assert_eq!(p.recent.back().unwrap()["result"], "★".repeat(682));
        assert!(
            p.recent.front().unwrap()["result"]
                .as_str()
                .unwrap()
                .contains("[excerpt]")
        );
        p.recent =
            VecDeque::from([json!({"tool":"bash","status":"returned","result":"old receipt"})]);
        assert_eq!(p.total(), None);
        assert_eq!(p.recent.len(), 1);
    }
}
