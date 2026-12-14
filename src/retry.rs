//! Automatic retry of `GET` and `HEAD` requests, as the auto_retry spec
//! defines it:
//! <https://github.com/supabase/sdk/blob/main/packages/capability-matrix/specs/database/configuration/auto_retry.md>
//!
//! A request is sent again after a network failure or a `503` or `520`, at
//! most 4 attempts in all. Before the n-th retry it waits `Retry-After`, or a
//! random time up to `min(30 s, 1 s × 2^(n−1))`, and it sends
//! `X-Retry-Count: n`.

use std::time::{Duration, SystemTime};

use http::{HeaderValue, Method, StatusCode};
use reqwest::{Client, Request};

use crate::{Error, Response};

/// The attempts of one request, the first included.
const MAX_ATTEMPTS: u32 = 4;
/// The longest wait before one retry.
const MAX_WAIT: Duration = Duration::from_secs(30);

/// Whether a request with `method` may be sent again: a write could take
/// effect twice, and PostgREST takes no idempotency key.
pub(crate) fn may_retry(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD)
}

/// Sends `request` with `client`, and sends it again as the spec says.
/// `request` is a `GET` or `HEAD`, so its body, if any, is in memory.
pub(crate) async fn send(client: &Client, request: Request) -> crate::Result<Response> {
    let mut retries = 0;
    loop {
        let mut attempt = request
            .try_clone()
            .expect("a GET or HEAD request has no streamed body");
        if retries > 0 {
            attempt
                .headers_mut()
                .insert("X-Retry-Count", HeaderValue::from(retries));
        }
        let outcome = client.execute(attempt).await;
        let transient = match &outcome {
            Ok(resp) => is_transient(resp.status()),
            Err(error) => is_network_failure(error),
        };
        let retry_after = outcome
            .as_ref()
            .ok()
            .and_then(|resp| resp.headers().get(http::header::RETRY_AFTER))
            .and_then(|value| value.to_str().ok());
        let wait = (transient && retries + 1 < MAX_ATTEMPTS)
            .then(|| delay(retries + 1, retry_after, now(), random()))
            .flatten();
        let Some(wait) = wait else {
            return outcome.map(Response::new).map_err(Error::request);
        };
        // Drop a retried response unread: its body may never end.
        drop(outcome);
        sleep(wait).await;
        retries += 1;
    }
}

/// `503` and `520` (a proxy's unknown error) are transient. Every other
/// status, `500` included, is the database's answer.
fn is_transient(status: StatusCode) -> bool {
    status == StatusCode::SERVICE_UNAVAILABLE || status.as_u16() == 520
}

/// A failure before a response arrived: no connection, a dropped
/// connection, or the timeout of the attempt. reqwest reports a failed
/// connection as a request error too, also on wasm32, where it has no
/// `is_connect`.
fn is_network_failure(error: &reqwest::Error) -> bool {
    error.is_timeout() || error.is_request()
}

/// The wait before retry `retry` (1 for the first), or `None` when the
/// response is the result: `Retry-After` asks for more than 30 seconds.
///
/// A `Retry-After` of delta-seconds or an HTTP-date, from `now`, is waited
/// exactly. One with no usable time (`0`, a past date, or a value that does
/// not parse) and a network failure (`None`) get a random wait:
/// `random` (from 0 to 1) times `min(30 s, 1 s × 2^(retry − 1))`.
fn delay(retry: u32, retry_after: Option<&str>, now: SystemTime, random: f64) -> Option<Duration> {
    let asked = retry_after.and_then(|value| {
        let value = value.trim();
        if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
            // Delta-seconds; too many for a `u64` is over 30 s too.
            let seconds = value.parse().unwrap_or(u64::MAX);
            return Some(Duration::from_secs(seconds));
        }
        httpdate::parse_http_date(value)
            .ok()?
            .duration_since(now)
            .ok()
    });
    match asked {
        Some(wait) if wait > MAX_WAIT => None,
        Some(wait) if !wait.is_zero() => Some(wait),
        _ => {
            let bound = Duration::from_secs(1u64 << (retry - 1).min(5)).min(MAX_WAIT);
            Some(bound.mul_f64(random.clamp(0.0, 1.0)))
        }
    }
}

// The targets where reqwest uses the JavaScript `fetch` (as in
// `RequestError::is_connect`) use JavaScript's clock, random numbers and
// timer; the others run on Tokio, as reqwest's native client does.
#[cfg(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none")))]
use js::{now, random, sleep};
#[cfg(not(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none"))))]
use native::{now, random, sleep};

#[cfg(not(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none"))))]
mod native {
    use std::{
        hash::{BuildHasher, Hasher},
        time::{Duration, SystemTime},
    };

    pub(super) fn now() -> SystemTime {
        SystemTime::now()
    }

    /// A random number from 0 to 1. A new `RandomState` has random keys, so
    /// clients that lost the same connection wait for different times.
    pub(super) fn random() -> f64 {
        let bits = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        (bits >> 11) as f64 / (1u64 << 53) as f64
    }

    pub(super) async fn sleep(wait: Duration) {
        tokio::time::sleep(wait).await;
    }
}

#[cfg(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none")))]
mod js {
    use std::time::{Duration, SystemTime};

    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_name = setTimeout)]
        fn set_timeout(callback: &js_sys::Function, milliseconds: i32) -> JsValue;
    }

    /// `SystemTime::now` panics here.
    pub(super) fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_millis(js_sys::Date::now() as u64)
    }

    pub(super) fn random() -> f64 {
        js_sys::Math::random()
    }

    pub(super) async fn sleep(wait: Duration) {
        // A wait is at most 30 seconds, so the milliseconds fit an `i32`.
        let milliseconds = wait.as_millis() as i32;
        let promise = js_sys::Promise::new(&mut |resolve, _| {
            set_timeout(&resolve, milliseconds);
        });
        let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: SystemTime = SystemTime::UNIX_EPOCH;
    const SECOND: Duration = Duration::from_secs(1);

    fn date(after_now: Duration) -> String {
        httpdate::fmt_http_date(NOW + after_now)
    }

    #[test]
    fn only_get_and_head_retry() {
        assert!(may_retry(&Method::GET));
        assert!(may_retry(&Method::HEAD));
        for method in [Method::POST, Method::PATCH, Method::PUT, Method::DELETE] {
            assert!(!may_retry(&method), "{method}");
        }
    }

    #[test]
    fn only_503_and_520_are_transient() {
        assert!(is_transient(StatusCode::SERVICE_UNAVAILABLE));
        assert!(is_transient(StatusCode::from_u16(520).unwrap()));
        for status in [500, 502, 504, 429, 404] {
            assert!(
                !is_transient(StatusCode::from_u16(status).unwrap()),
                "{status}"
            );
        }
    }

    /// Random waits up to 1 s, 2 s and 4 s, from 0.
    #[test]
    fn a_random_wait_doubles_its_bound() {
        assert_eq!(delay(1, None, NOW, 1.0), Some(SECOND));
        assert_eq!(delay(2, None, NOW, 1.0), Some(2 * SECOND));
        assert_eq!(delay(3, None, NOW, 1.0), Some(4 * SECOND));
        assert_eq!(delay(3, None, NOW, 0.5), Some(2 * SECOND));
        assert_eq!(delay(1, None, NOW, 0.0), Some(Duration::ZERO));
        // The bound never passes 30 s.
        assert_eq!(delay(10, None, NOW, 1.0), Some(30 * SECOND));
    }

    #[test]
    fn retry_after_is_waited_exactly() {
        assert_eq!(delay(1, Some("5"), NOW, 0.0), Some(5 * SECOND));
        assert_eq!(delay(3, Some("30"), NOW, 0.0), Some(30 * SECOND));
        assert_eq!(
            delay(1, Some(&date(10 * SECOND)), NOW, 0.0),
            Some(10 * SECOND)
        );
    }

    #[test]
    fn retry_after_over_30_seconds_stops() {
        assert_eq!(delay(1, Some("31"), NOW, 0.5), None);
        assert_eq!(delay(1, Some(&date(60 * SECOND)), NOW, 0.5), None);
        // Too many seconds for a `u64` is still over 30 s.
        assert_eq!(delay(1, Some("99999999999999999999"), NOW, 0.5), None);
    }

    /// `0`, a past date and a value that does not parse carry no usable
    /// time: the random wait applies.
    #[test]
    fn retry_after_without_a_usable_time_waits_at_random() {
        let past = httpdate::fmt_http_date(SystemTime::UNIX_EPOCH + 10 * SECOND);
        let later = SystemTime::UNIX_EPOCH + 20 * SECOND;
        assert_eq!(delay(2, Some("0"), NOW, 0.5), Some(SECOND));
        assert_eq!(delay(2, Some(&past), later, 0.5), Some(SECOND));
        assert_eq!(delay(2, Some("soon"), NOW, 0.5), Some(SECOND));
        assert_eq!(delay(2, Some("-1"), NOW, 0.5), Some(SECOND));
        // Delta-seconds are digits only.
        assert_eq!(delay(2, Some("+5"), NOW, 0.5), Some(SECOND));
    }

    #[test]
    fn random_is_from_0_to_1_and_varies() {
        let values: Vec<f64> = (0..20).map(|_| random()).collect();
        assert!(values.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(values.windows(2).any(|w| w[0] != w[1]));
    }
}
