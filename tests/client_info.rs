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

    let mut parts = value.split("; ");
    let product = parts.next().unwrap();
    assert_eq!(
        product,
        format!("postgrest-rs/{}", env!("CARGO_PKG_VERSION"))
    );
    let params: Vec<(&str, &str)> = parts.map(|p| p.split_once('=').unwrap()).collect();
    for (key, value) in &params {
        assert!(
            matches!(*key, "platform" | "platform-architecture"),
            "{key}"
        );
        assert!(!value.is_empty());
    }
    let platform = params
        .iter()
        .find(|(key, _)| *key == "platform")
        .map(|(_, v)| *v);
    if cfg!(target_os = "linux") {
        assert_eq!(platform, Some("Linux"));
    } else if cfg!(target_os = "macos") {
        assert_eq!(platform, Some("macOS"));
    }
    let arch = params
        .iter()
        .find(|(key, _)| *key == "platform-architecture")
        .map(|(_, v)| *v);
    if cfg!(target_arch = "x86_64") {
        assert_eq!(arch, Some("amd64"));
    } else if cfg!(target_arch = "aarch64") {
        assert_eq!(arch, Some("arm64"));
    }
}

/// A value the application sets replaces the SDK's, whatever its casing.
#[tokio::test]
async fn an_application_value_replaces_it() {
    let client = Postgrest::new(REST_URL).insert_header("x-CLIENT-info", "my-app/1.0");

    assert_eq!(received(client).await.as_deref(), Some("my-app/1.0"));
}
