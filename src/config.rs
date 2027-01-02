//! A single atomic profile binds credentials to a protocol and exact URL.
//! Project files and environment defaults never choose a destination for a saved key.
mod catalog;
pub mod desktop;
mod models;
mod pricing;
mod review;
use crate::{
    Profile,
    error::{CONFIG, Result, UNCONFIGURED},
    storage,
};
pub use models::{Model, Source};
pub use pricing::{Pricing, Rates};
use reqwest::{RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    /// Compatible /chat/completions with Bearer authentication.
    Chat,
    /// OpenAI-compatible /responses with Bearer authentication.
    Responses,
    /// /messages with x-api-key authentication.
    Messages,
    /// /messages with a Bearer gateway token.
    MessagesBearer,
    /// Claude Platform user OAuth. Only valid on the official API domain.
    #[value(skip)]
    ClaudePlatform,
}
impl Provider {
    pub fn messages(self) -> bool {
        matches!(
            self,
            Self::Messages | Self::MessagesBearer | Self::ClaudePlatform
        )
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Credential {
    Key(String),
    Env(String),
    Local,
    #[serde(skip)]
    Desktop(Zeroizing<String>),
}
impl Drop for Credential {
    fn drop(&mut self) {
        if let Self::Key(value) = self {
            value.zeroize()
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub provider: Provider,
    pub base_url: String,
    pub model: String,
    pub max_output: Option<u32>,
    credential: Credential,
    binding: String,
    #[serde(skip)]
    details: Option<Model>,
    #[serde(skip)]
    reviewers: std::sync::Arc<review::Pool>,
    #[serde(skip)]
    desktop: Option<std::sync::Arc<desktop::Metadata>>,
}

// Numeric metadata is optional and isolated from the credential format, so
// an older CLI can still load the same config after rollback.
#[derive(Serialize, Deserialize)]
struct Selection {
    binding: String,
    model: Model,
}
fn loopback(url: &Url) -> bool {
    url.host_str().is_some_and(|h| {
        h == "localhost"
            || h.trim_matches(['[', ']'])
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    })
}

impl Config {
    pub fn new(
        provider: Provider,
        base_url: String,
        model: String,
        max_output: Option<u32>,
        credential: Credential,
    ) -> Result<Self> {
        let mut cfg = Self::connection(provider, base_url, credential)?;
        let mut details = Model::named(&model);
        catalog::Directory::default().fill(&cfg.endpoint()?, &mut details);
        cfg.choose(details, max_output)?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// A connection can list models before a choice exists. Only fully
    /// validated configurations can be used for inference or saved.
    pub fn connection(
        provider: Provider,
        base_url: String,
        credential: Credential,
    ) -> Result<Self> {
        let mut cfg = Self {
            provider,
            base_url,
            model: String::new(),
            max_output: None,
            credential,
            binding: String::new(),
            desktop: None,
            details: None,
            reviewers: Default::default(),
        };
        cfg.binding = cfg.binding()?;
        cfg.validate_connection()?;
        Ok(cfg)
    }
    fn binding(&self) -> Result<String> {
        Ok(storage::hash(
            format!("{:?} {}", self.provider, self.endpoint()?).as_bytes(),
        ))
    }
    pub fn endpoint(&self) -> Result<Url> {
        let raw = self.base_url.trim_end_matches('/');
        if raw.len() > 2048
            || raw
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        {
            return Err(CONFIG);
        }
        let mut url = Url::parse(raw).map_err(|_| CONFIG)?;
        if !url.has_host()
            || !(url.scheme() == "https" || url.scheme() == "http" && loopback(&url))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(CONFIG);
        }
        if self.provider == Provider::ClaudePlatform
            && url.as_str() != "https://api.anthropic.com/v1"
        {
            return Err(CONFIG);
        }
        let path = url.path().trim_end_matches('/');
        let endpoint = match self.provider {
            Provider::Chat => "/chat/completions",
            Provider::Responses => "/responses",
            _ => "/messages",
        };
        if !path.ends_with(endpoint) {
            if path.ends_with("/messages")
                || path.ends_with("/chat/completions")
                || path.ends_with("/responses")
            {
                return Err(CONFIG);
            }
            let base = if path.is_empty() { "/v1" } else { path };
            url.set_path(&format!("{base}{endpoint}"));
        }
        Ok(url)
    }
    fn validate(&self) -> Result<()> {
        if !models::valid_id(&self.model)
            || matches!(&self.credential, Credential::Key(key) if self.model.contains(key))
            || self.max_output == Some(0)
            || (self.provider.messages() && self.max_output.is_none())
        {
            return Err(CONFIG);
        }
        self.validate_connection()
    }
    fn validate_connection(&self) -> Result<()> {
        if self.binding != self.binding()? {
            return Err(CONFIG);
        }
        match &self.credential {
            Credential::Local if !loopback(&self.endpoint()?) => Err(CONFIG),
            Credential::Env(name)
                if name.is_empty()
                    || name.len() > 128
                    || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
            {
                Err(CONFIG)
            }
            Credential::Key(key) => valid_key(key),
            Credential::Desktop(key) if !key.is_empty() => valid_key(key),
            Credential::Desktop(_) if !loopback(&self.endpoint()?) => Err(CONFIG),
            _ => Ok(()),
        }
    }
    pub fn save(&self, profile: &Profile) -> Result<()> {
        self.validate()?;
        if self.desktop.is_some() {
            return desktop::select(self);
        }
        let bytes = Zeroizing::new(serde_json::to_vec_pretty(self).map_err(|_| CONFIG)?);
        storage::save(&profile.root.join("config.json"), &bytes)?;
        let mut model = self.details();
        model.efforts.clear();
        model.display_name = None;
        if let Ok(data) = serde_json::to_vec(&Selection {
            binding: self.binding.clone(),
            model,
        }) {
            let _ = storage::save(&profile.root.join("model-details.json"), &data);
        }
        Ok(())
    }
    pub fn load(profile: &Profile) -> Result<Self> {
        if let Some(config) = desktop::current()? {
            return Ok(config);
        }
        let path = profile.root.join("config.json");
        if !path.try_exists()? {
            return Err(UNCONFIGURED);
        }
        let bytes = storage::read(&path, 32 * 1024)?;
        let mut config: Self = serde_json::from_slice(&bytes).map_err(|_| CONFIG)?;
        config.validate()?;
        if let Ok(data) = storage::read(&profile.root.join("model-details.json"), 32 * 1024)
            && let Ok(selected) = serde_json::from_slice::<Selection>(&data)
            && selected.binding == config.binding
            && selected.model.id == config.model
            && selected.model.valid()
        {
            config.details = Some(selected.model);
        }
        Ok(config)
    }
    pub(crate) fn secret(&self) -> Result<Zeroizing<String>> {
        self.validate_connection()?;
        let value = Zeroizing::new(match &self.credential {
            Credential::Local => return Ok(Zeroizing::new(String::new())),
            Credential::Env(name) => std::env::var(name).map_err(|_| CONFIG)?,
            Credential::Key(value) => value.clone(),
            Credential::Desktop(value) => return desktop::secret(self, value),
        });
        valid_key(&value)?;
        Ok(value)
    }
    pub(crate) fn authenticate(&self, mut request: RequestBuilder, key: &str) -> RequestBuilder {
        if self.provider.messages() {
            request = request.header("anthropic-version", "2023-06-01");
        }
        if self.provider == Provider::ClaudePlatform {
            request = request.header("anthropic-beta", "oauth-2025-04-20");
        }
        if key.is_empty() {
            request
        } else if self.provider == Provider::Messages {
            request.header("x-api-key", key)
        } else {
            request.bearer_auth(key)
        }
    }
    /// Reject credentials before mirroring an input to any local subscriber.
    pub fn check_prompt(&self, prompt: &str) -> Result<()> {
        let key = self.secret()?;
        if !key.is_empty() && prompt.contains(key.as_str()) {
            return Err(crate::error::SECRET);
        }
        Ok(())
    }
    pub fn has_auth(&self) -> bool {
        !matches!(self.credential, Credential::Local)
            && !matches!(&self.credential, Credential::Desktop(k) if k.is_empty())
    }
}
fn valid_key(key: &str) -> Result<()> {
    if !(1..=8192).contains(&key.len()) || !key.bytes().all(|c| c.is_ascii_graphic()) {
        return Err(CONFIG);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    #[cfg(unix)]
    #[test]
    fn private_secret_is_bound_to_its_destination() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = Profile::at(&tmp.path().join("private")).unwrap();
        let mut cfg = Config::new(
            Provider::Chat,
            "https://example.test/custom/v1/".into(),
            "model".into(),
            None,
            Credential::Key("test-identity".into()),
        )
        .unwrap();
        cfg.save(&profile).unwrap();
        let path = profile.path().join("config.json");
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            Config::load(&profile).unwrap().endpoint().unwrap().path(),
            "/custom/v1/chat/completions"
        );
        cfg.base_url = "https://other.test/v1".into();
        assert!(cfg.secret().is_err());
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Config::load(&profile).is_err());
    }
    #[test]
    fn allow_local_servers_but_no_insecure_remote_or_embedded_secrets() {
        for endpoint in [
            "http://example.test",
            "https://key@example.test",
            "https://example.test?key=value",
            "https://example.test/#key",
            "file:///tmp",
            "http://127.0.0.1.example.test",
        ] {
            assert!(
                Config::new(
                    Provider::Chat,
                    endpoint.into(),
                    "m".into(),
                    None,
                    Credential::Key("fixture".into())
                )
                .is_err()
            );
        }
        let cfg = Config::new(
            Provider::Messages,
            "http://[::1]:8181".into(),
            "m".into(),
            Some(1024),
            Credential::Local,
        )
        .unwrap();
        assert_eq!(
            cfg.endpoint().unwrap().as_str(),
            "http://[::1]:8181/v1/messages"
        );
        assert!(
            Config::new(
                Provider::Chat,
                "https://example.test".into(),
                "m".into(),
                None,
                Credential::Local
            )
            .is_err()
        );
    }
}
