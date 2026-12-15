//! PostgREST errors from `execute()`, against a running PostgREST (see
//! `tests/db`).

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{REST_URL, RLS_TESTER_JWT, api_error};
use std::error::Error;

use postgrest::{
    Builder, Postgrest, codes,
    phase::{Operation, Select},
};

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
fn single_with_no_rows() -> Builder<Select> {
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

/// `error` and each of its sources, in order.
fn chain<'a>(error: &'a (dyn Error + 'static)) -> impl Iterator<Item = &'a (dyn Error + 'static)> {
    std::iter::successors(Some(error), |&e| e.source())
}

/// Error reporters such as `anyhow` print `error` and then each source. A
/// source whose message the error already shows prints the message twice.
#[track_caller]
fn assert_each_message_once(error: &(dyn Error + 'static)) {
    let messages: Vec<String> = chain(error).map(ToString::to_string).collect();
    for pair in messages.windows(2) {
        assert!(
            !pair[0].contains(&pair[1]),
            "{:?} repeats its source {:?}; whole chain: {messages:#?}",
            pair[0],
            pair[1],
        );
    }
}

#[tokio::test]
async fn api_error_message_is_shown_once() {
    let error = single_with_no_rows()
        .execute::<serde_json::Value>()
        .await
        .unwrap_err();

    assert!(error.to_string().contains("PGRST116"), "{error}");
    assert_each_message_once(&error);
}

#[tokio::test]
async fn deserialize_error_message_is_shown_once() {
    let error = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .execute::<Vec<i64>>()
        .await
        .unwrap_err();

    assert!(
        matches!(error, postgrest::Error::Deserialize(_)),
        "{error:?}"
    );
    assert_each_message_once(&error);
}

#[tokio::test]
async fn serialize_error_message_is_shown_once() {
    let error = Postgrest::new(REST_URL)
        .from("users")
        .insert(&5)
        .execute::<()>()
        .await
        .unwrap_err();

    assert!(matches!(error, postgrest::Error::Serialize(_)), "{error:?}");
    assert_each_message_once(&error);
}

#[tokio::test]
async fn access_token_error_message_is_shown_once() {
    let error = Postgrest::new(REST_URL)
        .access_token(|| async { Err::<String, _>(std::io::Error::other("no session")) })
        .from("users")
        .select("username")
        .execute::<serde_json::Value>()
        .await
        .unwrap_err();

    assert!(error.to_string().contains("no session"), "{error}");
    assert_each_message_once(&error);
}

#[tokio::test]
async fn connection_error_message_is_shown_once() {
    // A port that nothing listens on.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let error = Postgrest::new(format!("http://127.0.0.1:{port}"))
        .retry(false)
        .from("users")
        .select("*")
        .execute::<serde_json::Value>()
        .await
        .unwrap_err();

    assert!(matches!(error, postgrest::Error::Request(_)), "{error:?}");
    assert_each_message_once(&error);
    // The cause stays reachable.
    let io = chain(&error).find_map(|e| e.downcast_ref::<std::io::Error>());
    assert_eq!(
        io.map(std::io::Error::kind),
        Some(std::io::ErrorKind::ConnectionRefused)
    );
}

/// The error code of a failed `execute()`, through `Error::code`.
async fn code_of<Op: Operation>(builder: Builder<Op>) -> String {
    let error = builder
        .execute::<serde_json::Value>()
        .await
        .expect_err("the request fails");
    error.code().expect("an API error has a code").to_owned()
}

#[tokio::test]
async fn error_codes_name_the_common_failures() {
    let client = Postgrest::new(REST_URL);
    // `supabot` is a seed user, so nothing is written.
    let duplicate = client
        .from("users")
        .insert(&serde_json::json!({"username": "supabot"}));
    assert_eq!(code_of(duplicate).await, codes::UNIQUE_VIOLATION);

    let no_channel = client.from("messages").insert(&serde_json::json!({
        "message": "x", "username": "supabot", "channel_id": -1
    }));
    assert_eq!(code_of(no_channel).await, codes::FOREIGN_KEY_VIOLATION);

    let no_username = client
        .from("messages")
        .insert(&serde_json::json!({"message": "x", "channel_id": 1}));
    assert_eq!(code_of(no_username).await, codes::NOT_NULL_VIOLATION);

    let denied = client.from("users").auth(RLS_TESTER_JWT).select("username");
    assert_eq!(code_of(denied).await, codes::INSUFFICIENT_PRIVILEGE);

    let none = client
        .from("users")
        .select("*")
        .eq("username", "nobody")
        .single();
    assert_eq!(code_of(none).await, codes::NOT_ONE_ROW);

    let past_the_end = client
        .from("channels")
        .select("*")
        .range(100, 109)
        .exact_count();
    assert_eq!(code_of(past_the_end).await, codes::RANGE_NOT_SATISFIABLE);
}

/// Only an API error has a code.
#[tokio::test]
async fn an_error_without_a_response_has_no_code() {
    let error = Postgrest::new("http://127.0.0.1:9")
        .from("users")
        .retry(false)
        .select("*")
        .execute::<serde_json::Value>()
        .await
        .expect_err("nothing listens on port 9");
    assert_eq!(error.code(), None);
}
