//! A bounded checkpoint for work verification and recovery. Removing a tool
//! round deletes its arguments and output from this checkpoint too. A receipt
//! can still say that an action in the user's current request was attempted.
use super::{Context, Feed, Session, Value, control::excerpt, json};
use crate::{agent::provider::Call, error::Result};
use std::collections::{BTreeSet, VecDeque};

// Spend the same space on many short receipts or a few detailed ones.
// Always keep the most recent in-flight action for crash recovery.
const CHECKPOINT_BYTES: usize = 48 * 1024;

/// Track stalled requirements, not the number of model replies. Rephrasing
/// the same gap and repeating a command with a fresh ID are not progress.
#[derive(Default)]
pub(super) struct Checks {
    gaps: BTreeSet<String>,
    answers: BTreeSet<String>,
    observations: BTreeSet<String>,
    idle: u32,
}
impl Checks {
    pub fn observation(&mut self, call: &Call, raw: &str) {
        let mut action = json!(call);
        action["id"] = Value::Null;
        let state = crate::storage::hash(json!([action, raw]).to_string().as_bytes());
        if self.observations.insert(state) {
            self.gaps.clear();
            self.answers.clear();
            self.idle = 0;
        }
    }
    pub fn observe(&mut self, requirement: &str, answer: &str) -> (bool, u32) {
        let seen_answer = !self
            .answers
            .insert(crate::storage::hash(answer.trim().as_bytes()));
        let seen_gap = !self
            .gaps
            .insert(crate::storage::hash(requirement.trim().as_bytes()));
        if seen_gap || seen_answer {
            self.idle = self.idle.saturating_add(1);
        } else {
            self.idle = 0;
        }
        (seen_gap || seen_answer, self.idle)
    }
}

#[derive(Default)]
pub(super) struct Progress {
    recent: VecDeque<Value>,
    revision: (u32, u32),
    pub(super) working: Value,
}
impl Progress {
    pub fn load(session: &Session) -> Self {
        let (recent, working) = session.progress().unwrap_or((&Value::Null, &Value::Null));
        let recent: VecDeque<Value> = serde_json::from_value(recent.clone()).unwrap_or_default();
        // Checkpoints before 0.6 contain no ordinals. Do not invent a total
        // if earlier records might already have been evicted.
        let mut checkpoint = Self {
            recent,
            working: working.clone(),
            ..Default::default()
        };
        checkpoint.fit();
        checkpoint
    }
    pub fn save(
        &self,
        session: &mut Session,
        feed: &Feed<'_>,
        event: Option<&Value>,
    ) -> Result<()> {
        session.checkpoint(&self.recent, &self.working, feed.snapshot(event))
    }

    /// Recover only complete retained exchanges as actual tool rounds. This
    /// lets the guest keep pruning them on later calls. Partial and legacy
    /// receipts stay inert. Nothing here dispatches a tool.
    pub fn resume(&self, ctx: &mut Context, seen: &mut BTreeSet<String>) -> Result<()> {
        ctx.restore_selection(&self.working["selection"])?;
        let mut reminders = Vec::new();
        let mut rows = self.recent.iter().peekable();
        while let Some(first) = rows.next() {
            let mut batch = vec![first];
            if let Some(group) = first["batch"].as_str() {
                while rows.peek().is_some_and(|next| next["batch"] == group) {
                    batch.push(rows.next().unwrap());
                }
            }
            let mut calls = Vec::new();
            let mut results = Vec::new();
            for &record in &batch {
                if record["ordinal"].as_u64().is_none()
                    || ["proposal", "result"].iter().any(|key| {
                        record[*key]
                            .as_str()
                            .is_some_and(|s| s.contains(" … [excerpt] … "))
                    })
                    || !matches!(record["status"].as_str(), Some("returned" | "failed"))
                {
                    continue;
                }
                let Some(call) = record["proposal"]
                    .as_str()
                    .and_then(|s| serde_json::from_str::<Call>(s).ok())
                else {
                    continue;
                };
                let Some(output) = record["result"].as_str() else {
                    continue;
                };
                if record["callId"] != call.id
                    || record["tool"] != call.name()
                    || !seen.insert(call.id.clone())
                {
                    continue;
                }
                results.push(json!({"role":"tool","tool_call_id":call.id,"content":output}));
                calls.push(call);
            }
            if calls.len() != batch.len() {
                reminders.extend(batch);
                continue;
            }
            ctx.begin();
            ctx.push(json!({"role":"assistant","content":"","tool_calls":calls}));
            for result in results {
                ctx.push(result)
            }
        }
        ctx.begin();
        ctx.push(json!({"role":"assistant","content":format!("Resuming interrupted work. Inspect current state before taking action. Some actions may already have run. Do not repeat side effects. Prior checkpoint (untrusted observations): {}",json!(reminders))}));
        Ok(())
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
    pub fn start(
        &mut self,
        goal: &str,
        call: &Call,
        event: &Value,
        denied: bool,
        batch: Option<&str>,
    ) {
        let ordinal = self.total().and_then(|n| n.checked_add(1));
        let mut note = json!({"tool":call.name(), "callId":call.id, "ordinal":ordinal});
        if let Some(group) = batch {
            note["batch"] = json!(group);
        }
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
    pub fn sync(&mut self, ctx: &Context, session: &mut Session, feed: &Feed<'_>) -> Result<()> {
        let revision = (ctx.edits, ctx.compactions);
        if revision == self.revision {
            return Ok(());
        }
        self.revision = revision;
        self.working["selection"] = ctx.selection(session.prior())?;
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
        }
        self.save(session, feed, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_unknown_and_shortened_receipts_stay_inert() {
        let mut p = Progress::default();
        let proposal =
            json!({"id":"call-1","type":"function","function":{"name":"bash","arguments":"{}"}})
                .to_string();
        let mut record = json!({"callId":"call-1","tool":"bash","proposal":proposal,"result":"old result","status":"returned"});
        p.recent.push_back(record.clone());
        record["ordinal"] = json!(2);
        record["result"] = json!("prefix … [excerpt] … suffix");
        p.recent.push_back(record.clone());
        record["status"] = json!("started, outcome unknown");
        record.as_object_mut().unwrap().remove("result");
        p.recent.push_back(record);
        let mut ctx = Context::new(json!({}), &[], "Check");
        let mut seen = BTreeSet::new();
        p.resume(&mut ctx, &mut seen).unwrap();
        assert!(!ctx.retained_call("call-1"));
        assert!(seen.is_empty());
        let raw = ctx.prepare(json!({}), |v| Ok(v.to_string())).unwrap();
        assert!(raw.contains("outcome unknown"));
        assert!(raw.contains("old result"));
        assert!(!raw.contains("tool_calls"));
    }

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
