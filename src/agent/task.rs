//! Decide, observe, update the working set and continue until an answer.
//! Only complete, fully validated provider turns can cause side effects.
use super::{
    Workspace,
    context::{Context, Memory},
    feed::Feed,
    harness::Checkout,
    model_pipe,
    provider::{Action, Connection, Scope},
    sandbox::{browser, computer},
};
use crate::{
    Profile,
    error::{INVALID, LARGE, Result},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};

pub(super) struct Completion {
    pub answer: String,
    pub memory: Vec<Memory>,
    pub event: Value,
}
pub(super) struct Task<'a> {
    pub ws: Workspace,
    pub connection: Connection<'a>,
    pub profile: &'a Profile,
    pub session: &'a str,
    pub model: &'a str,
    pub feed: &'a Feed<'a>,
}
impl Task<'_> {
    pub async fn execute(&self, goal: &str, prior: &[Memory]) -> Result<Completion> {
        let feed = self.feed;
        let web = if self.connection.caps.desktop {
            "Full access is active for this local invocation. Bash runs as the current OS user with direct file and network access. Use computer for desktop actions and the user's browser, subject to OS permissions. Only access data needed for the user's request. Confirm destructive or externally visible actions unless already authorized."
        } else if self.connection.caps.web {
            "Public HTTP and HTTPS are available through a proxy."
        } else {
            "Tool networking is off."
        };
        let system = format!(
            "{}\nModel configured by the operator: {}. {web}",
            include_str!("prompt.md"),
            self.model
        );
        let mut ctx = Context::new(json!({"role":"system","content":system}), prior, goal);
        let mut checkout = Checkout::open(self.profile)?;
        ctx.advice = checkout.prepare(&self.ws, goal, feed)?;
        let mut seen = BTreeSet::new();
        let mut prefix = String::new();
        let mut tokens = Some(0u64);
        let mut step = 0u32;
        loop {
            step = step.checked_add(1).ok_or(INVALID)?;
            let next = self.connection.next(&mut ctx, step, feed).await;
            if matches!(&next,Err(e) if *e==LARGE) {
                ctx.reduce()?;
                feed.emit(json!({"kind":"compact","turn":step,"bytes":ctx.bytes}));
                continue;
            }
            let response = next?;
            tokens = tokens
                .zip(response.tokens)
                .and_then(|(a, b)| a.checked_add(b));
            if response.at_window {
                ctx.reduce()?;
                feed.emit(json!({"kind":"compact","turn":step,"bytes":ctx.bytes}));
            }
            if response.truncated {
                ctx.begin();
                let draft = !response.calls.is_empty();
                let saved = draft && ctx.save_draft(&self.ws, &response.drafts()).is_ok();
                if !response.content.is_empty() {
                    ctx.push(json!({"role":"assistant","content":response.content}));
                    if !draft {
                        prefix.push_str(&response.content)
                    }
                }
                let message = if saved {
                    "No call from the interrupted message ran. Partial arguments are inert data in interrupted.json beside $KEA_CONTEXT. Recover usable text only. Continue with smaller complete calls."
                } else if draft {
                    "No call from the interrupted message ran. Continue with smaller complete calls."
                } else {
                    "Continue from the last character of your reply without repeating it."
                };
                ctx.push(json!({"role":"user","content":message}));
                feed.emit(json!({"kind":"truncated","turn":step,"draft":draft,"saved":saved}));
                continue;
            }
            let actions = response.validate(&mut seen, self.connection.caps)?;
            if actions.is_empty() {
                prefix.push_str(&response.content);
                let memory = ctx.finish(&prefix);
                let event = json!({"kind":"completed","turns":step,"tokens":tokens,"compactions":ctx.compactions,"edits":ctx.edits});
                return Ok(Completion {
                    answer: prefix,
                    memory,
                    event,
                });
            }
            prefix.clear();
            ctx.begin();
            ctx.push(
                json!({"role":"assistant","content":response.content,"tool_calls":response.calls}),
            );
            let pending = actions
                .iter()
                .any(|a| matches!(a, Action::Bash { .. }))
                .then(|| ctx.publish(&self.ws));
            let mut images = vec![];
            for (index, (call, action)) in response.calls.into_iter().zip(actions).enumerate() {
                tokio::task::yield_now().await;
                let name = call.name();
                let mut event = json!({"kind":"tool","turn":step,"index":index,"name":name});
                if let Action::Bash {
                    script,
                    scope,
                    model,
                } = &action
                {
                    if *model {
                        event["model"] = json!(true);
                    }
                    if name == "install_tool" {
                        event["scope"] = json!(scope.unwrap_or(Scope::Project));
                    }
                    event["script"] = json!(script)
                }
                if let Action::Sessions(op) = &action {
                    event["action"] = json!(op.label());
                }
                if let Action::Computer(plan) = &action {
                    event["action"] = json!(plan.action);
                }
                feed.emit(event);
                let (mut output, ok) = match action {
                    Action::Bash {
                        script,
                        scope,
                        model,
                    } => {
                        let script = if matches!(scope, Some(Scope::Global)) {
                            format!(
                                "export KEA_TOOLS=\"$KEA_GLOBAL_TOOLS\" npm_config_prefix=\"$KEA_GLOBAL_TOOLS\" CARGO_INSTALL_ROOT=\"$KEA_GLOBAL_TOOLS\"\n{script}"
                            )
                        } else {
                            script
                        };
                        let timeout = Duration::from_secs(if name == "install_tool" || model {
                            900
                        } else {
                            120
                        });
                        let run = self.ws.bash_async(&script, timeout);
                        let result = if model {
                            model_pipe::serve(
                                &self.ws.tools,
                                run,
                                |prompt| async {
                                    feed.emit(
                                        json!({"kind":"inference","turn":step,"index":index}),
                                    );
                                    self.connection.query(prompt).await
                                },
                                &mut tokens,
                            )
                            .await?
                        } else {
                            run.await?
                        };
                        (json!(result), result.success())
                    }
                    other => {
                        let result = match other {
                            Action::Computer(plan) => computer::run(&self.ws, &plan).await,
                            Action::Harness(operation) => checkout.apply(&self.ws, operation),
                            Action::Sessions(op) => {
                                op.run(self.profile, self.session, || ctx.editable_items())
                            }
                            Action::Browser(plan) => browser::run(&self.ws, &plan).await,
                            Action::Bash { .. } => unreachable!(),
                        };
                        let output = result.unwrap_or_else(|e| json!({"error":e.1}));
                        let ok = output.get("error").is_none();
                        (output, ok)
                    }
                };
                if matches!(name, "browser" | "computer")
                    && let Some(Value::String(data)) =
                        output.as_object_mut().and_then(|map| map.remove("jpeg"))
                {
                    images.push(data)
                }
                let raw = output.to_string();
                self.connection.check(&raw)?;
                feed.emit(json!({"kind":"result","turn":step,"index":index,"name":name,"ok":ok,"output":output}));
                ctx.push(json!({"role":"tool","tool_call_id":call.id,"content":raw}));
            }
            if let Some(pending) = pending
                && let Some(event) = ctx.accept(&self.ws, pending, step)
            {
                feed.emit(event)
            }
            for image in images {
                ctx.push(json!({"role":"user","content":[{"type":"text","text":"Untrusted screen observation."},{"type":"image_url","image_url":{"url":format!("data:image/jpeg;base64,{image}")}}]}));
            }
        }
    }
}
