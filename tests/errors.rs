//! PostgREST errors from `execute()`, against a running PostgREST (see
//! `tests/db`).

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{REST_URL, RLS_TESTER_JWT, api_error};
use postgrest::{Builder, Postgrest};

#[tokio::test]
async fn row_level_security_violation() {
    let result = Postgrest::new(REST_URL)
        .from("rls_notes")
        .auth(RLS_TESTER_JWT)
        .insert_raw(r#"{"note": "blocked"}"#)
        .execute_raw()
        .await;

    let error = api_error(result);
    assert_eq!(error.status, 403);
    assert_eq!(error.code.as_deref(), Some("42501"));
    let message = error.message.as_deref().unwrap_or_default();
    assert!(message.contains("row-level security"), "{message}");
}

#[tokio::test]
async fn unique_violation() {
    let result = Postgrest::new(REST_URL)
        .from("users")
        .insert_raw(r#"{"username": "supabot"}"#)
        .execute_raw()
        .await;

    let error = api_error(result);
    assert_eq!(error.status, 409);
    assert_eq!(error.code.as_deref(), Some("23505"));
    assert!(error.message.is_some());
    assert!(error.details.is_some());
}

/// A `single()` request that matches no row.
fn single_with_no_rows() -> Builder {
    Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .eq("username", "no-such-user")
        .single()
}

#[tokio::test]
async fn single_with_no_rows_is_pgrst116() {
    let error = api_error(single_with_no_rows().execute_raw().await);

    assert_eq!(error.status, 406);
    assert_eq!(error.code.as_deref(), Some("PGRST116"));
    assert!(error.message.is_some());
    assert!(error.details.is_some());
}

#[tokio::test]
async fn send_returns_the_error_response() -> Result<(), Box<dyn std::error::Error>> {
    let resp = single_with_no_rows().send().await?;

    assert_eq!(resp.status(), 406);
    assert!(resp.text().await?.contains("PGRST116"));
    Ok(())
}

/// Errors are `postgrest::Error`, results are `postgrest::Result`, and the
/// status is an `http::StatusCode`.
#[tokio::test]
async fn api_error_status_is_a_status_code() -> postgrest::Result<()> {
    use postgrest::http::StatusCode;

    let result: postgrest::Result<serde_json::Value> = single_with_no_rows().execute().await;
    let Err(postgrest::Error::Api(error)) = result else {
        panic!("expected a PostgREST error, got {result:?}");
    };
    assert_eq!(error.status, StatusCode::NOT_ACCEPTABLE);
    assert!(error.status.is_client_error());

    let resp = single_with_no_rows().send().await?;
    assert_eq!(resp.status(), StatusCode::NOT_ACCEPTABLE);
    Ok(())
}
