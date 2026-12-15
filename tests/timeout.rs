//! The request timeout of `Postgrest::timeout`
//! (database.configuration.request_timeout).

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use std::time::{Duration, Instant};

use common::{REST_URL, invalid_token, received, server_responding};
use postgrest::{Error, Postgrest};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

/// An empty list of rows, after `delay`.
fn slow_rows(delay: Duration) -> ResponseTemplate {
    ResponseTemplate::new(200)
        .set_body_string("[]")
        .set_delay(delay)
}

#[track_caller]
fn assert_timeout<T: std::fmt::Debug>(result: postgrest::Result<T>) {
    match result {
        Err(Error::Request(error)) if error.is_timeout() => {}
        other => panic!("expected a timeout, got {other:?}"),
    }
}

#[tokio::test]
async fn a_slow_response_times_out() {
    let server = server_responding(slow_rows(Duration::from_secs(2))).await;

    let client = Postgrest::new(server.uri()).timeout(Duration::from_millis(100));

    assert_timeout(client.from("users").select("*").execute::<Value>().await);
}

#[tokio::test]
async fn a_fast_response_does_not_time_out() {
    let client = Postgrest::new(REST_URL).timeout(Duration::from_secs(10));

    let rows: Vec<Value> = client
        .from("users")
        .select("username")
        .eq("username", "supabot")
        .execute()
        .await
        .unwrap();

    assert_eq!(rows, [json!({"username": "supabot"})]);
}

/// Against PostgREST: a call that takes longer than the timeout fails.
#[tokio::test]
async fn a_slow_call_times_out() {
    let client = Postgrest::new(REST_URL).timeout(Duration::from_millis(200));

    assert_timeout(
        client
            .rpc("sleep", &json!({"seconds": 2}))
            .execute::<Value>()
            .await,
    );
}

/// Against PostgREST: the timeout is one deadline for the whole request, so
/// a `GET` that times out is not sent again (auto_retry spec: "A timeout the
/// caller set for the whole request is a cancellation").
#[tokio::test]
async fn a_slow_get_call_times_out_once() {
    let client = Postgrest::new(REST_URL).timeout(Duration::from_millis(500));

    let start = Instant::now();
    let result = client
        .rpc("sleep", &json!({"seconds": 2}))
        .get()
        .execute::<Value>()
        .await;

    assert_timeout(result);
    assert!(
        start.elapsed() < Duration::from_millis(1500),
        "{:?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn an_attempt_that_times_out_is_not_retried() {
    let server = server_responding(slow_rows(Duration::from_secs(2))).await;
    let client = Postgrest::new(server.uri()).timeout(Duration::from_millis(300));

    assert_timeout(client.from("users").select("*").execute::<Value>().await);
    assert_eq!(received(&server).await.len(), 1);
}

/// A retry whose wait would pass the deadline is not made: the last
/// response is the result, before the deadline.
#[tokio::test]
async fn the_timeout_covers_the_waits_between_attempts() {
    let server =
        server_responding(ResponseTemplate::new(503).insert_header("Retry-After", "1")).await;
    let client = Postgrest::new(server.uri()).timeout(Duration::from_millis(1500));

    let start = Instant::now();
    let result = client.from("users").select("*").execute::<Value>().await;

    let Err(Error::Api(error)) = result else {
        panic!("expected the 503, got {result:?}");
    };
    assert_eq!(error.status, 503);
    assert!(
        start.elapsed() < Duration::from_millis(1500),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(received(&server).await.len(), 2);
}

/// The request sent again with a renewed access token gets what is left of
/// the deadline, not a timeout of its own.
#[tokio::test]
async fn the_token_renewal_shares_the_deadline() {
    let server = MockServer::start().await;
    Mock::given(matchers::any())
        .respond_with(invalid_token().set_delay(Duration::from_millis(300)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(matchers::any())
        .respond_with(slow_rows(Duration::from_millis(300)))
        .mount(&server)
        .await;
    let client = Postgrest::new(server.uri())
        .timeout(Duration::from_millis(450))
        .access_token(|| async { Ok::<_, std::io::Error>("token") });

    assert_timeout(client.from("users").select("*").execute::<Value>().await);
    assert_eq!(received(&server).await.len(), 2);
}

/// The time the access token callback takes counts toward the deadline.
#[tokio::test]
async fn the_access_token_callback_counts_toward_the_deadline() {
    let server = server_responding(slow_rows(Duration::from_millis(300))).await;
    let client = Postgrest::new(server.uri())
        .timeout(Duration::from_millis(450))
        .access_token(|| async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            Ok::<_, std::io::Error>("token")
        });

    assert_timeout(client.from("users").select("*").execute::<Value>().await);
}

/// `Postgrest::timeout` replaces the timeout of a client passed to
/// `with_client`, also when it is too long for a deadline.
#[tokio::test]
async fn a_very_long_timeout_replaces_the_client_timeout() {
    let server = server_responding(slow_rows(Duration::from_millis(500))).await;
    let client = postgrest::reqwest::Client::builder()
        .timeout(Duration::from_millis(100))
        .build()
        .unwrap();

    let rows: Vec<Value> = Postgrest::with_client(server.uri(), client)
        .timeout(Duration::MAX)
        .from("users")
        .select("*")
        .execute()
        .await
        .unwrap();

    assert!(rows.is_empty());
}
