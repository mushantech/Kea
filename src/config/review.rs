//! Pick a small reviewer without changing the active model, account or destination.
//! The pool lives only as long as the trusted connection configuration.
use super::{Config, Model};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::{sync::OnceCell, time::timeout};

#[derive(Default)]
pub(super) struct Pool {
    discovered: OnceCell<Vec<Model>>,
    unavailable: Mutex<HashMap<String, Instant>>,
}

// Size is a hint, never proof of the model behind a gateway alias.
fn size(id: &str) -> Option<usize> {
    let words = id
        .split(|c: char| !c.is_ascii_alphanumeric())
        .collect::<Vec<_>>();
    let names = [
        "nano", "micro", "mini", "lite", "haiku", "flash", "small", "fast",
    ];
    if id.contains("flash-lite") {
        return Some(1);
    }
    names
        .iter()
        .position(|word| words.contains(word))
        .or_else(|| {
            words
                .iter()
                .filter_map(|w| w.strip_suffix('b')?.parse::<usize>().ok())
                .filter(|n| (1..=9).contains(n))
                .min()
        })
}

fn chat(id: &str) -> bool {
    ![
        "embed",
        "rerank",
        "speech",
        "image",
        "audio",
        "tts",
        "whisper",
        "moderation",
        "realtime",
        "transcribe",
        "video",
    ]
    .iter()
    .any(|part| id.contains(part))
}

impl Config {
    pub(crate) async fn approval_config(&self, bytes: usize) -> Self {
        let models = match &self.desktop {
            Some(meta) => &meta.models,
            // Only the first ambiguous action in a CLI run needs discovery.
            // No external catalog request, prompt or tool data goes into lookup.
            None => {
                self.reviewers
                    .discovered
                    .get_or_init(|| async {
                        timeout(Duration::from_secs(2), self.channel_models(false))
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_default()
                    })
                    .await
            }
        };
        let current = self.details();
        let estimate = |m: &Model| {
            let tokens = bytes.div_ceil(3);
            let rates = m.pricing.as_ref()?.for_input(tokens as u64);
            Some(rates.input * tokens as f64 + rates.output * 80.)
        };
        let baseline = estimate(&current);
        let mut unavailable = self
            .reviewers
            .unavailable
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        unavailable.retain(|_, at| at.elapsed() < Duration::from_secs(300));
        let choice = models
            .iter()
            .filter(|m| m.id != self.model)
            .chain([&current])
            .filter(|m| {
                chat(&m.id.to_ascii_lowercase())
                    && !unavailable.contains_key(&m.id)
                    && (!self.provider.messages() || m.max_output.is_some())
                    && m.context_window
                        .is_none_or(|n| n as usize >= bytes.saturating_add(512))
                    && !self.desktop.as_ref().is_some_and(|d| d.risky(&m.id))
            })
            .filter_map(|m| {
                let size = size(&m.id.to_ascii_lowercase());
                let price = estimate(m);
                // Ignore unknown large aliases. Avoid a known increase in cost.
                if m.id != self.model
                    && (baseline.zip(price).is_some_and(|(a, b)| b > a)
                        || (size.is_none() && (baseline.is_none() || price.is_none())))
                {
                    return None;
                }
                // Compare actual rate estimates before model-name hints. A
                // cheaper alias can have no recognizable size in its name.
                // Only use an unpriced small model if no priced alternative fits.
                let tier = if m.id == self.model && size.is_none() {
                    2
                } else if price.is_some() {
                    0
                } else {
                    1
                };
                Some((
                    tier,
                    price.unwrap_or(f64::INFINITY),
                    size.unwrap_or(usize::MAX),
                    m,
                ))
            })
            .min_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| a.1.total_cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
                    .then_with(|| (a.3.id != self.model).cmp(&(b.3.id != self.model)))
            });
        let mut cfg = self.clone();
        if let Some((_, _, _, model)) = choice
            && model.id != self.model
        {
            // choose validates the model before changing the cloned config.
            let _ = cfg.choose(model.clone(), None);
        }
        cfg
    }
    pub(crate) fn mark_unavailable(&self) {
        self.reviewers
            .unavailable
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(self.model.clone(), Instant::now());
    }
}
