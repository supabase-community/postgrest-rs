//! TLS: the `rustls` feature (the default) or the `native-tls` feature
//! gives a TLS backend. Without either, only `http` URLs work.

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::REST_URL;
use postgrest::Postgrest;
use serde_json::Value;

/// A closed port: a client with TLS fails to connect, and a client without
/// TLS fails before it connects.
const HTTPS_URL: &str = "https://127.0.0.1:1";

/// reqwest's error for an `https` URL when it has no TLS backend.
const NO_TLS: &str = "scheme is not http";

#[cfg(any(feature = "rustls", feature = "native-tls"))]
#[tokio::test]
async fn https_endpoint_uses_tls_backend() {
    let err = Postgrest::new(HTTPS_URL)
        .from("users")
        .select("*")
        .send()
        .await
        .expect_err("request to a closed port must fail");
    assert!(
        !format!("{err:?}").contains(NO_TLS),
        "reqwest has no TLS backend: {err:?}"
    );
}

#[cfg(not(any(feature = "rustls", feature = "native-tls")))]
#[tokio::test]
async fn https_without_a_tls_feature_is_an_error() {
    let err = Postgrest::new(HTTPS_URL)
        .from("users")
        .select("*")
        .send()
        .await
        .expect_err("an https request without TLS must fail");
    assert!(format!("{err:?}").contains(NO_TLS), "{err:?}");
}

/// Every feature set reaches the PostgREST of `tests/db` over `http`.
#[tokio::test]
async fn http_endpoint_works_with_any_features() {
    let rows: Vec<Value> = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .execute()
        .await
        .expect("PostgREST answers over http");
    assert!(!rows.is_empty());
}
