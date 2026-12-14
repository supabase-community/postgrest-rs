//! The client on `wasm32-unknown-unknown` (#43), where reqwest sends requests
//! with the JavaScript `fetch`. Runs in Node against
//! `tests/db/docker-compose.yml`:
//!
//! ```sh
//! cargo test --target wasm32-unknown-unknown --test wasm
//! ```

#![cfg(target_arch = "wasm32")]

mod common;

use common::{REST_URL, api_error};
use postgrest::{Postgrest, PostgrestError};
use serde::{Deserialize, Serialize};
use wasm_bindgen_test::wasm_bindgen_test;

#[derive(Debug, Deserialize, PartialEq)]
struct User {
    username: String,
}

#[wasm_bindgen_test]
async fn select_typed_rows() {
    let users: Vec<User> = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .eq("username", "supabot")
        .execute()
        .await
        .unwrap();

    assert_eq!(
        users,
        [User {
            username: "supabot".into()
        }]
    );
}

#[wasm_bindgen_test]
async fn select_with_count() {
    let (rows, total): (Vec<serde_json::Value>, _) = Postgrest::new(REST_URL)
        .from("channels")
        .select("slug")
        .limit(1)
        .exact_count()
        .execute_with_count()
        .await
        .unwrap();

    assert_eq!(rows.len(), 1);
    assert_eq!(total, Some(2));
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

    let inserted: Vec<Message> = Postgrest::new(REST_URL)
        .from("messages")
        .insert(&NewMessage {
            message: "sent from wasm",
            channel_id: 1,
            username: "kiwicopple",
        })
        .execute()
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
    let result = Postgrest::new("http://localhost:1")
        .from("users")
        .execute::<serde_json::Value>()
        .await;

    assert!(
        matches!(result, Err(PostgrestError::Request(_))),
        "{result:?}"
    );
}
