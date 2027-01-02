//! Stateless Responses transport. Partial output is display-only. Calls are
//! decoded from completed items after the terminal status is known.
use super::{Call, Feed, Function, INVALID_TURN, NETWORK, Result, Turn, Value, json, safe_end};
use crate::agent::context::HARD;
use reqwest::header::CONTENT_TYPE;
use std::collections::BTreeMap;

pub(super) fn encode(mut body: Value) -> Result<String> {
    let messages = body
        .as_object_mut()
        .and_then(|b| b.remove("messages"))
        .ok_or(INVALID_TURN)?;
    let mut input = vec![];
    for item in messages.as_array().ok_or(INVALID_TURN)? {
        match item["role"].as_str() {
            Some("system") => body["instructions"] = item["content"].clone(),
            Some("tool") => input.push(json!({"type":"function_call_output","call_id":item["tool_call_id"],"output":item["content"]})),
            Some("user" | "assistant") => {
                if let Some(text) = item["content"].as_str().filter(|s| !s.is_empty()) {
                    input.push(json!({"role":item["role"],"content":text}));
                }
                if let Some(parts) = item["content"].as_array() {
                    let mut content = vec![];
                    for part in parts {
                        match part["type"].as_str() {
                            Some("text") => content.push(json!({"type":"input_text","text":part["text"]})),
                            Some("image_url") => content.push(json!({"type":"input_image","image_url":part["image_url"]["url"]})),
                            _ => return Err(INVALID_TURN),
                        }
                    }
                    input.push(json!({"role":item["role"],"content":content}));
                }
                for call in item["tool_calls"].as_array().into_iter().flatten() {
                    let f = &call["function"];
                    input.push(json!({"type":"function_call","call_id":call["id"],"name":f["name"],"arguments":f["arguments"]}));
                }
            }
            _ => return Err(INVALID_TURN),
        }
    }
    if let Some(tools) = body.get_mut("tools").and_then(Value::as_array_mut) {
        for tool in tools {
            let mut function = tool["function"].take();
            function["type"] = json!("function");
            // Several Kea tools have optional arguments.
            function["strict"] = json!(false);
            *tool = function;
        }
    }
    body["input"] = json!(input);
    body["store"] = json!(false);
    Ok(body.to_string())
}

#[derive(Default)]
struct Decoder {
    pending: Vec<u8>,
    bytes: usize,
    text: String,
    sent: usize,
    items: BTreeMap<u64, Value>,
    terminal: Option<Value>,
}
impl Decoder {
    fn emit(&mut self, key: &str, step: u32, feed: &Feed<'_>, last: bool) -> Result<()> {
        let end = safe_end(&self.text, self.sent, key)?;
        let end = if last { self.text.len() } else { end };
        if self.sent < end {
            feed.emit(json!({"kind":"text","turn":step,"text":&self.text[self.sent..end]}));
            self.sent = end;
        }
        Ok(())
    }
    fn push(&mut self, data: &[u8], key: &str, step: u32, feed: &Feed<'_>) -> Result<()> {
        self.bytes += data.len();
        if self.bytes > HARD {
            return Err(INVALID_TURN);
        }
        self.pending.extend_from_slice(data);
        let mut cursor = 0;
        while let Some(n) = self.pending[cursor..].iter().position(|b| *b == b'\n') {
            let line = std::str::from_utf8(&self.pending[cursor..cursor + n])
                .map_err(|_| INVALID_TURN)?
                .trim();
            cursor += n + 1;
            if line.is_empty()
                || line.starts_with(':')
                || line.starts_with("event:")
                || line.starts_with("id:")
            {
                continue;
            }
            let raw = line.strip_prefix("data:").ok_or(INVALID_TURN)?.trim();
            if raw == "[DONE]" && self.terminal.is_some() {
                continue;
            }
            if self.terminal.is_some() {
                return Err(INVALID_TURN);
            }
            let mut packet: Value = serde_json::from_str(raw).map_err(|_| INVALID_TURN)?;
            match packet["type"].as_str().ok_or(INVALID_TURN)? {
                "response.output_text.delta" | "response.refusal.delta" => {
                    self.text
                        .push_str(packet["delta"].as_str().ok_or(INVALID_TURN)?);
                    self.emit(key, step, feed, false)?;
                }
                "response.output_item.done" => {
                    let index = packet["output_index"].as_u64().ok_or(INVALID_TURN)?;
                    if self.items.insert(index, packet["item"].take()).is_some() {
                        return Err(INVALID_TURN);
                    }
                }
                "response.completed" | "response.incomplete" => {
                    let status = if packet["type"] == "response.completed" {
                        "completed"
                    } else {
                        "incomplete"
                    };
                    if packet["response"]["status"] != status {
                        return Err(INVALID_TURN);
                    }
                    self.terminal = Some(packet["response"].take());
                }
                "error" => return Err(super::retry::stream_error(&packet)),
                "response.failed" => return Err(super::retry::stream_error(&packet["response"])),
                "response.cancelled" => return Err(INVALID_TURN),
                _ => (),
            }
        }
        self.pending.drain(..cursor);
        Ok(())
    }
    fn finish(mut self, key: &str, step: u32, feed: &Feed<'_>) -> Result<Turn> {
        let mut response = self.terminal.take().ok_or(NETWORK)?;
        if !response["error"].is_null() || !self.pending.iter().all(u8::is_ascii_whitespace) {
            return Err(INVALID_TURN);
        }
        let truncated = match response["status"].as_str() {
            Some("completed") => false,
            Some("incomplete")
                if response["incomplete_details"]["reason"] == "max_output_tokens" =>
            {
                true
            }
            _ => return Err(INVALID_TURN),
        };
        if response["output"].as_array().is_none_or(Vec::is_empty) && !self.items.is_empty() {
            if self.items.keys().copied().ne(0..self.items.len() as u64) {
                return Err(INVALID_TURN);
            }
            response["output"] =
                Value::Array(std::mem::take(&mut self.items).into_values().collect());
        }
        let mut calls = vec![];
        let mut text = String::new();
        for item in response["output"].as_array().ok_or(INVALID_TURN)? {
            if !truncated && !item["status"].is_null() && item["status"] != "completed" {
                return Err(INVALID_TURN);
            }
            match item["type"].as_str() {
                Some("reasoning") => (),
                Some("message") if item["role"] == "assistant" => {
                    for part in item["content"].as_array().ok_or(INVALID_TURN)? {
                        let field = match part["type"].as_str() {
                            Some("output_text") => "text",
                            Some("refusal") => "refusal",
                            _ => return Err(INVALID_TURN),
                        };
                        text.push_str(part[field].as_str().ok_or(INVALID_TURN)?);
                    }
                }
                Some("function_call") => {
                    let field =
                        |name: &str| item[name].as_str().map(String::from).ok_or(INVALID_TURN);
                    calls.push(Call {
                        id: field("call_id")?,
                        kind: "function".into(),
                        function: Function {
                            name: field("name")?,
                            arguments: field("arguments")?,
                        },
                    });
                }
                _ => return Err(INVALID_TURN),
            }
        }
        if !text.starts_with(&self.text)
            || (!truncated && text.trim().is_empty() && calls.is_empty())
        {
            return Err(INVALID_TURN);
        }
        self.text = text;
        self.emit(key, step, feed, true)?;
        let usage = &response["usage"];
        let tokens = usage["input_tokens"]
            .as_u64()
            .zip(usage["output_tokens"].as_u64())
            .map(|(input, output)| {
                feed.emit(json!({"kind":"usage","turn":step,"input":input,"output":output}));
                input.saturating_add(output)
            });
        Ok(Turn {
            truncated,
            at_window: false,
            content: self.text,
            calls,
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
    let mut decoder = Decoder::default();
    if response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|t| t.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"))
    {
        decoder.terminal = Some(
            serde_json::from_slice(&super::limited(response, HARD).await?)
                .map_err(|e| if e.is_eof() { NETWORK } else { INVALID_TURN })?,
        );
    } else {
        while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
            decoder.push(&chunk, key, step, feed)?;
            if decoder.terminal.is_some() {
                break;
            }
        }
    }
    decoder.finish(key, step, feed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_stream_cannot_dispatch_a_completed_item() -> Result<()> {
        let feed = Feed::new();
        let packet = json!({"type":"response.output_item.done","output_index":0,"item":{"id":"fc1","call_id":"invoke1","type":"function_call","name":"bash","arguments":"{\"script\":\"true\"}"}});
        let line = format!("data: {packet}\r\n\r\n");
        let mut disconnected = Decoder::default();
        disconnected.push(line.as_bytes(), "", 1, &feed)?;
        assert!(disconnected.finish("", 1, &feed).is_err());
        let mut complete = Decoder::default();
        let terminal = json!({"type":"response.completed","response":{"status":"completed","output":[],"usage":{"input_tokens":6,"output_tokens":3}}});
        for byte in format!("{line}data: {terminal}\n\n").bytes() {
            complete.push(&[byte], "", 1, &feed)?;
        }
        let turn = complete.finish("", 1, &feed)?;
        assert_eq!(turn.calls[0].id, "invoke1");
        assert_eq!(turn.tokens, Some(9));
        Ok(())
    }
    #[test]
    fn tools_and_images_replay_without_stored_ids() -> Result<()> {
        let payload = encode(
            json!({"messages":[{"role":"system","content":"rules"},{"role":"user","content":"goal"},{"role":"assistant","content":"","tool_calls":[{"id":"call1","function":{"name":"bash","arguments":"{}"}}]},{"role":"tool","tool_call_id":"call1","content":"ok"},{"role":"user","content":[{"type":"image_url","image_url":{"url":"data:image/jpeg;base64,AA"}}]}],"tools":super::super::tools(Default::default())}),
        )?;
        let value: Value = serde_json::from_str(&payload).unwrap();
        assert!(value.get("messages").is_none());
        assert_eq!(value["instructions"], "rules");
        assert_eq!(value["input"][1]["call_id"], value["input"][2]["call_id"]);
        assert_eq!(value["input"][3]["content"][0]["type"], "input_image");
        assert_eq!(value["tools"][0]["name"], "bash");
        assert_eq!(value["store"], false);
        Ok(())
    }
}
