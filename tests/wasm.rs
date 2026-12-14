//! The client on `wasm32-unknown-unknown` (#43), where reqwest sends requests
//! with the JavaScript `fetch`. Runs in Node against
//! `tests/db/docker-compose.yml`:
//!
//! ```sh
//! cargo test --target wasm32-unknown-unknown --lib --tests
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
        .eq("message", "sent from wasm")
        .delete()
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
    let result = Postgrest::new("http://localhost:59999")
        .from("users")
        .execute::<serde_json::Value>()
        .await;

    assert!(
        matches!(result, Err(PostgrestError::Request(_))),
        "{result:?}"
    );
}
