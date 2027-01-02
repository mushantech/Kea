//! Keep the API key out of argv and bind it to the selected endpoint.
use clap::{Args, ValueEnum};
use kea::{
    Profile,
    config::{Config, Credential, Provider, Source},
    error::{CONFIG, Result},
};
use serde_json::{Value, json};
use std::io::{self, IsTerminal, Read};
use zeroize::Zeroizing;
#[derive(Args, Default)]
#[command(group(clap::ArgGroup::new("source").args(["key_stdin","key_env","no_key"])))]
pub(super) struct Setup {
    #[arg(long, value_enum)]
    provider: Option<Provider>,
    /// HTTPS base or exact endpoint. HTTP is allowed for loopback models.
    #[arg(long)]
    base_url: Option<String>,
    /// Use this model directly. Otherwise discover models at the configured endpoint.
    #[arg(long)]
    model: Option<String>,
    /// Override generation length. Needed for Messages if no limit was found.
    #[arg(long)]
    max_output: Option<u32>,
    /// Supply a missing context window for an unlisted model.
    #[arg(long)]
    context_window: Option<u32>,
    /// Read an API key from stdin. Never pass the key in command arguments.
    #[arg(long)]
    key_stdin: bool,
    /// Save the name of an environment variable in place of a key.
    #[arg(long, value_name = "NAME")]
    key_env: Option<String>,
    /// Use a loopback model without authentication.
    #[arg(long)]
    no_key: bool,
}

fn ask(label: &str) -> Result<String> {
    super::terminal::line(label)?.ok_or(CONFIG)
}
pub(super) async fn setup(profile: &Profile, setup: Setup) -> Result<Value> {
    let provider = match setup.provider {
        Some(p) => p,
        None => {
            match ask("Protocol [chat / responses / messages / messages-bearer, default chat]")?
                .as_str()
            {
                "" => Provider::Chat,
                s => Provider::from_str(s, true).map_err(|_| CONFIG)?,
            }
        }
    };
    let base = match setup.base_url {
        Some(s) => s,
        None => ask("API base URL (including any gateway path)")?,
    };
    let auth = if setup.no_key {
        Credential::Local
    } else if let Some(var) = setup.key_env {
        Credential::Env(var)
    } else {
        let mut key = Zeroizing::new(String::new());
        if setup.key_stdin {
            io::stdin().take(8195).read_to_string(&mut key)?;
        } else if io::stdin().is_terminal() {
            *key = rpassword::prompt_password("API key (hidden)  ")?;
        } else {
            return Err(CONFIG);
        }
        Credential::Key(key.trim_end_matches(['\r', '\n']).to_owned())
    };
    let mut cfg = Config::connection(provider, base, auth)?;
    let interactive = io::stdin().is_terminal() && io::stderr().is_terminal();
    let mut limit = setup.max_output;
    let mut details = if let Some(id) = setup.model {
        cfg.lookup(&[id]).await?.remove(0)
    } else {
        if interactive {
            eprintln!("  Looking up models…");
        }
        match cfg.models().await {
            Ok(models) => {
                let current = Config::load(profile)
                    .ok()
                    .filter(|old| old.endpoint().ok() == cfg.endpoint().ok())
                    .and_then(|old| models.iter().position(|m| m.id == old.model))
                    .unwrap_or(0);
                let index = if models.len() > 1 && interactive {
                    super::tui::pick_model(&models, current)?
                } else {
                    current
                };
                let choice = &models[index];
                if interactive {
                    eprintln!("  Selected {}", choice.id);
                }
                choice.clone()
            }
            Err(_) => {
                if interactive {
                    eprintln!(
                        "  No models returned by /models. Check the endpoint or enter a model manually."
                    );
                }
                cfg.lookup(&[ask("Model ID")?]).await?.remove(0)
            }
        }
    };
    if details.context_window.is_none() && setup.context_window.is_some() {
        details.context_window = setup.context_window;
        details.context_window_source = Some(Source::Manual);
    }
    if provider.messages() {
        limit = limit.or(details.max_output);
    }
    let selected = match limit {
        None if provider.messages() => Some(
            ask("Maximum output tokens supported by the model")?
                .parse()
                .map_err(|_| CONFIG)?,
        ),
        v => v,
    };
    cfg.choose(details, selected)?;
    cfg.save(profile)?;
    Ok(
        json!({"configured":true,"provider":provider,"model":cfg.model,"usesKey":cfg.has_auth(),"profile":profile.path()}),
    )
}
