//! Resolve public facts by exact identifier. The optional directory request
//! always fetches the same anonymous file. Never send a model ID, provider
//! URL, user data or authentication to the directory.
mod bundled;
use super::{Model, Pricing, Source, loopback, models::valid_id};
use crate::{Profile, storage};
use reqwest::{Client, Url, redirect::Policy};
use serde_json::Value;
use std::{collections::HashMap, time::Duration};

const PUBLIC: &str = "https://models.dev/api.json";
const LIMIT: usize = 16 * 1024 * 1024;
const DAY: Duration = Duration::from_secs(86_400);

#[derive(Clone)]
struct Facts {
    context: Option<u32>,
    output: Option<u32>,
    pricing: Option<Pricing>,
    source: Source,
}

fn positive(v: &Value) -> Option<u32> {
    u32::try_from(v.as_u64()?).ok().filter(|n| *n > 0)
}

impl Facts {
    fn read(row: &Value) -> Option<Self> {
        let context = positive(&row["limit"]["context"]);
        let output = positive(&row["limit"]["output"]);
        let pricing = Pricing::from_cost(&row["cost"], Source::Catalog);
        if context.is_none() && output.is_none() && pricing.is_none() {
            return None;
        }
        Some(Self {
            context,
            output,
            pricing,
            source: Source::Catalog,
        })
    }
    fn apply(&self, model: &mut Model) {
        if model.context_window.is_none()
            && let Some(limit) = self.context
        {
            model.context_window = Some(limit);
            model.context_window_source = Some(self.source);
        }
        if model.max_output.is_none()
            && let Some(limit) = self.output
        {
            // A gateway can intentionally expose a smaller window than the
            // reference model. Never synthesize an impossible output budget.
            model.max_output = Some(limit.min(model.context_window.unwrap_or(u32::MAX)));
            model.max_output_source = Some(self.source);
        }
        if model.pricing.is_none() {
            model.pricing = self.pricing.clone()
        }
    }
}

// A gateway may use a recognized vendor prefix, but arbitrary aliases and
// suffixes must never inherit limits or prices by a fuzzy match.
fn canonical(id: &str) -> (&str, String) {
    let (vendor, id) = match id.split_once('/') {
        Some(("anthropic", v)) if v.starts_with("claude-") => ("anthropic", v),
        Some(("openai", v)) if v.starts_with("gpt-") || v.starts_with('o') => ("openai", v),
        Some(("google", v)) if v.starts_with("gemini-") => ("google", v),
        Some(("z-ai" | "zai", v)) if v.starts_with("glm-") => ("zai", v),
        Some(("qwen" | "alibaba", v)) if v.starts_with("qwen") => ("alibaba", v),
        Some(("deepseek", v)) if v.starts_with("deepseek-") => ("deepseek", v),
        Some(("minimax", v)) if v.starts_with("minimax-") => ("minimax", v),
        Some(("moonshotai", v)) if v.starts_with("kimi-") => ("moonshotai", v),
        Some(("x-ai" | "xai", v)) if v.starts_with("grok-") => ("xai", v),
        Some(_) => ("", id),
        None if id.starts_with("claude-") => ("anthropic", id),
        None if id.starts_with("gpt-")
            || id.starts_with("o1")
            || id.starts_with("o3")
            || id.starts_with("o4") =>
        {
            ("openai", id)
        }
        None if id.starts_with("gemini-") => ("google", id),
        None if id.starts_with("glm-") => ("zai", id),
        None if id.starts_with("qwen") => ("alibaba", id),
        None if id.starts_with("deepseek-") => ("deepseek", id),
        None if id.starts_with("minimax-") => ("minimax", id),
        None if id.starts_with("kimi-") => ("moonshotai", id),
        None if id.starts_with("grok-") => ("xai", id),
        None if id.starts_with("mistral-") || id.starts_with("codestral-") => ("mistral", id),
        _ => ("", id),
    };
    (
        vendor,
        if vendor == "anthropic" {
            id.replace('.', "-")
        } else {
            id.to_owned()
        },
    )
}

fn direct_provider(host: &str) -> Option<&'static str> {
    Some(match host {
        "api.openai.com" => "openai",
        "api.anthropic.com" => "anthropic",
        "generativelanguage.googleapis.com" => "google",
        "openrouter.ai" => "openrouter",
        "api.z.ai" => "zai",
        "open.bigmodel.cn" => "zhipuai",
        "api.deepseek.com" => "deepseek",
        "api.x.ai" => "xai",
        "dashscope.aliyuncs.com" => "alibaba-cn",
        "dashscope-intl.aliyuncs.com" => "alibaba",
        "api.moonshot.ai" => "moonshotai",
        "api.mistral.ai" => "mistral",
        "api.minimax.io" => "minimax",
        "api.groq.com" => "groq",
        _ => return None,
    })
}

#[derive(Default)]
pub(super) struct Directory(HashMap<String, HashMap<String, Facts>>);
impl Directory {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let data: Value = serde_json::from_slice(bytes).ok()?;
        let mut entries = HashMap::new();
        for (vendor, info) in data.as_object()? {
            if !valid_id(vendor) {
                continue;
            }
            let Some(rows) = info["models"].as_object() else {
                continue;
            };
            let usable: HashMap<_, _> = rows
                .iter()
                .filter(|(id, _)| valid_id(id))
                .filter_map(|(id, row)| Some((id.to_ascii_lowercase(), Facts::read(row)?)))
                .collect();
            if !usable.is_empty() {
                entries.insert(vendor.clone(), usable);
            }
        }
        (!entries.is_empty()).then_some(Self(entries))
    }
    fn get(&self, vendor: &str, id: &str) -> Option<&Facts> {
        self.0.get(vendor)?.get(id)
    }
    pub(super) fn fill(&self, endpoint: &Url, model: &mut Model) {
        let raw = model.id.to_ascii_lowercase();
        let (vendor, key) = canonical(&raw);
        let direct = direct_provider(endpoint.host_str().unwrap_or_default());
        let exact = direct
            .and_then(|v| self.get(v, &raw))
            .or_else(|| self.get(vendor, &key));
        if let Some(refdata) = exact {
            refdata.apply(model);
        } else if let Some(facts) = bundled::lookup(&key) {
            facts.apply(model);
        }
    }
    pub(super) async fn load(refresh: bool) -> Self {
        let path = Profile::open()
            .ok()
            .map(|p| p.root.join("public-models.json"));
        let recent = path
            .as_ref()
            .and_then(|p| p.symlink_metadata().ok()?.modified().ok()?.elapsed().ok())
            .is_some_and(|age| age < DAY);
        let cached = || {
            path.as_deref()
                .and_then(|p| storage::read(p, LIMIT as u64).ok())
                .and_then(|bytes| Self::parse(&bytes))
        };
        if (!refresh || recent)
            && let Some(directory) = cached()
        {
            return directory;
        }
        if refresh
            && let Some(bytes) = download().await
            && let Some(directory) = Self::parse(&bytes)
        {
            if let Some(path) = path {
                let _ = storage::save(&path, &bytes);
            }
            return directory;
        }
        cached().unwrap_or_default()
    }
    pub(super) async fn discover(endpoint: &Url, list: &mut [Model]) {
        if list
            .iter()
            .all(|m| m.max_output.is_some() && m.context_window.is_some() && m.pricing.is_some())
        {
            return;
        }
        let directory = Self::load(!loopback(endpoint)).await;
        for model in list {
            directory.fill(endpoint, model);
        }
    }
}

async fn download() -> Option<Vec<u8>> {
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .ok()?;
    let mut response = client
        .get(PUBLIC)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    if response
        .content_length()
        .is_some_and(|len| len > LIMIT as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > LIMIT {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn provider_values_win_and_different_vendors_are_not_confused() {
        let catalog=Directory::parse(&serde_json::to_vec(&json!({
            "zai":{"models":{"glm-demo":{"limit":{"context":900,"output":123},"cost":{"input":1,"output":2}}}},
            "alibaba":{"models":{"glm-demo":{"limit":{"context":500,"output":101},"cost":{"input":4,"output":6}}}}
        })).unwrap()).unwrap();
        let mut m = Model::named("glm-demo");
        m.context_window = Some(456);
        catalog.fill(
            &Url::parse("https://dashscope-intl.aliyuncs.com").unwrap(),
            &mut m,
        );
        assert_eq!((m.context_window, m.max_output), (Some(456), Some(101)));
        assert_eq!(m.pricing.unwrap().base.input, 4.);
        let mut m = Model::named("z-ai/GLM-DEMO");
        catalog.fill(&Url::parse("https://gateway.example").unwrap(), &mut m);
        assert_eq!(m.context_window, Some(900));
        assert_eq!(m.pricing.unwrap().base.input, 1.);
    }
    #[test]
    fn exact_names_survive_offline_but_aliases_never_inherit_a_price() {
        let url = Url::parse("http://127.0.0.1:8080/v1").unwrap();
        for (id, c, o) in [
            ("anthropic/claude-opus-5.6", 1_000_000, 128_000),
            ("gpt-6.3-astra", 1_050_000, 128_000),
            ("z-ai/glm-5.4", 1_000_000, 131_072),
            ("Qwen4-Max", 1_000_000, 262_144),
        ] {
            let mut m = Model::named(id);
            Directory::default().fill(&url, &mut m);
            assert_eq!((m.context_window, m.max_output), (Some(c), Some(o)));
            assert_eq!(m.pricing.unwrap().source, Source::Bundled);
        }
        for id in [
            "private/gpt-6.3-astra",
            "claude-opus-5-6-private",
            "custom",
            "test:glm-5.4",
        ] {
            let mut m = Model::named(id);
            Directory::default().fill(&url, &mut m);
            assert_eq!(m, Model::named(id));
        }
    }
}
