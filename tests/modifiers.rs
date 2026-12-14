//! The `dry_run` and `strip_nulls` modifiers
//! (database.using_modifiers.dry_run and strip_nulls).

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{REST_URL, header, postgrest_major, server_responding};
use postgrest::{Error, Postgrest};
use serde_json::{Value, json};
use wiremock::ResponseTemplate;

/// A server with `db-tx-end = commit`, PostgREST's default, ignores
/// `tx=rollback`, commits, and leaves it out of `Preference-Applied`.
#[tokio::test]
async fn a_dry_run_the_server_committed_is_an_error() {
    let server = server_responding(
        ResponseTemplate::new(201)
            .insert_header("preference-applied", "return=representation")
            .set_body_string("[]"),
    )
    .await;
    let client = Postgrest::new(server.uri());
    let insert = || client.from("users").insert(&json!({"id": 1})).dry_run();

    let result = insert().execute::<Value>().await;
    assert!(
        matches!(result, Err(Error::DryRunUnconfirmed)),
        "{result:?}"
    );
    let raw = insert().execute_raw().await;
    assert!(matches!(raw, Err(Error::DryRunUnconfirmed)), "{raw:?}");
    // `send` returns the response as it is.
    assert_eq!(insert().send().await.unwrap().status(), 201);

    let requests = server.received_requests().await.unwrap();
    assert_eq!(header(&requests[0], "prefer"), Some("tx=rollback"));
}

/// Against PostgREST, which `tests/db` runs with
/// `db-tx-end = commit-allow-override`: the insert runs and returns its row,
/// and is rolled back.
#[tokio::test]
async fn a_dry_run_returns_the_rows_and_writes_nothing() {
    let client = Postgrest::new(REST_URL);
    let username = "dry-run-insert";
    // A run against a server that commits would leave the row behind.
    let delete = || {
        client
            .from("users")
            .eq("username", username)
            .delete()
            .execute::<()>()
    };
    delete().await.unwrap();

    let rows: Vec<Value> = client
        .from("users")
        .insert(&json!({"username": username}))
        .select("username")
        .dry_run()
        .execute()
        .await
        .unwrap();
    assert_eq!(rows, [json!({"username": username})]);

    let stored: Vec<Value> = client
        .from("users")
        .select("username")
        .eq("username", username)
        .execute()
        .await
        .unwrap();
    delete().await.unwrap();
    assert!(stored.is_empty(), "the insert was committed: {stored:?}");
}

/// `nulls=stripped` needs PostgREST 11.2; v10 answers `415`. CI runs v10,
/// v14 and v16, so the major version is enough here.
#[tokio::test]
async fn strip_nulls_leaves_out_null_fields() {
    if postgrest_major().await < 11 {
        return;
    }
    // `supabot` has no `data`.
    let query = || {
        Postgrest::new(REST_URL)
            .from("users")
            .select("username,data")
            .eq("username", "supabot")
            .strip_nulls()
    };

    let rows: Vec<Value> = query().execute().await.unwrap();
    assert_eq!(rows, [json!({"username": "supabot"})]);
    let row: Value = query().single().execute().await.unwrap();
    assert_eq!(row, json!({"username": "supabot"}));
    let row: Option<Value> = query().maybe_single().execute().await.unwrap();
    assert_eq!(row, Some(json!({"username": "supabot"})));
}
