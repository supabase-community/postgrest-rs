//! Header values such as the API key and the user's JWT: hidden from
//! `Debug`, and still sent to a running PostgREST (see `tests/db`).

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{REST_URL, RLS_TESTER_JWT, api_error};
use postgrest::Postgrest;
use serde_json::Value;

const API_KEY: &str = "sb_secret_debug_test_key";

fn client() -> Postgrest {
    Postgrest::new(REST_URL).insert_header("apikey", API_KEY)
}

#[test]
fn debug_hides_header_values() {
    let client = client();
    let builder = client.from("rls_notes").auth(RLS_TESTER_JWT).select("*");
    let with_token = client.clone().auth(RLS_TESTER_JWT);

    let debug = format!("{client:?} {builder:?} {client:#?} {builder:#?} {with_token:?}");

    assert!(!debug.contains(API_KEY), "{debug}");
    assert!(!debug.contains(RLS_TESTER_JWT), "{debug}");
}

#[test]
fn debug_keeps_header_names() {
    let builder = client().from("rls_notes").auth(RLS_TESTER_JWT).select("*");

    let debug = format!("{builder:?}");

    assert!(debug.contains("apikey"), "{debug}");
    assert!(debug.contains("authorization"), "{debug}");
}

/// `rls_tester` may not insert into `rls_notes` (no INSERT policy), while
/// the anon role (`postgres`) may. So a row-level security error proves that
/// PostgREST got the JWT.
#[tokio::test]
async fn hidden_jwt_is_still_sent() {
    let result = client()
        .from("rls_notes")
        .auth(RLS_TESTER_JWT)
        .insert(&serde_json::json!({ "note": "blocked" }))
        .execute::<Vec<Value>>()
        .await;

    let error = api_error(result);
    assert_eq!(error.code.as_deref(), Some("42501"), "{error:?}");
}

#[tokio::test]
async fn hidden_invalid_jwt_is_still_rejected() {
    let result = client()
        .from("rls_notes")
        .auth("not-a-jwt")
        .select("id")
        .execute::<Vec<Value>>()
        .await;

    assert_eq!(api_error(result).status, 401);
}
