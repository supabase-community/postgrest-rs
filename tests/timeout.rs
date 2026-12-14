//! The request timeout of `Postgrest::timeout`
//! (database.configuration.request_timeout).

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use std::time::Duration;

use common::REST_URL;
use postgrest::{Error, Postgrest};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::any};

#[track_caller]
fn assert_timeout<T: std::fmt::Debug>(result: postgrest::Result<T>) {
    match result {
        Err(Error::Request(error)) if error.is_timeout() => {}
        other => panic!("expected a timeout, got {other:?}"),
    }
}

#[tokio::test]
async fn a_slow_response_times_out() {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("[]")
                .set_delay(Duration::from_secs(2)),
        )
        .mount(&server)
        .await;

    let client = Postgrest::new(server.uri()).timeout(Duration::from_millis(100));

    assert_timeout(client.from("users").execute::<Value>().await);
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
