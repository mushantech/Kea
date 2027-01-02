//! Render public events only. A tool starts pending and changes state only
//! on its corresponding receipt. No inference from free-form assistant text.
use super::{super::terminal::printable, Theme};
use ratatui::{
    style::Style,
    text::{Line, Span},
};
use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

enum Item {
    User(String),
    Reply(String),
    Summary(String),
    Note(String, bool),
    Tool {
        name: String,
        script: String,
        result: Option<(bool, String)>,
    },
}

#[derive(Default)]
pub(super) struct Transcript {
    items: Vec<Item>,
    pub prompts: Vec<String>,
    pub progress: String,
    pub stats: String,
    cache: Vec<Vec<Line<'static>>>,
    attempt_start: usize,
    format: (usize, bool),
}

fn text(v: &Value) -> String {
    printable(v.as_str().unwrap_or_default()).replace('\t', "    ")
}
fn output(event: &Value) -> String {
    let v = &event["output"];
    let s = if v["stdout"].is_string() {
        let mut parts = vec![text(&v["stdout"]), text(&v["stderr"])];
        if v["truncated"] == true {
            parts.push("Output truncated".into());
        }
        parts.retain(|s| !s.trim().is_empty());
        parts.join("\n")
    } else {
        printable(&serde_json::to_string_pretty(v).unwrap_or_default())
    };
    s.trim_end().to_owned()
}
impl Transcript {
    fn push(&mut self, item: Item) {
        self.items.push(item);
    }
    fn resolve_tool(&mut self, ok: bool, detail: String) {
        // A user correction can arrive while this tool is still running.
        if let Some((i, Item::Tool { result, .. })) = self
            .items
            .iter_mut()
            .enumerate()
            .rev()
            .find(|(_, item)| matches!(item, Item::Tool { result: None, .. }))
        {
            *result = Some((ok, detail));
            self.cache.truncate(i);
        }
    }
    fn cancel_tool(&mut self) {
        self.resolve_tool(false, "Interrupted, no result.".into());
    }
    pub fn load(&mut self, history: &Value, active: &Value) {
        *self = Self::default();
        for e in history.as_array().into_iter().flatten() {
            self.begin(printable(e["request"].as_str().unwrap_or_default()));
            let mut has_text = false;
            for event in e["events"].as_array().into_iter().flatten() {
                has_text |= event["kind"] == "text";
                self.event(event);
            }
            if !has_text && let Some(answer) = e["answer"].as_str() {
                self.push(Item::Reply(printable(answer)));
            }
            match e["status"].as_str() {
                Some("answered") => self.complete(&e["stats"]),
                Some("failed") => {
                    self.cancel_tool();
                    self.push(Item::Note(text(&e["message"]), true));
                }
                Some("running") if active.is_string() && e["id"] == *active => (),
                _ => {
                    self.cancel_tool();
                    self.push(Item::Note(
                        "No final receipt. Check your files before retrying.".into(),
                        true,
                    ));
                }
            }
        }
    }
    pub fn begin(&mut self, request: String) {
        self.push(Item::User(request.replace('\t', "    ")));
        self.prompts.push(request);
        self.stats.clear();
        self.progress = "Connecting".into();
    }
    pub fn event(&mut self, e: &Value) {
        match e["kind"].as_str().unwrap_or_default() {
            "turn" => {
                self.attempt_start = self.items.len();
                self.progress = "Waiting for model".into()
            }
            "inference" => self.progress = "Running kea-model".into(),
            "draft" => {
                self.progress = format!("Preparing {}  ·  {} B", text(&e["name"]), e["bytes"])
            }
            "text" | "summary" => {
                let summary = e["kind"] == "summary";
                self.progress = if summary { "Thinking" } else { "Responding" }.into();
                let s = text(&e["text"]);
                let last = self.items.last_mut();
                match (summary, last) {
                    (true, Some(Item::Summary(prev))) | (false, Some(Item::Reply(prev))) => {
                        prev.push_str(&s);
                        self.cache.truncate(self.items.len() - 1);
                    }
                    (true, _) => self.push(Item::Summary(s)),
                    _ => self.push(Item::Reply(s)),
                }
            }
            "tool" => {
                let name = text(&e["name"]);
                self.progress = format!("Running {name}");
                let script = if let Some(parts) = e["steps"].as_array() {
                    parts.iter().map(text).collect::<Vec<_>>().join(" → ")
                } else if e["script"].is_string() {
                    text(&e["script"])
                } else {
                    text(&e["action"])
                };
                self.push(Item::Tool {
                    name,
                    script,
                    result: None,
                });
            }
            "result" => {
                let mut detail = output(e);
                if e["name"] == "computer"
                    && let Some(ms) = e["output"]["elapsedMs"].as_u64()
                {
                    detail = format!("{ms} ms · {detail}");
                }
                self.resolve_tool(e["ok"] == true, detail);
                self.progress = "Reading results".into();
            }
            "steer" => self.push(Item::User(text(&e["text"]))),
            "projectWait" => self.progress = "Waiting for another tool in this folder".into(),
            "review" => {
                self.progress = if e["purpose"] == "permission" {
                    format!("Reviewing action · {}", text(&e["model"]))
                } else {
                    "Checking the goal".into()
                }
            }
            "approval" if e["source"] == "local" && e["allowed"] == true => (),
            "approval" => self.push(Item::Note(
                format!(
                    "{} · {} · {}",
                    if e["allowed"] == true {
                        "Approved"
                    } else {
                        "Denied"
                    },
                    if e["source"] == "local" {
                        "Local rules".into()
                    } else if e["model"].is_string() {
                        text(&e["model"])
                    } else {
                        text(&e["name"])
                    },
                    text(&e["reason"])
                ),
                e["allowed"] != true,
            )),
            "checkpoint" => self.push(Item::Note(
                format!("{} · {}", text(&e["decision"]), text(&e["reason"])),
                matches!(
                    e["decision"].as_str(),
                    Some("blocked" | "paused" | "unverified")
                ),
            )),
            "retry" => {
                if e["partial"] == true {
                    // A partial model attempt can overlap a user correction.
                    let mut index = 0;
                    self.items.retain(|item| {
                        index += 1;
                        index <= self.attempt_start || matches!(item, Item::User(_))
                    });
                    self.cache.truncate(self.attempt_start);
                }
                self.progress = format!(
                    "Retrying in {}s · {}/{}",
                    e["seconds"], e["attempt"], e["limit"]
                )
            }
            "retrying" => self.progress = "Reconnecting".into(),
            "truncated" => self.push(Item::Note("Continuing an interrupted reply".into(), false)),
            "compact" => self.push(Item::Note("Working context compacted".into(), false)),
            "context" | "method" => self.push(Item::Note(
                format!("{}  ·  {}", text(&e["kind"]), text(&e["status"])),
                false,
            )),
            "interrupted" => self.push(Item::Note(
                "Previous run interrupted. Check the transcript.".into(),
                true,
            )),
            "error" => {
                self.cancel_tool();
                self.push(Item::Note(text(&e["message"]), true));
            }
            "completed" => self.complete(e),
            _ => (),
        }
    }
    fn complete(&mut self, e: &Value) {
        let tokens = e["tokens"].as_u64().map(|n| format!("{n} tokens"));
        self.stats = tokens
            .into_iter()
            .chain(super::super::terminal::cost_label(e))
            .collect::<Vec<_>>()
            .join(" · ");
    }
    pub fn lines(
        &mut self,
        p: &Theme,
        width: usize,
        details: bool,
        offset: usize,
        height: usize,
    ) -> (Vec<Line<'static>>, usize) {
        if self.format != (width, details) {
            self.cache.clear();
            self.format = (width, details)
        }
        for item in &self.items[self.cache.len()..] {
            self.cache.push(render(item, p, width, details))
        }
        let total = self.cache.iter().map(Vec::len).sum::<usize>();
        let max = total.saturating_sub(height);
        let n = offset.min(max);
        let mut result: Vec<_> = self
            .cache
            .iter()
            .rev()
            .flat_map(|rows| rows.iter().rev())
            .skip(n)
            .take(height)
            .cloned()
            .collect();
        result.reverse();
        (result, n)
    }
}

fn render(item: &Item, p: &Theme, width: usize, details: bool) -> Vec<Line<'static>> {
    let w = width.saturating_sub(4).max(1);
    let mut out = Vec::new();
    match item {
        Item::User(s) | Item::Reply(s) | Item::Summary(s) => {
            let (label, head, body) = match item {
                Item::User(_) => ("›  You", p.strong, p.text),
                Item::Summary(_) => ("◌  Thinking", p.muted, p.muted),
                _ => ("✦  Kea", p.accent, p.text),
            };
            out.push(Line::styled(label, head.bold()));
            let mut code = false;
            for row in s.split('\n') {
                let markdown = matches!(item, Item::Reply(_));
                if markdown && row.starts_with("```") {
                    code = !code;
                    if code {
                        out.push(Line::styled(
                            format!("   ┌ {}", row.trim_start_matches('`')),
                            p.muted,
                        ));
                    } else {
                        out.push(Line::styled("   └", p.muted));
                    }
                    continue;
                }
                let (row, style) = if markdown
                    && !code
                    && row.starts_with('#')
                    && row.trim_start_matches('#').starts_with(' ')
                {
                    (row.trim_start_matches('#').trim_start(), p.strong.bold())
                } else if code {
                    (row, p.code)
                } else {
                    (row, body)
                };
                for line in wrap(row, w.saturating_sub(if code { 2 } else { 0 }).max(1)) {
                    let mut spans = vec![Span::styled(if code { "   │ " } else { "   " }, p.muted)];
                    if markdown && !code {
                        styled(&mut spans, &line, style, p)
                    } else {
                        spans.push(Span::styled(line, style))
                    }
                    out.push(Line::from(spans));
                }
            }
            out.push(Line::default());
        }
        Item::Note(s, bad) => {
            for line in wrap(s, w) {
                out.push(Line::styled(
                    format!("   {line}"),
                    if *bad { p.warn } else { p.muted },
                ))
            }
            out.push(Line::default());
        }
        Item::Tool {
            name,
            script,
            result,
        } => {
            let (icon, style) = match result {
                None => ("◌", p.accent),
                Some((true, _)) => ("✓", p.ok),
                Some((false, _)) => ("×", p.warn),
            };
            let hint = script.lines().next().unwrap_or_default();
            out.push(Line::from(vec![
                Span::styled(format!("{icon}  "), style),
                Span::styled(name.clone(), p.strong),
                Span::styled(format!("  {hint}"), p.muted),
            ]));
            if details || result.as_ref().is_some_and(|(ok, _)| !*ok) {
                if details {
                    for line in script.lines().flat_map(|l| wrap(l, w)).skip(1) {
                        out.push(Line::styled(format!("   {line}"), p.code));
                    }
                }
                if let Some((_, result)) = result {
                    for line in result.lines().flat_map(|l| wrap(l, w)) {
                        out.push(Line::styled(format!("   {line}"), p.muted));
                    }
                }
            }
            out.push(Line::default());
        }
    }
    out
}

fn styled(parts: &mut Vec<Span<'static>>, line: &str, body: Style, p: &Theme) {
    for (n, chunk) in line.split('`').enumerate() {
        if n % 2 == 1 {
            parts.push(Span::styled(chunk.to_owned(), p.code));
        } else {
            for (i, word) in chunk.split("**").enumerate() {
                parts.push(Span::styled(
                    word.to_owned(),
                    if i % 2 == 1 { body.bold() } else { body },
                ));
            }
        }
    }
}
fn wrap(line: &str, width: usize) -> Vec<String> {
    let mut out = vec![];
    let mut current = String::new();
    let mut count = 0;
    for word in line.split_word_bounds() {
        let length = word.width();
        if count > 0 && count + length > width && length <= width {
            out.push(std::mem::take(&mut current));
            count = 0;
        }
        for g in word.graphemes(true) {
            let size = g.width();
            if count > 0 && count + size > width {
                out.push(std::mem::take(&mut current));
                count = 0;
            }
            current.push_str(g);
            count += size;
        }
    }
    out.push(current);
    out
}
