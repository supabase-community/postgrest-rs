// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

use postgrest::Postgrest;

/// HTTPS endpoints (for example Supabase) must work. If reqwest has no TLS
/// backend, the request fails before it connects with "scheme is not http".
#[tokio::test]
async fn https_endpoint_uses_tls_backend() {
    // Port 1 on localhost is closed, so a TLS-capable client fails to connect.
    let err = Postgrest::new("https://127.0.0.1:1")
        .from("users")
        .select("*")
        .send()
        .await
        .expect_err("request to a closed port must fail");
    assert!(
        !format!("{err:?}").contains("scheme is not http"),
        "reqwest has no TLS backend: {err:?}"
    );
}
