//! Insert and upsert options (#93), against the PostgREST of
//! `tests/db/docker-compose.yml`.

mod common;

use common::{REST_URL, postgrest_major};
use postgrest::{Postgrest, PostgrestError, Returning};
use serde::Deserialize;
use serde_json::json;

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
    let written: Vec<User> = client
        .from("users")
        .upsert(&json!([{"username": "kiwicopple", "status": "ONLINE"}]))
        .ignore_duplicates()
        .execute()
        .await?;
    assert_eq!(written, []);

    let user: User = client
        .from("users")
        .select("username,status")
        .eq("username", "kiwicopple")
        .single()
        .execute()
        .await?;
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
            {"username": "missing-default-1", "status": "OFFLINE"},
            {"username": "missing-default-2"},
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
async fn missing_columns_are_null_by_default() -> Result<(), PostgrestError> {
    let prefix = "missing-null-";
    delete_users(prefix).await?;
    let users: Vec<User> = Postgrest::new(REST_URL)
        .from("users")
        .select("username,status")
        .insert(&json!([
            {"username": "missing-null-1", "status": "OFFLINE"},
            {"username": "missing-null-2", "status": null},
        ]))
        .execute()
        .await?;
    delete_users(prefix).await?;

    assert_eq!(users[1].status, None);
    Ok(())
}

#[tokio::test]
async fn returning_minimal_has_no_body() -> Result<(), Box<dyn std::error::Error>> {
    let prefix = "minimal-";
    delete_users(prefix).await?;
    let resp = Postgrest::new(REST_URL)
        .from("users")
        .insert(&json!({"username": "minimal-1"}))
        .returning(Returning::Minimal)
        .execute_raw()
        .await?;
    delete_users(prefix).await?;

    assert_eq!(resp.status(), 201);
    assert_eq!(resp.text().await?, "");
    Ok(())
}

#[tokio::test]
async fn returning_headers_only_sends_the_location() -> Result<(), Box<dyn std::error::Error>> {
    let prefix = "headers-only-";
    delete_users(prefix).await?;
    let resp = Postgrest::new(REST_URL)
        .from("users")
        .insert(&json!({"username": "headers-only-1"}))
        .returning(Returning::HeadersOnly)
        .execute_raw()
        .await?;
    delete_users(prefix).await?;

    assert_eq!(
        resp.header("location"),
        Some("/users?username=eq.headers-only-1")
    );
    assert_eq!(resp.text().await?, "");
    Ok(())
}
