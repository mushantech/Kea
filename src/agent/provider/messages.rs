//! Native Messages streaming. Only the documented public "summarized"
//! display is requested. Signatures and redacted blocks stay out of both
//! the replay and the working transcript. A partial tool is never executable.
use super::{Call, Function, INVALID_TURN, Result, Turn, Value, json};
use crate::{agent::feed::Feed, error::NETWORK};

struct Target<'a> {
    model: &'a str,
    key: &'a str,
    step: u32,
    feed: Option<&'a Feed<'a>>,
}
impl Target<'_> {
    fn emit(&self, mut event: Value) {
        if let Some(feed) = self.feed {
            event["turn"] = json!(self.step);
            feed.emit(event);
        }
    }
}

#[derive(Default)]
struct Decoder {
    buffer: Vec<u8>,
    started: bool,
    done: bool,
    index: u64,
    active: Option<&'static str>,
    text: String,
    summary: String,
    text_sent: usize,
    summary_sent: usize,
    calls: Vec<Call>,
    finish: Option<String>,
    input: Option<u64>,
    output: Option<u64>,
    read: u64,
    write: u64,
    long_write: u64,
    size: usize,
}

impl Decoder {
    fn feed(&mut self, bytes: &[u8], target: &Target<'_>) -> Result<()> {
        self.buffer.extend_from_slice(bytes);
        let mut used = 0;
        while let Some(offset) = self.buffer[used..].iter().position(|c| *c == b'\n') {
            let end = used + offset;
            let line = std::str::from_utf8(&self.buffer[used..end])
                .map_err(|_| INVALID_TURN)?
                .trim();
            used = end + 1;
            if line.is_empty() || line.starts_with(':') || line.starts_with("event:") {
                continue;
            }
            let data = line.strip_prefix("data:").ok_or(INVALID_TURN)?.trim();
            if data == "[DONE]" && self.done {
                continue;
            }
            let packet: Value = serde_json::from_str(data).map_err(|_| INVALID_TURN)?;
            self.frame(packet, target)?;
        }
        self.buffer.drain(..used);
        if self.buffer.len() > crate::agent::context::HARD {
            return Err(INVALID_TURN);
        }
        Ok(())
    }
    fn usage(&mut self, usage: &Value) {
        if let Some(n) = usage["input_tokens"].as_u64() {
            self.input = Some(n);
        }
        if let Some(n) = usage["output_tokens"].as_u64() {
            self.output = Some(n);
        }
        if let Some(read) = usage["cache_read_input_tokens"].as_u64() {
            self.read = read;
        }
        if let Some(write) = usage["cache_creation_input_tokens"].as_u64() {
            self.write = write;
        }
        if let Some(long) = usage["cache_creation"]["ephemeral_1h_input_tokens"].as_u64() {
            self.long_write = long;
        }
    }
    fn visible(
        &mut self,
        kind: &str,
        part: &str,
        target: &Target<'_>,
        complete: bool,
    ) -> Result<()> {
        self.size += part.len();
        if self.size > crate::agent::context::HARD {
            return Err(INVALID_TURN);
        }
        let (text, sent) = if kind == "summary" {
            (&mut self.summary, &mut self.summary_sent)
        } else {
            (&mut self.text, &mut self.text_sent)
        };
        text.push_str(part);
        let end = super::safe_end(text, *sent, target.key)?;
        let end = if complete { text.len() } else { end };
        if end > *sent {
            target.emit(json!({"kind":kind,"text":&text[*sent..end]}));
            *sent = end;
        }
        Ok(())
    }
    fn frame(&mut self, frame: Value, target: &Target<'_>) -> Result<()> {
        let event = frame["type"].as_str().ok_or(INVALID_TURN)?;
        if self.done {
            return Err(INVALID_TURN);
        }
        if event == "ping" {
            return Ok(());
        }
        if event == "error" {
            return Err(super::retry::stream_error(&frame));
        }
        if event == "message_start" && !self.started {
            let msg = &frame["message"];
            if msg["model"] != target.model || msg["role"] != "assistant" {
                return Err(INVALID_TURN);
            }
            self.usage(&msg["usage"]);
            self.started = true;
            return Ok(());
        }
        if !self.started
            || (event.starts_with("content_block_")
                && (frame["index"] != self.index || self.finish.is_some()))
        {
            return Err(INVALID_TURN);
        }
        match event {
            "content_block_start" if self.active.is_none() => {
                let b = &frame["content_block"];
                self.active = Some(match b["type"].as_str() {
                    Some("text") => {
                        self.visible(
                            "text",
                            b["text"].as_str().unwrap_or_default(),
                            target,
                            false,
                        )?;
                        "text"
                    }
                    Some("thinking") => {
                        self.visible(
                            "summary",
                            b["thinking"].as_str().unwrap_or_default(),
                            target,
                            false,
                        )?;
                        "summary"
                    }
                    Some("redacted_thinking") => "redacted",
                    Some("tool_use") => {
                        let id = b["id"].as_str().ok_or(INVALID_TURN)?;
                        let name = b["name"].as_str().ok_or(INVALID_TURN)?;
                        if !matches!(
                            name,
                            "bash"
                                | "browser"
                                | "install_tool"
                                | "harness"
                                | "computer"
                                | "sessions"
                        ) || (!target.key.is_empty()
                            && (id.contains(target.key) || name.contains(target.key)))
                        {
                            return Err(INVALID_TURN);
                        }
                        let arguments = if b["input"].as_object().is_some_and(|o| !o.is_empty()) {
                            b["input"].to_string()
                        } else {
                            String::new()
                        };
                        target.emit(json!({"kind":"draft","index":self.calls.len(),"name":name,"bytes":arguments.len()}));
                        self.calls.push(Call {
                            id: id.into(),
                            kind: "function".into(),
                            function: Function {
                                name: name.into(),
                                arguments,
                            },
                        });
                        "tool"
                    }
                    _ => return Err(INVALID_TURN),
                });
            }
            "content_block_delta" => {
                let delta = &frame["delta"];
                match (self.active, delta["type"].as_str()) {
                    (Some("text"), Some("text_delta")) => self.visible(
                        "text",
                        delta["text"].as_str().ok_or(INVALID_TURN)?,
                        target,
                        false,
                    )?,
                    (Some("summary"), Some("thinking_delta")) => self.visible(
                        "summary",
                        delta["thinking"].as_str().ok_or(INVALID_TURN)?,
                        target,
                        false,
                    )?,
                    (Some("summary"), Some("signature_delta")) => (),
                    (Some("tool"), Some("input_json_delta")) => {
                        let index = self.calls.len() - 1;
                        let f = &mut self.calls[index].function;
                        let part = delta["partial_json"].as_str().ok_or(INVALID_TURN)?;
                        self.size += part.len();
                        if self.size > crate::agent::context::HARD {
                            return Err(INVALID_TURN);
                        }
                        let prev = f.arguments.len();
                        f.arguments.push_str(part);
                        if prev / 512 != f.arguments.len() / 512 {
                            target.emit(json!({"kind":"draft","index":index,"bytes":f.arguments.len(),"name":f.name}));
                        }
                    }
                    _ => return Err(INVALID_TURN),
                }
            }
            "content_block_stop" => {
                if self.active.take().ok_or(INVALID_TURN)? == "tool" {
                    let f = &mut self.calls.last_mut().ok_or(INVALID_TURN)?.function;
                    if !target.key.is_empty() && f.arguments.contains(target.key) {
                        return Err(INVALID_TURN);
                    }
                    if f.arguments.is_empty() {
                        f.arguments = "{}".into();
                    }
                }
                self.index += 1;
            }
            "message_delta" if self.active.is_none() && self.finish.is_none() => {
                self.usage(&frame["usage"]);
                self.finish = frame["delta"]["stop_reason"].as_str().map(str::to_string);
            }
            "message_stop" if self.active.is_none() && self.finish.is_some() => self.done = true,
            _ => return Err(INVALID_TURN),
        }
        Ok(())
    }
    fn finish(mut self, target: &Target<'_>) -> Result<Turn> {
        if !self.done {
            return Err(NETWORK);
        }
        if !self.buffer.iter().all(u8::is_ascii_whitespace) {
            return Err(INVALID_TURN);
        }
        let stop = self.finish.as_deref().ok_or(INVALID_TURN)?;
        let at_window = stop == "model_context_window_exceeded";
        let truncated = at_window || stop == "max_tokens";
        if !truncated && !matches!(stop, "end_turn" | "stop_sequence" | "tool_use" | "refusal") {
            return Err(INVALID_TURN);
        }
        if !truncated
            && ((stop == "tool_use") == self.calls.is_empty()
                || (self.calls.is_empty() && self.text.trim().is_empty()))
        {
            return Err(INVALID_TURN);
        }
        // A key prefix can span two adjacent content blocks, not only deltas.
        self.visible("summary", "", target, true)?;
        self.visible("text", "", target, true)?;
        let usage = self.input.zip(self.output).and_then(|(raw, output)| {
            let input = raw.checked_add(self.read)?.checked_add(self.write)?;
            let record = super::Usage {
                input,
                output,
                read: self.read,
                write: self.write,
                long_write: self.long_write,
            };
            target.emit(record.event());
            Some(record)
        });
        Ok(Turn {
            truncated,
            at_window,
            content: self.text,
            calls: self.calls,
            usage,
        })
    }
}

pub(super) async fn decode(
    mut response: reqwest::Response,
    model: &str,
    key: &str,
    step: u32,
    feed: &Feed<'_>,
) -> Result<Turn> {
    let target = Target {
        model,
        key,
        step,
        feed: Some(feed),
    };
    let mut decoder = Decoder::default();
    while let Some(bytes) = response.chunk().await.map_err(|_| NETWORK)? {
        decoder.feed(&bytes, &target)?;
        if decoder.done {
            break;
        }
    }
    decoder.finish(&target)
}
#[cfg(test)]
mod tests;
