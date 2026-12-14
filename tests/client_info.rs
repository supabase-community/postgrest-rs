//! The `X-Client-Info` header, as the PostgREST of `tests/db` receives it
//! (`request_header()` reads the request headers). See
//! https://github.com/supabase/sdk/blob/main/packages/capability-matrix/specs/client/observability/client_info.md

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::REST_URL;
use postgrest::Postgrest;
use serde_json::json;

/// The `X-Client-Info` header that PostgREST received from `client`.
async fn received(client: Postgrest) -> Option<String> {
    client
        .rpc("request_header", &json!({"name": "x-client-info"}))
        .get()
        .execute()
        .await
        .expect("request_header() answers")
}

#[tokio::test]
async fn requests_carry_the_client_info() {
    let value = received(Postgrest::new(REST_URL))
        .await
        .expect("the header is sent");

    // The unit tests in src/client_info.rs check the platform names.
    let mut parts = value.split("; ");
    assert_eq!(
        parts.next(),
        Some(format!("postgrest-rs/{}", env!("CARGO_PKG_VERSION")).as_str())
    );
    for param in parts {
        let (key, value) = param.split_once('=').expect("a key=value parameter");
        assert!(matches!(key, "platform" | "platform-architecture"), "{key}");
        assert!(!value.is_empty(), "{key}");
    }
}

/// A value the application sets replaces the SDK's, whatever its casing.
#[tokio::test]
async fn an_application_value_replaces_it() {
    let client = Postgrest::new(REST_URL).insert_header("x-CLIENT-info", "my-app/1.0");

    assert_eq!(received(client).await.as_deref(), Some("my-app/1.0"));
}

/// reqwest adds a default header only when the request has none, so the
/// SDK's value wins over one in the client's default headers.
#[tokio::test]
async fn it_replaces_a_client_default_header() {
    let mut headers = postgrest::reqwest::header::HeaderMap::new();
    headers.insert("x-client-info", "wrapper/1.0".parse().unwrap());
    let http = postgrest::reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .unwrap();

    let value = received(Postgrest::with_client(REST_URL, http))
        .await
        .expect("the header is sent");

    assert!(value.starts_with("postgrest-rs/"), "{value}");
}
