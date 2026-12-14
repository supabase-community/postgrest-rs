//! Insert and upsert options (#93), against the PostgREST of
//! `tests/db/docker-compose.yml`.

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{REST_URL, postgrest_major};
use postgrest::{Postgrest, PostgrestError, Returning};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Deserialize, PartialEq)]
struct User {
    username: String,
    status: Option<String>,
}

/// Deletes the users whose name starts with `prefix`, left by an earlier run.
async fn delete_users(prefix: &str) -> Result<(), PostgrestError> {
    Postgrest::new(REST_URL)
        .from("users")
        .like("username", format!("{prefix}%"))
        .delete()
        .returning(Returning::Minimal)
        .execute::<()>()
        .await
}

#[tokio::test]
async fn ignore_duplicates_keeps_the_existing_row() -> Result<(), PostgrestError> {
    let client = Postgrest::new(REST_URL);
    let prefix = "ignore-duplicates-";
    let username = format!("{prefix}1");
    delete_users(prefix).await?;
    let _: Vec<User> = client
        .from("users")
        .insert(&json!({"username": username, "status": "OFFLINE"}))
        .select("*")
        .execute()
        .await?;

    let written: Vec<User> = client
        .from("users")
        .upsert(&json!([{"username": username, "status": "ONLINE"}]))
        .ignore_duplicates()
        .select("*")
        .execute()
        .await?;
    let user: User = client
        .from("users")
        .select("username,status")
        .eq("username", &username)
        .single()
        .execute()
        .await?;
    delete_users(prefix).await?;

    assert_eq!(written, []);
    assert_eq!(user.status.as_deref(), Some("OFFLINE"));
    Ok(())
}

#[tokio::test]
async fn default_to_null_false_uses_column_defaults() -> Result<(), PostgrestError> {
    if postgrest_major().await < 11 {
        return Ok(());
    }
    let prefix = "missing-default-";
    delete_users(prefix).await?;
    let mut users: Vec<User> = Postgrest::new(REST_URL)
        .from("users")
        .select("username,status")
        .insert(&json!([
            {"username": format!("{prefix}1"), "status": "OFFLINE"},
            {"username": format!("{prefix}2")},
        ]))
        .default_to_null(false)
        .execute()
        .await?;
    delete_users(prefix).await?;

    users.sort_by(|a, b| a.username.cmp(&b.username));
    let statuses: Vec<_> = users.iter().map(|user| user.status.as_deref()).collect();
    assert_eq!(statuses, [Some("OFFLINE"), Some("ONLINE")]);
    Ok(())
}

#[tokio::test]
async fn keys_of_later_rows_are_written() -> Result<(), PostgrestError> {
    let prefix = "later-keys-";
    delete_users(prefix).await?;
    let mut users: Vec<User> = Postgrest::new(REST_URL)
        .from("users")
        .select("username,status")
        .insert(&json!([
            {"username": format!("{prefix}1")},
            {"username": format!("{prefix}2"), "status": "OFFLINE"},
        ]))
        .execute()
        .await?;
    delete_users(prefix).await?;

    users.sort_by(|a, b| a.username.cmp(&b.username));
    let statuses: Vec<_> = users.iter().map(|user| user.status.as_deref()).collect();
    assert_eq!(statuses, [None, Some("OFFLINE")]);
    Ok(())
}

#[tokio::test]
async fn returning_minimal_or_headers_only_has_no_body() -> Result<(), Box<dyn std::error::Error>> {
    let prefix = "returning-";
    let username = format!("{prefix}1");
    let location = format!("/users?username=eq.{username}");
    for (returning, expected_location) in [
        (Returning::Minimal, None),
        (Returning::HeadersOnly, Some(location.as_str())),
    ] {
        delete_users(prefix).await?;
        let resp = Postgrest::new(REST_URL)
            .from("users")
            .insert(&json!({"username": username}))
            .returning(returning)
            .execute_raw()
            .await?;
        delete_users(prefix).await?;

        assert_eq!(resp.status(), 201);
        if let Some(expected) = expected_location {
            assert_eq!(resp.header("location"), Some(expected));
        }
        assert_eq!(resp.text().await?, "");
    }
    Ok(())
}

#[tokio::test]
async fn max_affected_rolls_back_a_larger_change() -> Result<(), PostgrestError> {
    if postgrest_major().await < 13 {
        return Ok(());
    }
    let client = Postgrest::new(REST_URL);
    let prefix = "max-affected-";
    delete_users(prefix).await?;
    let _: Vec<User> = client
        .from("users")
        .insert(&json!([
            {"username": format!("{prefix}1"), "status": "OFFLINE"},
            {"username": format!("{prefix}2"), "status": "OFFLINE"},
        ]))
        .select("*")
        .execute()
        .await?;

    let too_many = client
        .from("users")
        .like("username", format!("{prefix}%"))
        .update(&json!({"status": "ONLINE"}))
        .max_affected(1)
        .select("*")
        .execute::<Vec<User>>()
        .await;
    let enough: Vec<User> = client
        .from("users")
        .like("username", format!("{prefix}%"))
        .delete()
        .max_affected(2)
        .select("*")
        .execute()
        .await?;
    delete_users(prefix).await?;

    assert_eq!(
        common::api_error(too_many).code.as_deref(),
        Some("PGRST124")
    );
    let statuses: Vec<_> = enough.iter().map(|user| user.status.as_deref()).collect();
    assert_eq!(statuses, [Some("OFFLINE"), Some("OFFLINE")]);
    Ok(())
}

#[tokio::test]
async fn a_write_without_select_returns_no_rows() -> Result<(), Box<dyn std::error::Error>> {
    let prefix = "no-select-";
    delete_users(prefix).await?;

    let resp = Postgrest::new(REST_URL)
        .from("users")
        .insert(&json!({"username": format!("{prefix}1")}))
        .execute_raw()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    delete_users(prefix).await?;

    assert_eq!((status, body.as_str()), (201, ""));
    Ok(())
}

#[tokio::test]
async fn select_on_a_write_returns_the_selected_columns() -> Result<(), PostgrestError> {
    let prefix = "select-after-write-";
    let username = format!("{prefix}1");
    delete_users(prefix).await?;

    let rows: Vec<Value> = Postgrest::new(REST_URL)
        .from("users")
        .insert(&json!({"username": username, "status": "ONLINE"}))
        .select("username")
        .execute()
        .await?;
    delete_users(prefix).await?;

    assert_eq!(rows, [json!({"username": username})]);
    Ok(())
}

/// Counting does not ask for the written rows (database.mutate.count).
#[tokio::test]
async fn count_on_a_write_returns_no_rows() -> Result<(), PostgrestError> {
    let prefix = "count-write-";
    delete_users(prefix).await?;

    let ((), count) = Postgrest::new(REST_URL)
        .from("users")
        .insert(&json!([
            {"username": format!("{prefix}1")},
            {"username": format!("{prefix}2")},
        ]))
        .exact_count()
        .execute_with_count()
        .await?;
    delete_users(prefix).await?;

    assert_eq!(count, Some(2));
    Ok(())
}
