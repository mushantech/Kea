//! A request can involve several model replies, reviews and delegated calls.
//! Price each successful reply at its own input tier before adding the totals.
use super::{Connection, Value, json};
use crate::config::{Pricing, Source};

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Usage {
    /// Total input, inclusive of reads and both types of cache creation.
    pub input: u64,
    pub output: u64,
    pub read: u64,
    pub write: u64,
    pub long_write: u64,
}

impl Usage {
    pub fn chat(raw: &Value) -> Option<Self> {
        Some(Self {
            input: raw["prompt_tokens"].as_u64()?,
            output: raw["completion_tokens"].as_u64()?,
            read: raw["prompt_tokens_details"]["cached_tokens"]
                .as_u64()
                .or_else(|| raw["prompt_cache_hit_tokens"].as_u64())
                .unwrap_or_default(),
            ..Default::default()
        })
    }
    pub fn responses(raw: &Value) -> Option<Self> {
        Some(Self {
            input: raw["input_tokens"].as_u64()?,
            output: raw["output_tokens"].as_u64()?,
            read: raw["input_tokens_details"]["cached_tokens"]
                .as_u64()
                .unwrap_or_default(),
            ..Default::default()
        })
    }
    pub fn event(self) -> Value {
        json!({"kind":"usage","input":self.input,"output":self.output,
            "cached":self.read.saturating_add(self.write),"cacheRead":self.read,"cacheWrite":self.write})
    }
    fn bill(self, pricing: &Pricing) -> Option<f64> {
        let rates = pricing.for_input(self.input);
        let fresh = self.input.checked_sub(self.read)?.checked_sub(self.write)?;
        let short = self.write.checked_sub(self.long_write)?;
        let fee = |n: u64, rate: Option<f64>| {
            if n == 0 {
                Some(0.)
            } else {
                Some(n as f64 * rate?)
            }
        };
        let subtotal = fresh as f64 * rates.input
            + self.output as f64 * rates.output
            + fee(self.read, rates.cache_read)?
            + fee(short, rates.cache_write)?
            + fee(self.long_write, rates.cache_write_1h)?;
        Some(subtotal / 1_000_000.)
    }
    fn add(&mut self, other: Self) -> Option<()> {
        self.input = self.input.checked_add(other.input)?;
        self.output = self.output.checked_add(other.output)?;
        self.read = self.read.checked_add(other.read)?;
        self.write = self.write.checked_add(other.write)?;
        self.long_write = self.long_write.checked_add(other.long_write)?;
        self.input.checked_add(self.output)?;
        Some(())
    }
}

pub(in crate::agent) enum Review {
    Permission,
    Goal,
}

#[derive(Default)]
struct Checks {
    count: u64,
    reported: u64,
    tokens: u64,
}

impl Checks {
    fn tokens(&self) -> Option<u64> {
        (self.reported == self.count).then_some(self.tokens)
    }
}

#[derive(Default)]
pub(super) struct Meter {
    local: u64,
    permissions: Checks,
    goals: Checks,
    requests: u64,
    interrupted: u64,
    reports: u64,
    priced: u64,
    totals: Usage,
    usd: f64,
}
impl Meter {
    // These are logical checks. A rejected model request can have no usage.
    // Do not count a missing report as free or add it to the total twice.
    pub(super) fn review(&mut self, purpose: Review, usage: Option<Usage>) {
        let checks = match purpose {
            Review::Permission => &mut self.permissions,
            Review::Goal => &mut self.goals,
        };
        checks.count += 1;
        if let Some(tokens) = usage
            .and_then(|u| u.input.checked_add(u.output))
            .and_then(|tokens| checks.tokens.checked_add(tokens))
        {
            checks.tokens = tokens;
            checks.reported += 1;
        }
    }
    pub(super) fn interrupted(&mut self) {
        self.interrupted += 1;
    }
    pub(super) fn record(&mut self, usage: Option<Usage>, prices: Option<&Pricing>) {
        self.requests += 1;
        let Some(record) = usage else { return };
        let mut totals = self.totals;
        if totals.add(record).is_none() {
            return;
        }
        self.totals = totals;
        self.reports += 1;
        if let Some(usd) = prices.and_then(|p| record.bill(p)) {
            self.usd += usd;
            self.priced += 1;
        }
    }
    fn write(&self, event: &mut Value, source: Option<Source>, subscription: bool) {
        let complete = self.requests == self.reports;
        event["tokens"] = json!(complete.then(|| self.totals.input + self.totals.output));
        // Keep the measured totals and historical estimate with this answer.
        // Never reprice an old turn when the user changes models or channels.
        event["cost"] = json!({
            "localChecks":self.local,
            "permissionReviews":self.permissions.count,"permissionTokens":self.permissions.tokens(),
            "goalChecks":self.goals.count,"goalTokens":self.goals.tokens(),
            "requests":self.requests,"reported":self.reports,"interrupted":self.interrupted,"source":source,"equivalent":subscription,
            "inputTokens":self.totals.input,"outputTokens":self.totals.output,
            "cacheReadTokens":self.totals.read,"cacheWriteTokens":self.totals.write,
            "usd":(self.requests>0 && self.priced==self.requests).then_some(self.usd)
        });
    }
}

impl Connection<'_> {
    pub(in crate::agent) fn local_check(&self) {
        self.meter.lock().unwrap_or_else(|e| e.into_inner()).local += 1;
    }
    pub(in crate::agent) fn account(&self, event: &mut Value) {
        let source = self.pricing.as_ref().map(|p| p.source);
        self.meter.lock().unwrap_or_else(|e| e.into_inner()).write(
            event,
            source,
            self.config.is_subscription(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn prices() -> Pricing {
        serde_json::from_value(json!({
          "source":"provider","input":2,"output":10,"cache_read":0.5,"cache_write":3,"cache_write_1h":4,
          "tiers":[{"above":100,"input":5,"output":20,"cache_read":1}]
        })).unwrap()
    }
    #[test]
    fn respects_inclusive_cache_counts_and_per_request_context_tiers() {
        let pricing = prices();
        let mut meter = Meter::default();
        let base = Usage {
            input: 100,
            output: 2,
            read: 20,
            write: 10,
            long_write: 4,
        };
        let large=Usage::responses(&json!({"input_tokens":150,"output_tokens":1,"input_tokens_details":{"cached_tokens":40}})).unwrap();
        meter.record(Some(base), Some(&pricing));
        meter.record(Some(large), Some(&pricing));
        let mut event = json!({});
        meter.write(&mut event, Some(pricing.source), true);
        assert_eq!(event["tokens"], 253);
        assert_eq!(event["cost"]["cacheReadTokens"], 60);
        assert_eq!(event["cost"]["equivalent"], true);
        // 70*2 + 2*10 + 20*0.5 + 6*3 + 4*4, then 110*5 + 1*20 + 40*1.
        assert!((event["cost"]["usd"].as_f64().unwrap() - 0.000814).abs() < 1e-12);
        meter.interrupted();
        meter.write(&mut event, Some(pricing.source), false);
        assert_eq!(event["cost"]["interrupted"], 1);
        assert_eq!(event["tokens"], 253);
        assert_eq!(event["cost"]["requests"], 2);
        meter.record(
            Some(Usage {
                input: u64::MAX,
                ..base
            }),
            Some(&pricing),
        );
        meter.write(&mut event, Some(pricing.source), false);
        assert_eq!(event["cost"]["inputTokens"], 250);
        assert!(event["tokens"].is_null());
        meter.record(None, Some(&pricing));
        meter.write(&mut event, Some(pricing.source), false);
        assert!(event["cost"]["usd"].is_null() && event["tokens"].is_null());
    }
    #[test]
    fn incomplete_rates_or_invalid_counters_are_never_charged_as_zero() {
        let mut p = prices();
        p.base.cache_read = None;
        let hit=Usage::chat(&json!({"prompt_tokens":10,"completion_tokens":1,"prompt_tokens_details":{"cached_tokens":3}})).unwrap();
        assert_eq!(hit.bill(&p), None);
        assert_eq!(Usage { read: 99, ..hit }.bill(&prices()), None);
        let mut meter = Meter::default();
        meter.record(Some(hit), None);
        let mut event = json!({});
        meter.write(&mut event, None, false);
        assert_eq!(event["tokens"], 11);
        assert!(event["cost"]["usd"].is_null());
    }
}
