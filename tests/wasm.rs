//! The client on `wasm32-unknown-unknown` (#43), where reqwest sends requests
//! with the JavaScript `fetch`. Runs in Node against
//! `tests/db/docker-compose.yml`:
//!
//! ```sh
//! cargo test --target wasm32-unknown-unknown --lib --tests
//! ```

#![cfg(target_arch = "wasm32")]

mod common;

use common::{REST_URL, RLS_TESTER_JWT, api_error};
use postgrest::Postgrest;
use serde::{Deserialize, Serialize};
use wasm_bindgen_test::wasm_bindgen_test;

#[derive(Debug, Deserialize, PartialEq)]
struct User {
    username: String,
}

#[wasm_bindgen_test]
async fn select_typed_rows_with_count() {
    let (users, total): (Vec<User>, _) = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .eq("username", "supabot")
        .exact_count()
        .execute_with_count()
        .await
        .unwrap();

    assert_eq!(
        users,
        [User {
            username: "supabot".into()
        }]
    );
    assert_eq!(total, Some(1));
}

#[wasm_bindgen_test]
async fn insert_typed_body() {
    #[derive(Serialize)]
    struct NewMessage<'a> {
        message: &'a str,
        channel_id: i64,
        username: &'a str,
    }
    #[derive(Deserialize)]
    struct Message {
        message: String,
    }

    let client = Postgrest::new(REST_URL);
    let inserted: Vec<Message> = client
        .from("messages")
        .insert(&NewMessage {
            message: "sent from wasm",
            channel_id: 1,
            username: "kiwicopple",
        })
        .select("*")
        .execute()
        .await
        .unwrap();
    client
        .from("messages")
        .delete()
        .eq("message", "sent from wasm")
        .execute::<()>()
        .await
        .unwrap();

    assert_eq!(inserted[0].message, "sent from wasm");
}

#[wasm_bindgen_test]
async fn api_error_keeps_postgrest_fields() {
    let result = Postgrest::new(REST_URL)
        .from("no_such_table")
        .select("*")
        .execute::<serde_json::Value>()
        .await;
    let error = api_error(result);

    assert_eq!(error.status, 404);
    assert!(error.code.is_some(), "{error:?}");
}

#[wasm_bindgen_test]
async fn unreachable_server_is_a_request_error() {
    // Port 1 is on fetch's list of bad ports, which fails before connecting.
    // The request is retried, so the waits run on `setTimeout`.
    let result = Postgrest::new("http://localhost:59999")
        .from("users")
        .select("*")
        .execute::<serde_json::Value>()
        .await;

    assert!(
        matches!(result, Err(postgrest::Error::Request(_))),
        "{result:?}"
    );
}

/// reqwest's client has no timeout on wasm32; `Postgrest::timeout` works.
#[wasm_bindgen_test]
async fn a_slow_call_times_out() {
    let result = Postgrest::new(REST_URL)
        .timeout(std::time::Duration::from_millis(200))
        .rpc("sleep", &serde_json::json!({"seconds": 2}))
        .execute::<serde_json::Value>()
        .await;

    assert!(
        matches!(&result, Err(postgrest::Error::Request(error)) if error.is_timeout()),
        "{result:?}"
    );
}

/// `Postgrest::timeout` is one deadline for the whole request: a slow `GET`
/// call that reaches it is not sent again.
#[wasm_bindgen_test]
async fn a_slow_get_call_times_out_once() {
    let start = js_sys::Date::now();
    let result = Postgrest::new(REST_URL)
        .timeout(std::time::Duration::from_millis(200))
        .rpc("sleep", &serde_json::json!({"seconds": 1}))
        .get()
        .execute::<serde_json::Value>()
        .await;

    assert!(
        matches!(&result, Err(postgrest::Error::Request(error)) if error.is_timeout()),
        "{result:?}"
    );
    let elapsed = js_sys::Date::now() - start;
    assert!(elapsed < 800.0, "{elapsed} ms");
}

/// The callback and its future need not be `Send` on wasm32.
#[wasm_bindgen_test]
async fn the_access_token_callback_sets_the_role() {
    let not_send = std::rc::Rc::new(RLS_TESTER_JWT);
    let client = Postgrest::new(REST_URL).access_token(move || {
        let token = not_send.clone();
        async move { Ok::<_, std::convert::Infallible>(*token) }
    });

    let users = api_error(
        client
            .from("users")
            .select("*")
            .execute::<Vec<serde_json::Value>>()
            .await,
    );
    assert_eq!(users.code.as_deref(), Some("42501"), "{users:?}");
}

/// `fetch` takes a timeout in `i32` milliseconds (about 24.8 days): a
/// longer one is clamped, not a panic.
#[wasm_bindgen_test]
async fn a_very_long_timeout_works() {
    for timeout in [
        std::time::Duration::MAX,
        std::time::Duration::from_secs(30 * 86_400),
    ] {
        let users: Vec<User> = Postgrest::new(REST_URL)
            .timeout(timeout)
            .from("users")
            .select("username")
            .eq("username", "supabot")
            .execute()
            .await
            .unwrap();

        assert_eq!(users.len(), 1);
    }
}
