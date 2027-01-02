//! Retry only one stateless model request. The tool loop and its receipts
//! stay outside this module. A cancelled or superseded countdown cannot wake
//! a later request, even if a client replays the old button click.
use super::{
    Connection, Feed, INVALID_TURN, NETWORK, Problem, RATE_LIMIT, Result, Turn, Value, json,
};
use reqwest::{StatusCode, header::RETRY_AFTER};
use std::{
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::oneshot;

const QUOTA: Problem = Problem(
    StatusCode::TOO_MANY_REQUESTS,
    "Provider quota exhausted. Check billing or choose another channel.",
);
const PLAN_LIMIT: Problem = Problem(
    StatusCode::TOO_MANY_REQUESTS,
    "ChatGPT shared usage limit reached. Wait for the reset or open Manage ChatGPT usage in Settings. You can also select another channel.",
);
const PLAN_AUTH: Problem = Problem(
    StatusCode::UNAUTHORIZED,
    "ChatGPT plan access is unavailable. Check token sharing in ChatGPT and reconnect this account in Settings.",
);
const PLAN_MODEL: Problem = Problem(
    StatusCode::BAD_REQUEST,
    "This model is unavailable for ChatGPT sharing. Refresh models in Settings and choose another one.",
);
const LATER: Problem = Problem(
    StatusCode::TOO_MANY_REQUESTS,
    "The provider requested a longer pause. Wait before retrying or switch channels.",
);
const TEMPORARY: Problem = Problem(
    StatusCode::SERVICE_UNAVAILABLE,
    "The model service is temporarily unavailable. Check the channel and try again.",
);
const LIMIT: u32 = 5;
pub(super) fn unavailable(err: Problem) -> bool {
    matches!(
        err,
        RATE_LIMIT | PLAN_MODEL | TEMPORARY | crate::error::LARGE
    )
}

#[derive(Default)]
pub struct Recovery(Mutex<Option<(String, oneshot::Sender<()>)>>);
impl Recovery {
    pub fn now(&self, ticket: &str) -> bool {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|(key, _)| key == ticket)
            && let Some((_, tx)) = slot.take()
        {
            return tx.send(()).is_ok();
        }
        false
    }
    async fn wait(
        &self,
        delay: Duration,
        mut event: Value,
        feed: &Feed<'_>,
        manual: bool,
    ) -> Result<()> {
        let ticket = crate::storage::new_id()?;
        let (tx, rx) = oneshot::channel();
        if manual {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some((ticket.clone(), tx));
            event["ticket"] = json!(ticket);
        }
        let when = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            + delay;
        event["retryAt"] = json!(when.as_millis() as u64);
        event["seconds"] = json!(delay.as_millis().div_ceil(1000) as u64);
        feed.emit(event);
        if manual {
            tokio::select! { _=tokio::time::sleep(delay)=>{}, _=rx=>{} }
            let _ = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        } else {
            tokio::time::sleep(delay).await;
        }
        feed.emit(json!({"kind":"retrying"}));
        Ok(())
    }
}
fn after(s: &str) -> Option<Duration> {
    if let Ok(seconds) = s.trim().parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let date = httpdate::parse_http_date(s).ok()?;
    Some(date.duration_since(SystemTime::now()).unwrap_or_default())
}
pub(super) fn delay(response: &reqwest::Response) -> Option<Duration> {
    response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(after)
        .or_else(|| {
            response
                .headers()
                .get("retry-after-ms")?
                .to_str()
                .ok()?
                .trim()
                .parse::<u64>()
                .ok()
                .map(Duration::from_millis)
        })
}
pub(super) fn status(code: StatusCode) -> Problem {
    match code.as_u16() {
        408 | 425 | 500 | 502..=504 | 520..=524 | 529 => TEMPORARY,
        429 => RATE_LIMIT,
        _ => super::REJECTED,
    }
}
pub(super) fn stream_error(packet: &Value) -> Problem {
    let err = if packet["error"].is_object() {
        &packet["error"]
    } else {
        packet
    };
    // Gateways can send a generic code plus a more specific type. Never
    // spend the retry budget on hard account limits or expired credentials.
    let fields = [err["code"].as_str(), err["type"].as_str()];
    let has = |keys: &[&str]| fields.iter().flatten().any(|field| keys.contains(field));
    if has(&[
        "subscription_sharing_usage_limit_exceeded",
        "subscription_sharing_credits_exhausted",
    ]) {
        PLAN_LIMIT
    } else if has(&["subscription_sharing_model_not_eligible"]) {
        PLAN_MODEL
    } else if has(&[
        "subscription_sharing_consent_required",
        "subscription_sharing_not_eligible",
        "subscription_sharing_not_enabled",
        "subscription_sharing_agent_not_trusted",
        "subscription_sharing_account_email_mismatch",
        "subscription_sharing_agent_metadata_missing",
    ]) {
        PLAN_AUTH
    } else if has(&[
        "insufficient_quota",
        "billing_error",
        "billing_hard_limit_reached",
        "usage_limit_reached",
        "insufficient_chatgpt_quota",
        "quota_exceeded",
        "credit_balance_too_low",
    ]) {
        QUOTA
    } else if has(&[
        "authentication_error",
        "permission_error",
        "invalid_api_key",
        "expired_token",
        "token_expired",
        "invalid_token",
    ]) {
        crate::error::CONFIG
    } else if has(&["context_length_exceeded", "model_context_window_exceeded"]) {
        crate::error::LARGE
    } else if has(&["rate_limit_error", "rate_limit_exceeded", "rate_limited"]) {
        RATE_LIMIT
    } else if has(&[
        "server_error",
        "api_error",
        "overloaded_error",
        "timeout",
        "service_unavailable",
    ]) {
        TEMPORARY
    } else {
        INVALID_TURN
    }
}
pub(super) async fn refusal(response: reqwest::Response, fallback: Problem) -> Problem {
    if let Ok(bytes) = super::limited(response, 64 * 1024).await
        && let Ok(error) = serde_json::from_slice::<Value>(&bytes)
    {
        let classified = stream_error(&error);
        if matches!(
            classified,
            QUOTA
                | PLAN_LIMIT
                | PLAN_AUTH
                | PLAN_MODEL
                | crate::error::CONFIG
                | crate::error::LARGE
        ) {
            return classified;
        }
    }
    fallback
}

impl Connection<'_> {
    pub(super) async fn request(
        &self,
        mut raw: String,
        step: u32,
        feed: &Feed<'_>,
        progress: Option<&Feed<'_>>,
    ) -> Result<Turn> {
        let mut retry = 0;
        loop {
            let mut requested = None;
            let result = self.attempt(&raw, step, feed, &mut requested).await;
            let error = match result {
                Ok(turn) => {
                    self.meter
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .record(turn.usage, self.pricing.as_ref());
                    return Ok(turn);
                }
                Err(super::USAGE_UNSUPPORTED) => {
                    // Retry only an explicit pre-stream rejection of this
                    // optional field. Never retry a partial successful reply.
                    let mut body: Value = serde_json::from_str(&raw).map_err(|_| INVALID_TURN)?;
                    body.as_object_mut()
                        .and_then(|b| b.remove("stream_options"))
                        .ok_or(INVALID_TURN)?;
                    self.include_usage
                        .store(false, std::sync::atomic::Ordering::Relaxed);
                    raw = body.to_string();
                    continue;
                }
                Err(e) => e,
            };
            let Some((observer, control)) = progress.and_then(|f| f.recovery.map(|c| (f, c)))
            else {
                return Err(error);
            };
            if retry >= LIMIT || !matches!(error, NETWORK | TEMPORARY | RATE_LIMIT) {
                return Err(error);
            }
            if requested.is_some_and(|v| v.as_secs() > 300) {
                return Err(LATER);
            }
            let base = Duration::from_secs(1 << retry);
            let jitter = Duration::from_millis(getrandom::u32().unwrap_or_default() as u64 % 250);
            let delay = (base + jitter).max(requested.unwrap_or_default());
            retry += 1;
            let reason = if error == NETWORK {
                "network"
            } else if error == RATE_LIMIT {
                "rate"
            } else {
                "service"
            };
            let event = json!({"kind":"retry","turn":step,"attempt":retry,"limit":LIMIT,"reason":reason,"partial":step>0});
            control
                .wait(
                    delay,
                    event,
                    observer,
                    requested.is_none() && error != RATE_LIMIT,
                )
                .await?;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_backoff_and_nonretryable_errors() {
        assert_eq!(after("19"), Some(Duration::from_secs(19)));
        assert_eq!(after("Wed, 21 Oct 2015 07:28:00 GMT"), Some(Duration::ZERO));
        assert_eq!(after("n/a"), None);
        assert_eq!(status(StatusCode::SERVICE_UNAVAILABLE), TEMPORARY);
        assert_eq!(
            stream_error(&json!({"error":{"code":"insufficient_quota"}})),
            QUOTA
        );
        assert_eq!(
            stream_error(&json!({"error":{"type":"authentication_error"}})),
            crate::error::CONFIG
        );
        for kind in [
            "usage_limit_reached",
            "billing_hard_limit_reached",
            "insufficient_chatgpt_quota",
        ] {
            assert_eq!(
                stream_error(&json!({"error":{"code":"rate_limit_exceeded","type":kind}})),
                QUOTA
            );
        }
        assert_eq!(
            stream_error(&json!({"code":"expired_token","type":"server_error"})),
            crate::error::CONFIG
        );
        assert_eq!(
            stream_error(&json!({"code":"unavailable","type":"overloaded_error"})),
            TEMPORARY
        );
        assert_eq!(
            stream_error(
                &json!({"error":{"code":"subscription_sharing_usage_limit_exceeded","type":"rate_limit_error"}})
            ),
            PLAN_LIMIT
        );
        assert_eq!(
            stream_error(&json!({"code":"subscription_sharing_model_not_eligible"})),
            PLAN_MODEL
        );
        assert_eq!(
            stream_error(&json!({"type":"subscription_sharing_consent_required"})),
            PLAN_AUTH
        );
        assert_eq!(status(StatusCode::FOUND), super::super::REJECTED);
    }
    #[tokio::test]
    async fn countdown_click_is_scoped_and_consumed_once() -> Result<()> {
        let gate = Recovery::default();
        let handler = |v: &Value| {
            if let Some(ticket) = v["ticket"].as_str() {
                assert!(!gate.now("another"));
                assert!(gate.now(ticket));
                assert!(!gate.now(ticket));
            }
        };
        let feed = Feed::observe(&handler);
        tokio::time::timeout(
            Duration::from_secs(1),
            gate.wait(
                Duration::from_secs(60),
                json!({"kind":"retry"}),
                &feed,
                true,
            ),
        )
        .await
        .unwrap()?;
        assert_eq!(feed.history()[1]["kind"], "retrying");
        Ok(())
    }
}
