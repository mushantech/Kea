//! Discover models only at the configured provider. Do not render provider
//! errors, descriptions or echoed secrets as terminal UI.
use super::{Config, Provider};
use crate::error::{CONFIG, NETWORK, Result};
use reqwest::{Client, Url, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashSet, time::Duration};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub max_output: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

pub(super) fn valid_id(id: &str) -> bool {
    (1..=256).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_graphic())
}

fn first_limit(fields: &[&Value]) -> Option<u32> {
    fields
        .iter()
        .filter_map(|v| v.as_u64())
        .find_map(|n| u32::try_from(n).ok().filter(|&n| n > 0))
}

fn parse(page: &Value, key: &str, seen: &mut HashSet<String>, out: &mut Vec<Model>) -> Result<()> {
    let catalog = page["models"].is_array() && !page["data"].is_array();
    let rows = page["data"]
        .as_array()
        .or_else(|| page["models"].as_array())
        .or_else(|| page.as_array())
        .ok_or(NETWORK)?;
    for row in rows {
        if row["supported_in_api"] == false
            || matches!(
                row["visibility"].as_str(),
                Some("hide" | "hidden" | "disabled")
            )
        {
            continue;
        }
        let (primary, fallback) = if catalog {
            ("slug", "id")
        } else {
            ("id", "slug")
        };
        let Some(id) = row[primary]
            .as_str()
            .or_else(|| row[fallback].as_str())
            .or_else(|| row["name"].as_str())
            .or_else(|| row.as_str())
        else {
            continue;
        };
        if !valid_id(id) || (!key.is_empty() && id.contains(key)) || !seen.insert(id.to_owned()) {
            continue;
        }
        let max_output = first_limit(&[
            &row["max_output_tokens"],
            &row["max_completion_tokens"],
            &row["top_provider"]["max_completion_tokens"],
            &row["max_tokens"],
        ]);
        let context_window = first_limit(&[
            &row["context_window"],
            &row["max_input_tokens"],
            &row["context_length"],
            &row["context_window_tokens"],
            &row["top_provider"]["context_length"],
        ]);
        let mut efforts = vec![];
        for value in [
            "supported_reasoning_efforts",
            "supported_reasoning_levels",
            "reasoning_efforts",
        ]
        .iter()
        .filter_map(|field| row.get(*field)?.as_array())
        .flatten()
        {
            if let Some(name) = value.as_str().or_else(|| value["effort"].as_str())
                && matches!(name, "low" | "medium" | "high" | "xhigh" | "max")
                && !efforts.iter().any(|existing| existing == name)
            {
                efforts.push(name.to_owned());
            }
        }
        let display_name = row["display_name"]
            .as_str()
            .filter(|name| {
                !name.is_empty()
                    && name.len() <= 256
                    && !name.chars().any(|c| {
                        c.is_control()
                            || matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    })
                    && (key.is_empty() || !name.contains(key))
            })
            .map(str::to_owned);
        out.push(Model {
            efforts,
            display_name,
            id: id.into(),
            max_output,
            context_window,
        });
    }
    Ok(())
}

impl Config {
    fn models_endpoint(&self) -> Result<Url> {
        let mut url = self.endpoint()?;
        {
            let mut parts = url.path_segments_mut().map_err(|_| CONFIG)?;
            if self.provider == Provider::Chat {
                parts.pop();
            }
            parts.pop().push("models");
        }
        Ok(url)
    }
    pub async fn models(&self) -> Result<Vec<Model>> {
        if let Some(meta) = &self.desktop {
            return Ok(meta.models.clone());
        }
        let key = self.secret()?;
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| NETWORK)?;
        let mut url = self.models_endpoint()?;
        let mut out = vec![];
        let mut seen = HashSet::new();
        let mut cursors = HashSet::new();
        let mut remaining = 8 * 1024 * 1024usize;
        let mut root_fallback = Url::parse(&self.base_url).is_ok_and(|u| u.path() == "/");
        for _ in 0..32 {
            let request = client.get(url.clone()).header("accept", "application/json");
            let response = self.authenticate(request, &key).send().await;
            let Ok(mut response) = response else { break };
            if !response.status().is_success() {
                if root_fallback && matches!(response.status().as_u16(), 404 | 405) {
                    root_fallback = false;
                    url.set_path("/models");
                    continue;
                }
                break;
            }
            root_fallback = false;
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
                remaining = remaining.checked_sub(chunk.len()).ok_or(NETWORK)?;
                body.extend_from_slice(&chunk);
            }
            let page: Value = serde_json::from_slice(&body).map_err(|_| NETWORK)?;
            parse(&page, &key, &mut seen, &mut out)?;
            if page["has_more"] != true {
                break;
            }
            let Some(last) = page["last_id"].as_str() else {
                break;
            };
            // Never follow links or forward anything except a known model ID.
            if !seen.contains(last) || !cursors.insert(last.to_owned()) {
                break;
            }
            url.query_pairs_mut().clear().append_pair("after_id", last);
        }
        if out.is_empty() {
            Err(NETWORK)
        } else {
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Credential;
    use serde_json::json;

    #[test]
    fn desktop_catalog_reads_provider_limits_and_supported_efforts() -> Result<()> {
        let mut list = vec![];
        parse(
            &json!({"models":[
                {"slug":"demo","id":"opaque-id","display_name":"Demo model","supported_reasoning_levels":[{"effort":"high"},"medium","high","other"]},
                {"id":"native","max_input_tokens":200000,"max_tokens":64000,"display_name":"my-private-value"},
                {"id":"unavailable","supported_in_api":false},
                {"id":"hidden","visibility":"hide"}, {"slug":"private-model","visibility":"hidden"}
            ]}),
            "private",
            &mut HashSet::new(),
            &mut list,
        )?;
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "demo");
        assert_eq!(list[0].efforts, ["high", "medium"]);
        assert!(list[1].display_name.is_none());
        assert_eq!(
            (list[1].context_window, list[1].max_output),
            (Some(200000), Some(64000))
        );
        Ok(())
    }
    #[test]
    fn models_never_change_gateway_prefix() -> Result<()> {
        for (provider, path, expected) in [
            (Provider::Chat, "", "/v1/models"),
            (Provider::Chat, "/gw/v1/chat/completions/", "/gw/v1/models"),
            (
                Provider::Messages,
                "/prefix/v1/messages",
                "/prefix/v1/models",
            ),
            (Provider::MessagesBearer, "/compat", "/compat/models"),
        ] {
            let cfg = Config::connection(
                provider,
                format!("http://127.0.0.1{path}"),
                Credential::Local,
            )?;
            assert_eq!(cfg.models_endpoint()?.path(), expected);
        }
        Ok(())
    }
    #[test]
    fn lists_unique_printable_ids_and_separate_context_and_output_limits() -> Result<()> {
        let mut out = vec![];
        parse(
            &json!({"data":[{"id":"a","max_tokens":123},"a",{"id":"bad\nname"},"prefix-secret",{"id":"b","context_length":30000},{"id":"c","context_window":0,"top_provider":{"context_length":64000,"max_completion_tokens":8000}},{}]}),
            "secret",
            &mut HashSet::new(),
            &mut out,
        )?;
        assert_eq!(
            out,
            vec![
                Model {
                    id: "a".into(),
                    display_name: None,
                    efforts: vec![],
                    max_output: Some(123),
                    context_window: None,
                },
                Model {
                    id: "b".into(),
                    display_name: None,
                    efforts: vec![],
                    max_output: None,
                    context_window: Some(30000),
                },
                Model {
                    id: "c".into(),
                    display_name: None,
                    efforts: vec![],
                    max_output: Some(8000),
                    context_window: Some(64000),
                }
            ]
        );
        Ok(())
    }
}
