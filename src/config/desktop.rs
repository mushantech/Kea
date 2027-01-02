//! Private desktop control pipe. Only the trusted parent can replace a
//! channel. Personal UI code can select an advertised model, never a URL.
pub mod surface;
use super::{Config, Credential, Model, Provider};
use crate::error::{CONFIG, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::{Arc, RwLock};
use zeroize::Zeroizing;

static ACTIVE: RwLock<Option<Config>> = RwLock::new(None);

#[derive(Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Protection {
    Off,
    #[default]
    Failures,
    Tested,
}
#[derive(Deserialize)]
pub(super) struct Metadata {
    channel: String,
    label: String,
    #[serde(default)]
    subscription: bool,
    pub(super) models: Vec<Model>,
    #[serde(default)]
    reports: Vec<Report>,
    #[serde(default)]
    protection: Protection,
}
#[derive(Deserialize)]
struct Report {
    model: String,
    effort: String,
    passed: bool,
    risk: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Update {
    provider: Provider,
    base_url: String,
    model: String,
    max_output: Option<u32>,
    secret: String,
    #[serde(flatten)]
    metadata: Metadata,
}
impl Metadata {
    pub(super) fn risky(&self, id: &str) -> bool {
        self.reports
            .iter()
            .any(|report| report.model == id && report.risk)
    }

    fn model(&self, id: &str) -> Result<&Model> {
        self.models.iter().find(|m| m.id == id).ok_or(CONFIG)
    }
    fn guarded(&self, model: &str, effort: &str) -> bool {
        let report = self
            .reports
            .iter()
            .find(|r| r.model == model && r.effort == effort);
        match self.protection {
            Protection::Off => false,
            Protection::Failures => report.is_some_and(|r| r.risk),
            Protection::Tested => report.is_none_or(|r| !r.passed || r.risk),
        }
    }
}
fn parse(line: &str) -> Result<Config> {
    let update: Update = serde_json::from_str(line).map_err(|_| CONFIG)?;
    let key = Zeroizing::new(update.secret);
    let mut meta = update.metadata;
    if meta.channel.is_empty()
        || meta.channel.len() > 128
        || !meta
            .channel
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        || meta.label.trim().is_empty()
        || meta.label.len() > 512
        || meta.label.chars().any(char::is_control)
        || meta.models.is_empty()
        || meta.models.len() > 16384
        || meta.models.iter().any(|m| !m.valid())
        || (!key.is_empty()
            && (meta.models.iter().any(|m| {
                m.id.contains(key.as_str())
                    || m.display_name
                        .as_ref()
                        .is_some_and(|n| n.contains(key.as_str()))
                    || m.efforts.iter().any(|e| e.contains(key.as_str()))
            }) || meta.label.contains(key.as_str())
                || meta.channel.contains(key.as_str())))
    {
        return Err(CONFIG);
    }
    let active = meta.model(&update.model)?;
    let max_output = if update.provider.messages() {
        active.max_output.or(update.max_output)
    } else {
        update.max_output
    };
    let mut cfg = Config::new(
        update.provider,
        update.base_url,
        update.model,
        max_output,
        Credential::Desktop(key),
    )?;
    let endpoint = cfg.endpoint()?;
    for model in &mut meta.models {
        super::catalog::Directory::default().fill(&endpoint, model);
    }
    cfg.details = Some(meta.model(&cfg.model)?.clone());
    cfg.desktop = Some(Arc::new(meta));
    Ok(cfg)
}
/// Replace only after complete validation. Never persist this profile to disk.
pub fn update(line: &str) -> Result<String> {
    let cfg = parse(line)?;
    let model = cfg.model.clone();
    *ACTIVE.write().map_err(|_| CONFIG)? = Some(cfg);
    Ok(model)
}
pub(super) fn current() -> Result<Option<Config>> {
    Ok(ACTIVE.read().map_err(|_| CONFIG)?.clone())
}
pub(super) fn select(config: &Config) -> Result<()> {
    let mut store = ACTIVE.write().map_err(|_| CONFIG)?;
    let active = store.as_mut().ok_or(CONFIG)?;
    let meta = active.desktop.as_ref().ok_or(CONFIG)?;
    if !Arc::ptr_eq(meta, config.desktop.as_ref().ok_or(CONFIG)?) {
        return Err(CONFIG);
    }
    let model = meta.model(&config.model)?.clone();
    let channel = meta.channel.clone();
    active.choose(model.clone(), config.max_output)?;
    println!(
        "{}",
        json!({"kind":"selected","channel":channel,"model":model.id})
    );
    Ok(())
}
/// Accept a rotated token for the same channel only. Changing accounts
/// cannot silently forward an in-progress conversation to a new destination.
pub(super) fn secret(config: &Config, original: &Zeroizing<String>) -> Result<Zeroizing<String>> {
    let store = ACTIVE.read().map_err(|_| CONFIG)?;
    let Some(active) = store.as_ref() else {
        return Ok(original.clone());
    };
    if config.binding != active.binding
        || config.desktop.as_ref().ok_or(CONFIG)?.channel
            != active.desktop.as_ref().ok_or(CONFIG)?.channel
    {
        return Err(CONFIG);
    }
    match &active.credential {
        Credential::Desktop(k) => Ok(k.clone()),
        _ => Err(CONFIG),
    }
}
impl Config {
    pub(crate) fn is_subscription(&self) -> bool {
        self.desktop.as_ref().is_some_and(|m| m.subscription)
    }
    pub(crate) fn matches_rotated_secret(&self, value: &str) -> Result<bool> {
        if self.desktop.is_none() {
            return Ok(false);
        }
        let active = ACTIVE.read().map_err(|_| CONFIG)?;
        Ok(active.as_ref().is_some_and(|cfg| matches!(&cfg.credential,Credential::Desktop(k) if !k.is_empty() && value.contains(k.as_str()))))
    }
    pub(crate) fn guarded(&self, effort: crate::agent::Effort) -> bool {
        let Some(original) = &self.desktop else {
            return false;
        };
        // Diagnostics can finish while the model is composing an evolution.
        // Recheck the original model and effort with the latest trusted policy.
        let Ok(active) = ACTIVE.read() else {
            return true;
        };
        let Some(cfg) = active.as_ref() else {
            return true;
        };
        let Some(meta) = &cfg.desktop else {
            return true;
        };
        cfg.binding != self.binding
            || meta.channel != original.channel
            || meta.model(&self.model).is_err()
            || meta.guarded(&self.model, json!(effort).as_str().unwrap_or("auto"))
    }
}
/// Carry over an effort selection only if the new channel supports it.
pub fn effective_effort(id: &str, requested: crate::agent::Effort) -> crate::agent::Effort {
    if let Ok(store) = ACTIVE.read()
        && let Some(cfg) = store.as_ref()
        && let Some(meta) = &cfg.desktop
        && let Ok(model) = meta.model(id)
        && !model.efforts.is_empty()
        && !model.efforts.iter().any(|e| json!(requested) == *e)
    {
        return crate::agent::Effort::Auto;
    }
    requested
}
/// The only desktop fields visible to the personal UI.
pub fn describe(event: &mut Value) {
    if let Ok(store) = ACTIVE.read()
        && let Some(cfg) = store.as_ref()
        && let Some(meta) = &cfg.desktop
    {
        event["channel"] = json!(meta.label);
        event["channelId"] = json!(meta.channel);
        event["subscription"] = json!(meta.subscription);
        event["requiresOutput"] = json!(cfg.provider.messages());
        if let Some(model) = event["model"].as_str() {
            let guarded = meta.guarded(model, event["effort"].as_str().unwrap_or("auto"));
            if let Ok(item) = meta.model(model) {
                item.describe(event);
                event["supportedEfforts"] = json!(item.efforts);
            }
            event["harnessGuarded"] = json!(guarded);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_secrets_cannot_be_serialized_or_reflected() -> Result<()> {
        let mut data = json!({"provider":"responses","channel":"first","label":"First","baseUrl":"https://example.test","model":"m","models":[{"id":"m"}],"secret":"fixture-credential"});
        let cfg = parse(&data.to_string())?;
        assert!(serde_json::to_string(&cfg).is_err());
        data["models"][0]["id"] = json!("fixture-credential");
        assert!(parse(&data.to_string()).is_err());
        Ok(())
    }
    #[test]
    fn assessments_are_scoped_to_model_and_effort() -> Result<()> {
        let cfg = parse(&json!({"provider":"chat","channel":"first","label":"First","baseUrl":"http://localhost:8100","model":"m","models":[{"id":"m"}],"secret":"","protection":"tested","reports":[{"model":"m","effort":"high","passed":true,"risk":false}]}).to_string())?;
        let meta = cfg.desktop.ok_or(CONFIG)?;
        assert!(!meta.guarded("m", "high"));
        assert!(meta.guarded("m", "low"));
        assert!(meta.guarded("other", "high"));
        Ok(())
    }
}
