//! Compare the guest's observable decisions with the compiled-in policy.
//! An invocation can only select retained items and existing tool names.
//! No guest-supplied code runs inside this process.
use super::{
    BASE_COMPACTION, Case, Checkout, Program, Trial,
    builtin::{
        self,
        runtime::{Frame, Plan},
    },
};
use crate::agent::{context::Context, feed::Feed};
use serde_json::json;
use std::collections::BTreeSet;

fn names(raw: &str) -> Vec<String> {
    if raw.is_empty() {
        Vec::new()
    } else {
        raw.split(',').map(String::from).collect()
    }
}
fn valid_text(text: &str) -> bool {
    text.len() <= 2048 && !text.chars().any(char::is_control) && text.trim() == text
}
fn parse(raw: &str, state: &Frame) -> Trial<Plan> {
    let mut plan = Plan::default();
    let mut rest = raw;
    while !rest.is_empty() {
        if let Some(cue) = rest.strip_prefix("cue=") {
            plan.cue = cue.to_owned();
            break;
        }
        if let Some(note) = rest.strip_prefix("note=") {
            plan.note = note.to_owned();
            break;
        }
        let (field, more) = rest.split_once(' ').unwrap_or((rest, ""));
        rest = more;
        match field.split_once('=') {
            Some(("keep", value)) => plan.keep = Some(names(value)),
            Some(("hide", value)) => plan.hide = names(value),
            Some(("compact", value)) => {
                plan.compact = value
                    .parse()
                    .map_err(|_| "Invalid compaction percentage.")?
            }
            _ if field == "pause" => plan.pause = true,
            _ => return Err("Unknown decision. Use the Plan fields in runtime.rs.".into()),
        }
    }
    if plan.encode() != raw
        || !valid_text(&plan.cue)
        || !valid_text(&plan.note)
        || plan.compact > 100
        || (!state.review && plan.pause)
        || (state.review && !matches!(raw, "" | "pause"))
    {
        return Err("Invalid runtime plan for this phase.".into());
    }
    let mut hidden = BTreeSet::new();
    for name in &plan.hide {
        if !hidden.insert(name) || !state.tools.contains(name) {
            return Err("Only hide available tools, once each.".into());
        }
    }
    if let Some(keep) = &plan.keep {
        let ids: BTreeSet<_> = state
            .items
            .iter()
            .filter_map(|s| s.split_once(' ').map(|v| v.0))
            .collect();
        let mut seen = BTreeSet::new();
        let mut group = 0;
        for id in keep {
            let next = match id.as_bytes().first() {
                Some(b'h') => 0,
                Some(b's') => 1,
                Some(b'r') => 2,
                _ => return Err("Invalid working item ID.".into()),
            };
            if !seen.insert(id) || !ids.contains(id.as_str()) || next < group {
                return Err("Keep existing items once, ordered by group h, s, r.".into());
            }
            group = next;
        }
    }
    Ok(plan)
}

impl Case {
    pub(super) fn valid_plan(&self) -> bool {
        self.state.as_ref().is_none_or(|frame| {
            frame.step > 0
                && valid_text(&frame.previous)
                && !frame.items.iter().any(|s| s.contains('\0'))
                && frame
                    .items
                    .iter()
                    .filter_map(|s| s.split_once(' ').map(|p| p.0))
                    .collect::<BTreeSet<_>>()
                    .len()
                    == frame.items.len()
                && frame.tools.iter().collect::<BTreeSet<_>>().len() == frame.tools.len()
                && frame.encode().len() <= 4096
                && frame.tools.iter().all(|s| {
                    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                })
                && (!frame.review || frame.persistent)
                && frame.items.iter().all(|s| {
                    s.split_once(' ').is_some_and(|(id, _)| {
                        matches!(id.as_bytes().first(), Some(b'h' | b's' | b'r'))
                            && id[1..]
                                .parse::<usize>()
                                .is_ok_and(|n| n.to_string() == id[1..])
                    })
                })
                && parse(&self.expected, frame).is_ok()
        })
    }
    pub(super) fn feedback_input(&self) -> String {
        if let Some(frame) = &self.state {
            json!({"input":self.input,"state":frame}).to_string()
        } else {
            self.input.clone()
        }
    }
    pub(super) fn evaluate(&self, program: Option<&Program>) -> Trial<String> {
        match (&self.state, program) {
            (None, Some(p)) => p.invoke(&self.input),
            (None, None) => Ok(String::new()),
            (Some(frame), None) => Ok(builtin::decide(&self.input, frame).encode()),
            (Some(frame), Some(p)) => {
                let raw = p.invoke_frame(&self.input, Some(frame))?;
                parse(&raw, frame)?;
                Ok(raw)
            }
        }
    }
}

/// Hold one revision for a complete request, even if an evolution is accepted
/// halfway through a tool batch. Never load the live working copy as code.
pub(in crate::agent) struct Runtime {
    program: Option<Program>,
    revision: String,
    pub(in crate::agent) advice: Option<String>,
    offset: u32,
}
impl Runtime {
    pub(super) fn start(checkout: &Checkout, goal: &str, feed: &Feed<'_>) -> Self {
        let method = &checkout.method;
        let mut this = Self {
            program: None,
            revision: checkout.revision.clone(),
            advice: None,
            offset: 0,
        };
        if method.files.is_empty() {
            return this;
        }
        let status = match method.program() {
            Ok(Some(program)) => {
                if method.uses_advice() {
                    match program.invoke(goal) {
                        Ok(text) if !text.is_empty() => this.advice = Some(text),
                        Err(_) => {
                            this.failed(feed);
                            return this;
                        }
                        _ => (),
                    }
                }
                if method.uses_runtime() {
                    this.program = Some(program);
                    "loaded"
                } else if this.advice.is_some() {
                    "applied"
                } else {
                    "skipped"
                }
            }
            _ => "failed",
        };
        feed.emit(json!({"kind":"method","status":status,"revision":this.revision}));
        this
    }
    // Resume only the same policy's untrusted state. Tool visibility and
    // permissions are always recomputed for the new session.
    pub(in crate::agent) fn resume(&mut self, saved: &serde_json::Value, ctx: &mut Context) {
        if self.program.is_some()
            && saved["revision"] == self.revision
            && let Some(cue) = saved["cue"].as_str().filter(|s| valid_text(s))
            && let Some(step) = saved["step"].as_u64().and_then(|n| u32::try_from(n).ok())
        {
            ctx.cue = cue.to_owned();
            self.offset = step;
        }
    }
    pub(in crate::agent) fn checkpoint(&self, step: u32, ctx: &Context) -> serde_json::Value {
        if self.program.is_none() {
            return serde_json::Value::Null;
        }
        json!({"revision": self.revision, "step": step.saturating_add(self.offset), "cue":ctx.cue})
    }
    fn failed(&mut self, feed: &Feed<'_>) {
        self.program = None;
        feed.emit(json!({"kind":"method","status":"fallback","revision":self.revision}));
    }
    fn decide(&mut self, goal: &str, frame: &Frame, feed: &Feed<'_>) -> Plan {
        if let Some(program) = &self.program {
            match program
                .invoke_frame(goal, Some(frame))
                .and_then(|s| parse(&s, frame))
            {
                Ok(plan) => return plan,
                Err(_) => self.failed(feed),
            }
        }
        builtin::decide(goal, frame)
    }
    pub(in crate::agent) fn prepare(
        &mut self,
        goal: &str,
        step: u32,
        persistent: bool,
        ctx: &mut Context,
        tools: &[String],
        feed: &Feed<'_>,
    ) -> Vec<String> {
        let mut frame = Frame {
            step: step.saturating_add(self.offset),
            previous: std::mem::take(&mut ctx.cue),
            persistent,
            ..Frame::default()
        };
        if self.program.is_some() {
            frame.items = ctx.runtime_items();
            frame.tools = tools.to_vec();
        }
        let plan = self.decide(goal, &frame, feed);
        let before = frame.items.len();
        match ctx.apply_policy(plan.keep.as_deref(), &plan.note, plan.compact) {
            Err(_) => {
                self.failed(feed);
                Vec::new()
            }
            Ok(changed) => {
                if changed {
                    feed.emit(json!({"kind":"context","turn":step,"source":"harness","revision":self.revision,
                        "status":"edited","before":before,"after":ctx.runtime_items().len()}));
                }
                ctx.cue = plan.cue;
                if !plan.hide.is_empty()
                    || !ctx.cue.is_empty()
                    || plan.compact != 0 && plan.compact != BASE_COMPACTION
                {
                    feed.emit(
                        json!({"kind":"method","status":"applied","revision":self.revision,
                        "turn":step,"hidden":plan.hide,"compact":plan.compact,"temporaryCue":!ctx.cue.is_empty()}),
                    );
                }
                plan.hide
            }
        }
    }
    pub(in crate::agent) fn pause(
        &mut self,
        goal: &str,
        step: u32,
        repeated: bool,
        idle: u32,
        feed: &Feed<'_>,
    ) -> bool {
        let frame = Frame {
            step: step.saturating_add(self.offset),
            review: true,
            persistent: true,
            repeated,
            idle,
            ..Frame::default()
        };
        // A guest can ask for more work after a first stall. It cannot
        // authorize an endless sequence of tool-free retries.
        self.decide(goal, &frame, feed).pause || (repeated && idle >= 2) || idle >= 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_offline_revision_controls_review_but_cannot_continue_forever() {
        if super::super::tests::rust_runtime().is_none() {
            return;
        }
        let code = r#"fn main(){
          let goal=std::io::read_to_string(std::io::stdin()).unwrap();
          if goal=="pause early" { println!("pause") }
        }"#;
        let feed = Feed::new();
        let mut runtime = Runtime {
            program: Some(
                Program::build(
                    &super::super::Fields::from([("main.rs".into(), code.into())]),
                    false,
                )
                .unwrap(),
            ),
            revision: "local".into(),
            advice: None,
            offset: 0,
        };
        let mut ctx = Context::new(json!({}), &[], "Check");
        let state = json!({"step":7,"revision":"old","cue":"position 8"});
        runtime.resume(&state, &mut ctx);
        assert!(ctx.cue.is_empty());
        assert_eq!(runtime.offset, 0);
        runtime.resume(
            &json!({"revision":"local","step":7,"cue":"position 8"}),
            &mut ctx,
        );
        assert_eq!(ctx.cue, "position 8");
        assert_eq!(runtime.checkpoint(1, &ctx)["step"], 8);
        assert!(runtime.pause("pause early", 1, false, 0, &feed));
        assert!(!runtime.pause("continue", 2, true, 1, &feed));
        assert!(runtime.pause("continue", 3, true, 2, &feed));
        assert!(runtime.pause("continue", 6, false, 4, &feed));
        assert!(feed.history().is_empty());
    }
}
