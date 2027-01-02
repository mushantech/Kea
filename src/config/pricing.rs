//! USD per million tokens. Only accept clearly identified units. A missing
//! rate must never turn into a zero-dollar quote.
use super::Source;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rates {
    pub input: f64,
    pub output: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write_1h: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tier {
    pub above: u64,
    #[serde(flatten)]
    pub rates: Rates,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pricing {
    pub source: Source,
    #[serde(flatten)]
    pub base: Rates,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tiers: Vec<Tier>,
}

fn amount(n: &Value, multiplier: f64) -> Option<f64> {
    let rate = n.as_f64().or_else(|| n.as_str()?.parse::<f64>().ok())? * multiplier;
    valid(rate).then_some(rate)
}
fn valid(n: f64) -> bool {
    n.is_finite() && (0.0..=1_000_000.0).contains(&n)
}
impl Rates {
    fn parse(data: &Value) -> Option<Self> {
        Some(Self {
            input: amount(&data["input"], 1.0)?,
            output: amount(&data["output"], 1.0)?,
            cache_read: amount(&data["cache_read"], 1.0),
            cache_write: amount(&data["cache_write"], 1.0),
            cache_write_1h: amount(&data["cache_write_1h"], 1.0),
        })
    }
    fn valid(&self) -> bool {
        valid(self.input)
            && valid(self.output)
            && [self.cache_read, self.cache_write, self.cache_write_1h]
                .into_iter()
                .flatten()
                .all(valid)
    }
}
impl Pricing {
    pub(super) fn valid(&self) -> bool {
        self.base.valid()
            && self.tiers.len() <= 32
            && self.tiers.iter().all(|t| t.above > 0 && t.rates.valid())
            && self.tiers.windows(2).all(|w| w[0].above < w[1].above)
    }
    pub fn for_input(&self, input: u64) -> &Rates {
        self.tiers
            .iter()
            .rev()
            .find(|tier| input > tier.above)
            .map_or(&self.base, |tier| &tier.rates)
    }
    pub(super) fn from_cost(data: &Value, source: Source) -> Option<Self> {
        if data["currency"]
            .as_str()
            .is_some_and(|s| !s.eq_ignore_ascii_case("USD"))
        {
            return None;
        }
        let mut tiers = Vec::new();
        for row in data["tiers"].as_array().into_iter().flatten() {
            if row["tier"]["type"] != "context" {
                continue;
            }
            tiers.push(Tier {
                above: row["tier"]["size"].as_u64()?,
                rates: Rates::parse(row)?,
            });
        }
        if tiers.is_empty() && data["context_over_200k"].is_object() {
            tiers.push(Tier {
                above: 200_000,
                rates: Rates::parse(&data["context_over_200k"])?,
            });
        }
        tiers.sort_by_key(|tier| tier.above);
        let pricing = Self {
            source,
            base: Rates::parse(data)?,
            tiers,
        };
        pricing.valid().then_some(pricing)
    }
    pub(super) fn provider(row: &Value) -> Option<Self> {
        let rates = &row["pricing"];
        if rates["currency"]
            .as_str()
            .is_some_and(|s| !s.eq_ignore_ascii_case("USD"))
        {
            return None;
        }
        // OpenRouter-compatible prompt and completion fields are dollars per token.
        if rates["prompt"].is_null() && rates["completion"].is_null() {
            return Self::from_cost(&row["cost"], Source::Provider);
        }
        let unit = 1_000_000.;
        let base = Rates {
            input: amount(&rates["prompt"], unit)?,
            output: amount(&rates["completion"], unit)?,
            cache_read: amount(&rates["input_cache_read"], unit),
            cache_write: amount(&rates["input_cache_write"], unit),
            cache_write_1h: None,
        };
        Some(Self {
            source: Source::Provider,
            base,
            tiers: vec![],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn distinguishes_usd_per_token_from_per_million_and_unknown() {
        let quote = Pricing::provider(&json!({"pricing":{"prompt":"0.000002","completion":"0.000008","input_cache_read":"0.00000025"}})).unwrap();
        assert_eq!(
            (quote.base.input, quote.base.output, quote.base.cache_read),
            (2.0, 8.0, Some(0.25))
        );
        for bad in [
            json!({"cost":{"input":1}}),
            json!({"pricing":{"prompt":"NaN","completion":0}}),
            json!({"cost":{"input":1,"output":2,"currency":"EUR"}}),
            json!({"pricing":{"prompt":-1,"completion":1}}),
        ] {
            assert!(Pricing::provider(&bad).is_none());
        }
        let tiered=Pricing::provider(&json!({"cost":{"input":0,"output":0,"tiers":[{"tier":{"type":"context","size":50},"input":4,"output":10}]}})).unwrap();
        assert_eq!(tiered.for_input(50).input, 0.0);
        assert_eq!(tiered.for_input(51).output, 10.0);
    }
}
