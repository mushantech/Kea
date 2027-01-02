//! Compatible Chat Completions. Join fragments by index, ignore private
//! reasoning fields and require a terminal frame before dispatching tools.
use super::{Call, Feed, INVALID_TURN, NETWORK, Result, Turn, Value, json, safe_end};
use crate::agent::context::HARD;
use reqwest::header::CONTENT_TYPE;

#[derive(Default)]
struct Decoder {
    buffer: Vec<u8>,
    bytes: usize,
    text: String,
    sent: usize,
    calls: Vec<Call>,
    reason: Option<String>,
    tokens: Option<(u64, u64)>,
    done: bool,
}
struct Sink<'a> {
    key: &'a str,
    step: u32,
    feed: &'a Feed<'a>,
}
impl Decoder {
    fn packet(&mut self, packet: Value, sink: &Sink<'_>, stream: bool) -> Result<()> {
        if !packet["error"].is_null() {
            return Err(super::retry::stream_error(&packet));
        }
        if self.done {
            return Err(INVALID_TURN);
        }
        if let Some((input, output)) = packet["usage"]["prompt_tokens"]
            .as_u64()
            .zip(packet["usage"]["completion_tokens"].as_u64())
        {
            self.tokens = Some((input, output));
        }
        let choices = packet["choices"].as_array().ok_or(INVALID_TURN)?;
        if choices.is_empty() && packet["usage"].is_object() {
            return Ok(());
        }
        if self.reason.is_some() || choices.len() != 1 {
            return Err(INVALID_TURN);
        }
        let choice = &choices[0];
        let delta = &choice[if stream { "delta" } else { "message" }];
        if !delta.is_object() || delta["role"].as_str().is_some_and(|s| s != "assistant") {
            return Err(INVALID_TURN);
        }
        if !delta["content"].is_null() {
            self.text
                .push_str(delta["content"].as_str().ok_or(INVALID_TURN)?);
            self.emit(sink, false)?;
        }
        if !delta["tool_calls"].is_null() {
            for (n, fragment) in delta["tool_calls"]
                .as_array()
                .ok_or(INVALID_TURN)?
                .iter()
                .enumerate()
            {
                let index = if stream {
                    usize::try_from(fragment["index"].as_u64().ok_or(INVALID_TURN)?)
                        .map_err(|_| INVALID_TURN)?
                } else {
                    n
                };
                if index == self.calls.len() {
                    self.calls.push(Call::default())
                }
                let call = self.calls.get_mut(index).ok_or(INVALID_TURN)?;
                if let Some(id) = fragment["id"].as_str().filter(|s| !s.is_empty()) {
                    if !call.id.is_empty() && call.id != id {
                        return Err(INVALID_TURN);
                    }
                    call.id = id.into();
                }
                if let Some(kind) = fragment["type"].as_str() {
                    if kind != "function" {
                        return Err(INVALID_TURN);
                    }
                    call.kind = kind.into();
                }
                let function = &fragment["function"];
                if let Some(s) = function["name"].as_str() {
                    call.function.name.push_str(s)
                }
                if let Some(s) = function["arguments"].as_str() {
                    call.function.arguments.push_str(s)
                }
                if stream
                    && (sink.key.is_empty() || !call.name().contains(sink.key))
                    && matches!(
                        call.name(),
                        "bash" | "browser" | "install_tool" | "harness" | "computer" | "sessions"
                    )
                {
                    sink.feed.emit(json!({"kind":"draft","turn":sink.step,"index":index,"name":call.name(),"bytes":call.function.arguments.len()}));
                }
                if !function["arguments"].is_null() && !function["arguments"].is_string() {
                    return Err(INVALID_TURN);
                }
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.reason = Some(reason.into())
        }
        Ok(())
    }
    fn emit(&mut self, sink: &Sink<'_>, final_chunk: bool) -> Result<()> {
        let end = safe_end(&self.text, self.sent, sink.key)?;
        let end = if final_chunk { self.text.len() } else { end };
        if self.sent < end {
            sink.feed
                .emit(json!({"kind":"text","turn":sink.step,"text":&self.text[self.sent..end]}));
            self.sent = end;
        }
        Ok(())
    }
    fn feed(&mut self, bytes: &[u8], sink: &Sink<'_>) -> Result<()> {
        self.bytes += bytes.len();
        if self.bytes > HARD {
            return Err(INVALID_TURN);
        }
        self.buffer.extend_from_slice(bytes);
        let mut cursor = 0;
        while let Some(i) = self.buffer[cursor..].iter().position(|b| *b == b'\n') {
            let line = std::str::from_utf8(&self.buffer[cursor..cursor + i])
                .map_err(|_| INVALID_TURN)?
                .trim();
            cursor += i + 1;
            if line.is_empty() || line.starts_with(':') || line.starts_with("event:") {
                continue;
            }
            let raw = line.strip_prefix("data:").ok_or(INVALID_TURN)?.trim();
            if raw == "[DONE]" {
                if self.done {
                    return Err(INVALID_TURN);
                }
                self.done = true;
            } else {
                self.packet(
                    serde_json::from_str(raw).map_err(|_| INVALID_TURN)?,
                    sink,
                    true,
                )?;
            }
        }
        self.buffer.drain(..cursor);
        Ok(())
    }
    fn finish(mut self, sink: &Sink<'_>) -> Result<Turn> {
        if !self.done {
            return Err(NETWORK);
        }
        if !self.buffer.iter().all(u8::is_ascii_whitespace) {
            return Err(INVALID_TURN);
        }
        let reason = self.reason.as_deref().ok_or(INVALID_TURN)?;
        let truncated = reason == "length";
        if !truncated
            && !matches!(
                (reason, self.calls.is_empty()),
                ("stop", true) | ("tool_calls", false)
            )
        {
            return Err(INVALID_TURN);
        }
        if !truncated && self.calls.is_empty() && self.text.trim().is_empty() {
            return Err(INVALID_TURN);
        }
        self.emit(sink, true)?;
        let tokens = self.tokens.map(|(input, output)| {
            sink.feed
                .emit(json!({"kind":"usage","turn":sink.step,"input":input,"output":output}));
            input.saturating_add(output)
        });
        Ok(Turn {
            content: self.text,
            calls: self.calls,
            truncated,
            at_window: false,
            tokens,
        })
    }
}

pub(super) async fn decode(
    mut response: reqwest::Response,
    key: &str,
    step: u32,
    feed: &Feed<'_>,
) -> Result<Turn> {
    let sink = Sink { key, step, feed };
    let mut d = Decoder::default();
    if response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|t| t.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"))
    {
        let bytes = super::limited(response, HARD).await?;
        d.packet(
            serde_json::from_slice(&bytes)
                .map_err(|e| if e.is_eof() { NETWORK } else { INVALID_TURN })?,
            &sink,
            false,
        )?;
        d.done = true;
    } else {
        while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
            d.feed(&chunk, &sink)?;
            if d.done {
                break;
            }
        }
    }
    d.finish(&sink)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stream(packets: &[Value], done: bool, feed: &Feed<'_>) -> Result<Turn> {
        let mut d = Decoder::default();
        let sink = Sink {
            key: "fixture-secret",
            step: 1,
            feed,
        };
        for packet in packets {
            for b in format!("data: {packet}\r\n\r\n").as_bytes().chunks(1) {
                d.feed(b, &sink)?
            }
        }
        if done {
            d.feed(b"data: [DONE]\n\n", &sink)?
        }
        d.finish(&sink)
    }
    fn part(delta: Value, reason: Value) -> Value {
        json!({"choices":[{"delta":delta,"finish_reason":reason}]})
    }
    #[test]
    fn never_publish_secret_or_private_reasoning() {
        let feed = Feed::new();
        let a = part(
            json!({"content":"你好 fixture-","reasoning_content":"private"}),
            Value::Null,
        );
        let b = part(json!({"content":"secret"}), json!("stop"));
        assert!(stream(&[a, b], true, &feed).is_err());
        assert_eq!(
            feed.history(),
            vec![json!({"kind":"text","turn":1,"text":"你好 "})]
        );
    }
    #[test]
    fn fragmented_tools_need_a_complete_batch() {
        let first = part(
            json!({"tool_calls":[{"index":0,"id":"a","type":"function","function":{"name":"bash","arguments":"{\"script\":"}}]}),
            Value::Null,
        );
        let end = part(
            json!({"tool_calls":[{"index":0,"function":{"arguments":"\"echo hello\"}"}}]}),
            json!("tool_calls"),
        );
        let packets = [first, end];
        assert!(stream(&packets, false, &Feed::new()).is_err());
        let t = stream(&packets, true, &Feed::new()).unwrap();
        let mut seen = Default::default();
        assert_eq!(t.validate(&mut seen, Default::default()).unwrap().len(), 1);
        assert!(t.validate(&mut seen, Default::default()).is_err());
    }
}
