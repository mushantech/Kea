//! One validated representation for all wire formats. Never dispatch a
//! partial batch or send stored credentials to a redirect target.
mod chat;
mod messages;
mod responses;
mod retry;
pub use retry::Recovery;
mod usage;
mod wire;
use super::{
    context::Context,
    feed::Feed,
    harness,
    sandbox::{browser, computer, shell},
    session::tool,
};
use crate::{
    config::{Config, Provider},
    error::{CONFIG, LARGE, NETWORK, Problem, Result, SECRET},
};
use reqwest::{Client, StatusCode, header::CONTENT_TYPE, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::{collections::BTreeSet, time::Duration};
pub(super) use usage::Review;
use usage::{Meter, Usage};
use zeroize::Zeroizing;

const USAGE_UNSUPPORTED: Problem = Problem(
    StatusCode::BAD_REQUEST,
    "Provider does not support streamed usage.",
);
const INVALID_TURN: Problem = Problem(
    StatusCode::BAD_GATEWAY,
    "Provider returned an incomplete or invalid response. Inspect history, then retry with a tool-capable model.",
);
pub(super) const RATE_LIMIT: Problem = Problem(
    StatusCode::TOO_MANY_REQUESTS,
    "Provider rate limit reached. Check quota or wait before retrying.",
);
const REJECTED: Problem = Problem(
    StatusCode::BAD_REQUEST,
    "Provider rejected this request. Check model ID, API protocol, output limit and effort support.",
);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    #[default]
    Auto,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

#[derive(Serialize, Deserialize, Default)]
pub(super) struct Call {
    pub id: String,
    #[serde(rename = "type")]
    kind: String,
    function: Function,
}
#[derive(Serialize, Deserialize, Default)]
struct Function {
    name: String,
    arguments: String,
}

#[derive(Default, Copy, Clone)]
pub(super) struct Capabilities {
    pub web: bool,
    pub browser: bool,
    pub desktop: bool,
}
#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub(super) enum Scope {
    Project,
    Global,
}
pub(super) enum Action {
    Computer(Box<computer::Plan>),
    Bash {
        script: String,
        scope: Option<Scope>,
        model: bool,
    },
    Browser(browser::Plan),
    Harness(harness::Action),
    Sessions(tool::Action),
}
impl Call {
    pub fn name(&self) -> &str {
        &self.function.name
    }
    fn action(&self, caps: Capabilities) -> Result<Action> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Bash {
            script: String,
            scope: Option<Scope>,
            model: Option<bool>,
        }
        let raw = &self.function.arguments;
        match self.name() {
            "bash" | "install_tool" if caps.desktop || super::isolated_shell() != "none" => {
                let Bash {
                    script,
                    scope,
                    model,
                } = serde_json::from_str(raw).map_err(|_| INVALID_TURN)?;
                if script.trim().is_empty()
                    || script.len() > shell::MAX_SCRIPT
                    || script.contains('\0')
                {
                    return Err(INVALID_TURN);
                }
                if (scope.is_some() && self.name() != "install_tool")
                    || (model.is_some() && self.name() != "bash")
                    || (model == Some(true) && !caps.desktop && super::isolated_shell() == "wsl")
                {
                    return Err(INVALID_TURN);
                }
                Ok(Action::Bash {
                    script,
                    scope,
                    model: model.unwrap_or(false),
                })
            }
            "sessions" if raw.len() <= 4096 => Ok(Action::Sessions(
                serde_json::from_str(raw).map_err(|_| INVALID_TURN)?,
            )),
            "harness"
                if raw.len() <= 4096 && (caps.desktop || super::isolated_shell() != "none") =>
            {
                Ok(Action::Harness(
                    serde_json::from_str(raw).map_err(|_| INVALID_TURN)?,
                ))
            }
            "computer" if caps.desktop && raw.len() <= 32_768 => {
                let plan: computer::Plan = serde_json::from_str(raw).map_err(|_| INVALID_TURN)?;
                plan.validate()?;
                Ok(Action::Computer(Box::new(plan)))
            }
            "browser" if caps.browser && raw.len() <= 16_384 => {
                let plan: browser::Plan = serde_json::from_str(raw).map_err(|_| INVALID_TURN)?;
                plan.validate_with_access(caps.desktop)?;
                if !caps.web && plan.external() {
                    return Err(INVALID_TURN);
                }
                Ok(Action::Browser(plan))
            }
            _ => Err(INVALID_TURN),
        }
    }
}
pub(super) struct Turn {
    pub truncated: bool,
    pub at_window: bool,
    pub content: String,
    pub calls: Vec<Call>,
    usage: Option<Usage>,
}
impl Turn {
    pub fn validate(&self, seen: &mut BTreeSet<String>, caps: Capabilities) -> Result<Vec<Action>> {
        if self.truncated {
            return Ok(vec![]);
        }
        let mut actions = Vec::new();
        for c in &self.calls {
            if c.kind != "function"
                || c.id.is_empty()
                || c.id.len() > 192
                || !c.id.bytes().all(|x| x.is_ascii_graphic())
                || !seen.insert(c.id.clone())
            {
                return Err(INVALID_TURN);
            }
            actions.push(c.action(caps)?);
        }
        Ok(actions)
    }
    pub fn drafts(&self) -> Value {
        json!({"calls":self.calls.iter().map(|c|json!({"name":c.name(),"arguments":c.function.arguments})).collect::<Vec<_>>()})
    }
}

fn tools(caps: Capabilities) -> Value {
    let mut list = vec![
        json!({"type":"function","function":{"name":"bash","description":"Run a Bash script in the selected project. Files persist, shell state does not. Check exitCode, stdout and stderr.","parameters":{"type":"object","additionalProperties":false,"required":["script"],"properties":{"script":{"type":"string"},"model":{"type":"boolean","description":"For trusted scripts only. Enable kea-model for this command. Pipe a prompt on stdin for a separate text reply on stdout. No inherited context, tools or keys. Each request uses provider credits."}}}}}),
        json!({"type":"function","function":{"name":"harness","description":"Inspect, test, evolve or restore the Rust runtime policy. Read $KEA_HARNESS/README.md before editing. Use a short evolution message or a full revision or initial to restore.","parameters":{"type":"object","additionalProperties":false,"required":["action"],"properties":{"action":{"type":"string","enum":["history","test","evolve","restore"]},"message":{"type":"string"},"revision":{"type":"string"}}}}}),
    ];
    list.push(tool::definition());
    if caps.desktop {
        list[0]["function"]["description"] = json!(
            "Run Bash directly as the local user, with host filesystem and network access. Check exitCode, stdout and stderr."
        );
        list.push(computer::tool());
    }
    list.push(json!({"type":"function","function":{"name":"install_tool","description":"Run Bash now to install a tool. Run a package installer, build from source, or write an executable to \"$KEA_TOOLS/bin/<name>\" and chmod +x it. This bin directory persists on PATH. Test the installed command and check its output.","parameters":{"type":"object","required":["script"],"additionalProperties":false,"properties":{"script":{"type":"string"},"scope":{"type":"string","enum":["project","global"],"description":"Sets KEA_TOOLS, npm prefix and Cargo install root. Defaults to project."}}}}}));
    if !caps.desktop && super::isolated_shell() == "none" {
        list.retain(|t| t["function"]["name"] == "sessions");
    }
    if !caps.desktop && super::isolated_shell() == "wsl" {
        list[0]["function"]["parameters"]["properties"]
            .as_object_mut()
            .unwrap()
            .remove("model");
    }
    if caps.browser {
        let mut tool = browser::tool();
        if !caps.web {
            let f = &mut tool["function"];
            f["description"] = json!(
                "Inspect a local project page in an offline browser. Use a relative path, CSS selectors and expect for visible text."
            );
            if let Some(props) = f["parameters"]["properties"].as_object_mut() {
                props.remove("url");
            }
        }
        list.push(tool)
    }
    Value::Array(list)
}
pub(super) struct Connection<'a> {
    config: &'a Config,
    client: Client,
    key: Zeroizing<String>,
    effort: Effort,
    pub caps: Capabilities,
    pricing: Option<crate::config::Pricing>,
    meter: Arc<Mutex<Meter>>,
    include_usage: AtomicBool,
}
impl<'a> Connection<'a> {
    pub fn open(config: &'a Config, effort: Effort, caps: Capabilities) -> Result<Self> {
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(300))
            .build()
            .map_err(|_| NETWORK)?;
        let key = config.secret()?;
        let c = Self {
            config,
            client,
            key,
            effort,
            caps,
            pricing: config.details().pricing,
            meter: Arc::default(),
            include_usage: AtomicBool::new(true),
        };
        c.check(&config.model)?;
        Ok(c)
    }
    pub fn check(&self, value: &str) -> Result<()> {
        if (!self.key.is_empty() && value.contains(self.key.as_str()))
            || self.config.matches_rotated_secret(value)?
        {
            Err(SECRET)
        } else {
            Ok(())
        }
    }
    pub fn guarded(&self) -> bool {
        self.config.guarded(self.effort)
    }
    fn check_value(&self, value: &Value) -> Result<()> {
        match value {
            Value::String(text) => self.check(text),
            Value::Array(items) => items.iter().try_for_each(|item| self.check_value(item)),
            Value::Object(map) => map.iter().try_for_each(|(name, item)| {
                self.check(name)?;
                self.check_value(item)
            }),
            _ => Ok(()),
        }
    }
    fn options(&self) -> Value {
        let config = self.config;
        let mut body = json!({"model":config.model,"stream":true});
        if config.provider == Provider::Chat && self.include_usage.load(Ordering::Relaxed) {
            body["stream_options"] = json!({"include_usage":true});
        }
        if let Some(max) = config.max_output {
            if config.provider == Provider::Responses {
                body["max_output_tokens"] = json!(max)
            } else {
                body["max_tokens"] = json!(max)
            }
        }
        if self.effort != Effort::Auto {
            if config.provider == Provider::Responses {
                body["reasoning"] = json!({"effort":self.effort})
            } else if config.provider == Provider::Chat {
                body["reasoning_effort"] = json!(self.effort)
            } else {
                body["thinking"] = json!({"type":"adaptive","display":"summarized"});
                body["output_config"] = json!({"effort":self.effort});
            }
        }
        body
    }
    /// A script supplies only plain text. Endpoint, model and authentication
    /// come from the current run. No caller can request tools or prior messages.
    pub async fn query(&self, prompt: String, observer: Option<&Feed<'_>>) -> Result<Turn> {
        self.isolated(None, prompt, observer).await
    }
    /// Approval can use a smaller model on this credential's active channel.
    /// Share the connection pool and bill each call at its own model's rates.
    pub fn main_config(&self) -> &Config {
        self.config
    }
    pub fn reviewer_unavailable(err: Problem) -> bool {
        retry::unavailable(err)
    }
    pub fn reviewer<'b>(&self, config: &'b Config) -> Connection<'b> {
        Connection {
            config,
            client: self.client.clone(),
            key: self.key.clone(),
            effort: if config.details().efforts.iter().any(|e| e == "low") {
                Effort::Low
            } else {
                Effort::Auto
            },
            caps: Capabilities::default(),
            pricing: config.details().pricing,
            meter: self.meter.clone(),
            include_usage: AtomicBool::new(self.include_usage.load(Ordering::Relaxed)),
        }
    }
    /// A fresh, tool-free model request. Reviewer instructions are kept out
    /// of the untrusted proposal and never enter the agent transcript.
    pub async fn review(
        &self,
        purpose: Review,
        instructions: &str,
        data: Value,
        observer: &Feed<'_>,
    ) -> Result<Turn> {
        let result = self
            .isolated(Some(instructions), data.to_string(), Some(observer))
            .await;
        let usage = result.as_ref().ok().and_then(|turn| turn.usage);
        self.meter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .review(purpose, usage);
        result
    }
    async fn isolated(
        &self,
        instructions: Option<&str>,
        prompt: String,
        observer: Option<&Feed<'_>>,
    ) -> Result<Turn> {
        self.check(&prompt)?;
        if prompt.trim().is_empty() || prompt.contains('\0') {
            return Err(crate::error::INVALID);
        }
        let mut body = self.options();
        body["messages"] = json!([{"role":"user","content":prompt}]);
        if let Some(system) = instructions {
            if self.config.provider.messages() {
                body["system"] = json!(system);
            } else {
                body["messages"] =
                    json!([{"role":"system","content":system},{"role":"user","content":prompt}]);
            }
        }
        let raw = if self.config.provider == Provider::Responses {
            responses::encode(body)?
        } else {
            body.to_string()
        };
        let turn = self
            .request(raw, 0, &Feed::observe(&|_| {}), observer)
            .await?;
        if turn.truncated
            || turn.at_window
            || !turn.calls.is_empty()
            || turn.content.trim().is_empty()
        {
            return Err(INVALID_TURN);
        }
        Ok(turn)
    }
    pub fn available_tools(&self) -> Vec<String> {
        tools(self.caps)
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["function"]["name"].as_str().map(String::from))
            .collect()
    }
    pub async fn next(
        &self,
        ctx: &mut Context,
        step: u32,
        feed: &Feed<'_>,
        hidden: &[String],
    ) -> Result<Turn> {
        let config = self.config;
        let mut body = self.options();
        // Opt in only on the first-party Responses endpoint, where the
        // summary option is documented. Compatible gateways may omit it.
        if config.provider == Provider::Responses
            && self.effort != Effort::Auto
            && config.endpoint()?.as_str() == "https://api.openai.com/v1/responses"
        {
            body["reasoning"]["summary"] = json!("auto");
        }
        let mut available = tools(self.caps);
        if let Some(list) = available.as_array_mut() {
            list.retain(|tool| !hidden.iter().any(|name| tool["function"]["name"] == *name));
            if !list.is_empty() {
                body["tools"] = available;
            }
        }
        let before = ctx.compactions;
        let raw = ctx.prepare(body, |b| match config.provider {
            Provider::Chat => Ok(b.to_string()),
            Provider::Responses => responses::encode(b),
            _ => wire::encode(b),
        })?;
        if before < ctx.compactions {
            feed.emit(json!({"kind":"compact","turn":step,"bytes":raw.len()}))
        }
        if let Some(observe) = feed.working {
            self.check(&raw)?;
            let data: Value = serde_json::from_str(&raw).map_err(|_| INVALID_TURN)?;
            self.check_value(&data)?;
            observe(ctx.preview(data, step));
        }
        feed.emit(json!({"kind":"turn","turn":step,"model":config.model,"bytes":raw.len()}));
        self.request(raw, step, feed, Some(feed)).await
    }
    async fn attempt(
        &self,
        raw: &str,
        step: u32,
        feed: &Feed<'_>,
        delay: &mut Option<Duration>,
    ) -> Result<Turn> {
        let config = self.config;
        let key = config.secret()?;
        self.check(raw)?;
        let request = self
            .client
            .post(config.endpoint()?)
            .header(CONTENT_TYPE, "application/json");
        let response = config
            .authenticate(request, &key)
            .body(raw.to_owned())
            .send()
            .await
            .map_err(|_| NETWORK)?;
        *delay = retry::delay(&response);
        match response.status() {
            StatusCode::OK => (),
            StatusCode::PAYLOAD_TOO_LARGE => return Err(LARGE),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(retry::refusal(response, CONFIG).await);
            }
            StatusCode::PAYMENT_REQUIRED => return Err(retry::refusal(response, REJECTED).await),
            StatusCode::TOO_MANY_REQUESTS => return Err(retry::refusal(response, RATE_LIMIT).await),
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => {
                let message = String::from_utf8_lossy(&limited(response, 64 * 1024).await?)
                    .to_ascii_lowercase();
                if config.provider == Provider::Chat
                    && self.include_usage.load(Ordering::Relaxed)
                    && (message.contains("include_usage") || message.contains("stream_options"))
                {
                    return Err(USAGE_UNSUPPORTED);
                }
                return Err(
                    if [
                        "context_length_exceeded",
                        "exceeds the context",
                        "maximum context length",
                        "prompt is too long",
                        "context window exceeded",
                        "exceed_context_size_error",
                    ]
                    .iter()
                    .any(|s| message.contains(s))
                    {
                        LARGE
                    } else {
                        REJECTED
                    },
                );
            }
            code => return Err(retry::status(code)),
        }
        let result = match config.provider {
            Provider::Chat => chat::decode(response, &key, step, feed).await,
            Provider::Responses => responses::decode(response, &key, step, feed).await,
            _ => messages::decode(response, &config.model, &key, step, feed).await,
        }
        .inspect_err(|_| {
            // A provider may bill a stream it accepted but never finished.
            // Track it separately from completed calls and HTTP rejections.
            self.meter
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .interrupted();
        })?;
        self.check(&result.content)?;
        for c in &result.calls {
            self.check(&c.id)?;
            self.check(c.name())?;
            self.check(&c.function.arguments)?;
            // Check decoded JSON strings as well as their wire representation.
            if !self.key.is_empty()
                && let Ok(data) = serde_json::from_str::<Value>(&c.function.arguments)
            {
                self.check_value(&data)?;
            }
        }
        Ok(result)
    }
}

async fn limited(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
        if bytes.len() + chunk.len() > limit {
            return Err(INVALID_TURN);
        }
        bytes.extend_from_slice(&chunk)
    }
    Ok(bytes)
}

fn safe_end(text: &str, start: usize, key: &str) -> Result<usize> {
    if key.is_empty() {
        return Ok(text.len());
    }
    let tail = &text[start..];
    if tail.contains(key) {
        return Err(INVALID_TURN);
    }
    // A credential split across frames must not become visible in part.
    let pending = (1..key.len().min(tail.len() + 1))
        .rev()
        .find(|&n| tail.ends_with(&key[..n]))
        .unwrap_or_default();
    Ok(text.len() - pending)
}
