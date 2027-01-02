//! The answers of GitHub: whether it accepted a request, and when a rate
//! limit resets.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use jiff::Timestamp;
use reqwest::header::{HeaderMap, RETRY_AFTER};
use reqwest::{RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::forge::{Forbidden, RateLimited};

/// How many seconds to wait at a rate limit if GitHub does not say.
const LIMIT_WAIT: i64 = 60;

/// The answer `body` to `what`, taken apart.
pub(super) fn parsed<T: DeserializeOwned>(body: &str, what: &str) -> Result<T> {
    serde_json::from_str(body).with_context(|| format!("unexpected answer from GitHub to {what}"))
}

pub(super) fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

/// When the rate limit that the headers of an answer tell of is over.
pub(super) fn limited_until(headers: &HeaderMap) -> Option<Timestamp> {
    let number = |name: &str| header(headers, name)?.parse::<i64>().ok();
    let second = match number(RETRY_AFTER.as_str()) {
        Some(wait) => Timestamp::now().as_second().checked_add(wait)?,
        None if number("x-ratelimit-remaining") == Some(0) => number("x-ratelimit-reset")?,
        None => return None,
    };
    Timestamp::from_second(second).ok()
}

/// Whether the message of a refusal is about a rate limit.
pub(super) fn names_limit(message: &str) -> bool {
    message.to_ascii_lowercase().contains("rate limit")
}

impl RateLimited {
    /// The refusal `message`; `until` unless GitHub did not say.
    pub(super) fn new(message: String, until: Option<Timestamp>) -> Self {
        let wait = || Timestamp::from_second(Timestamp::now().as_second() + LIMIT_WAIT);
        Self {
            message,
            until: until.or_else(|| wait().ok()).unwrap_or_default(),
        }
    }
}

/// What to say if no answer came to `what`.
fn unreached(what: &str) -> String {
    format!("can't reach GitHub to {what}")
}

/// Sends `request`.
pub(super) async fn reach(request: RequestBuilder, what: &str) -> Result<Response> {
    request.send().await.with_context(|| unreached(what))
}

/// Whether GitHub can't answer for the moment, can't be reached at all, or
/// closed the connection before it answered, so that another try may help.
fn passing(sent: &reqwest::Result<Response>) -> bool {
    match sent {
        Ok(response) => matches!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR
                | StatusCode::BAD_GATEWAY
                | StatusCode::SERVICE_UNAVAILABLE
                | StatusCode::GATEWAY_TIMEOUT
        ),
        // A try that ran into the time limit took long already.
        Err(error) => error.is_request() && !error.is_timeout(),
    }
}

/// Sends `request`, and again after each of `pauses` while GitHub can't
/// answer for the moment or the connection to it fails.
pub(super) async fn reach_again(
    request: RequestBuilder,
    what: &str,
    pauses: &[Duration],
) -> Result<Response> {
    for pause in pauses {
        let again = request.try_clone().expect("a body in memory");
        let sent = again.send().await;
        if !passing(&sent) {
            return sent.with_context(|| unreached(what));
        }
        tokio::time::sleep(*pause).await;
    }
    reach(request, what).await
}

/// What `read` gives, read again after each of `pauses` while it is not
/// `done`: GitHub may answer for a moment from a copy that lags behind.
/// After the last pause, the last answer.
pub(super) async fn read_until<T, R: Future<Output = Result<T>>>(
    pauses: &[Duration],
    read: impl Fn() -> R,
    done: impl Fn(&T) -> bool,
) -> Result<T> {
    let mut answer = read().await?;
    for pause in pauses {
        if done(&answer) {
            break;
        }
        tokio::time::sleep(*pause).await;
        answer = read().await?;
    }
    Ok(answer)
}

/// `response` if GitHub did what was asked; otherwise why not.
pub(super) async fn accepted(response: Response, what: &str) -> Result<Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let headers = response.headers();
    let until = limited_until(headers);
    let spent = headers.contains_key(RETRY_AFTER)
        || header(headers, "x-ratelimit-remaining") == Some("0")
        || status == StatusCode::TOO_MANY_REQUESTS;
    let body: Value = response.json().await.unwrap_or_default();
    let message = body["message"].as_str().unwrap_or("no message");
    let refusal = format!("GitHub refused to {what}: {status}: {message}");
    if matches!(
        status,
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
    ) {
        // A rate limit may be a 403 too, but says nothing about the token.
        // Some name it only in the message.
        if spent || names_limit(message) {
            return Err(RateLimited::new(refusal, until).into());
        }
        return Err(Forbidden(refusal).into());
    }
    bail!(refusal)
}
