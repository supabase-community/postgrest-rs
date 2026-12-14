// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{REST_URL, api_error};
use postgrest::{Postgrest, PostgrestError};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, PartialEq)]
struct User {
    username: String,
    status: String,
}

#[derive(Serialize)]
struct NewMessage<'a> {
    message: &'a str,
    channel_id: i64,
    username: &'a str,
}

#[derive(Debug, Deserialize)]
struct Message {
    id: i64,
    message: String,
}

#[tokio::test]
async fn execute_vec() -> Result<(), PostgrestError> {
    let users: Vec<User> = Postgrest::new(REST_URL)
        .from("users")
        .select("username,status")
        .eq("username", "kiwicopple")
        .execute()
        .await?;
    assert_eq!(
        users,
        vec![User {
            username: "kiwicopple".into(),
            status: "OFFLINE".into()
        }]
    );
    Ok(())
}

#[tokio::test]
async fn execute_single() -> Result<(), PostgrestError> {
    let user: User = Postgrest::new(REST_URL)
        .from("users")
        .select("username,status")
        .eq("username", "kiwicopple")
        .single()
        .execute()
        .await?;
    assert_eq!(user.username, "kiwicopple");
    Ok(())
}

#[tokio::test]
async fn execute_returns_api_error() {
    let result = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .eq("username", "no-such-user")
        .single()
        .execute::<User>()
        .await;

    let error = api_error(result);
    assert_eq!(error.status, 406);
    assert_eq!(error.code.as_deref(), Some("PGRST116"));
    assert!(error.message.is_some());
}

#[tokio::test]
async fn insert_and_update() -> Result<(), Box<dyn std::error::Error>> {
    let client = Postgrest::new(REST_URL);
    let inserted: Vec<Message> = client
        .from("messages")
        .insert(&[NewMessage {
            message: "serde message",
            channel_id: 1,
            username: "kiwicopple",
        }])
        .select("*")
        .execute()
        .await?;
    assert_eq!(inserted.len(), 1);
    assert_eq!(inserted[0].message, "serde message");

    let updated: Vec<Message> = client
        .from("messages")
        .eq("id", inserted[0].id.to_string())
        .update(&serde_json::json!({ "message": "serde message updated" }))
        .select("*")
        .execute()
        .await?;
    assert_eq!(updated[0].message, "serde message updated");
    Ok(())
}

#[tokio::test]
async fn rpc() -> Result<(), Box<dyn std::error::Error>> {
    let status: String = Postgrest::new(REST_URL)
        .rpc(
            "get_status",
            &serde_json::json!({ "name_param": "kiwicopple" }),
        )
        .execute()
        .await?;
    assert_eq!(status, "OFFLINE");
    Ok(())
}

fn user_named(username: &str) -> postgrest::Builder {
    Postgrest::new(REST_URL)
        .from("users")
        .select("username,status")
        .eq("username", username)
        .maybe_single()
}

#[tokio::test]
async fn maybe_single_with_one_row_is_some() -> Result<(), PostgrestError> {
    let user: Option<User> = user_named("kiwicopple").execute().await?;
    assert_eq!(
        user.map(|user| user.username).as_deref(),
        Some("kiwicopple")
    );
    Ok(())
}

#[tokio::test]
async fn maybe_single_with_no_row_is_none() -> Result<(), PostgrestError> {
    let user: Option<User> = user_named("no-such-user").execute().await?;
    assert_eq!(user, None);
    Ok(())
}

#[tokio::test]
async fn maybe_single_with_many_rows_is_an_error() {
    let result = Postgrest::new(REST_URL)
        .from("users")
        .select("username,status")
        .maybe_single()
        .execute::<Option<User>>()
        .await;

    let error = api_error(result);
    assert_eq!(error.status, 406);
    assert_eq!(error.code.as_deref(), Some("PGRST116"));
}

#[tokio::test]
async fn maybe_single_update_with_no_row_is_none() -> Result<(), PostgrestError> {
    let message: Option<Message> = Postgrest::new(REST_URL)
        .from("messages")
        .eq("id", "-1")
        .update(&serde_json::json!({"message": "never written"}))
        .select("*")
        .maybe_single()
        .execute()
        .await?;
    assert!(message.is_none());
    Ok(())
}

#[tokio::test]
async fn maybe_single_update_with_select_returns_the_row() -> Result<(), Box<dyn std::error::Error>>
{
    let client = Postgrest::new(REST_URL);
    let text = "maybe_single update";
    let row = NewMessage {
        message: text,
        channel_id: 1,
        username: "supabot",
    };
    let clean_up = || client.from("messages").eq("message", text).delete();
    clean_up().execute::<()>().await?;
    client.from("messages").insert(&row).execute::<()>().await?;

    let updated: Option<Message> = client
        .from("messages")
        .eq("message", text)
        .update(&serde_json::json!({"channel_id": 2}))
        .select("*")
        .maybe_single()
        .execute()
        .await?;
    clean_up().execute::<()>().await?;

    assert_eq!(updated.map(|m| m.message).as_deref(), Some(text));
    Ok(())
}

#[tokio::test]
async fn maybe_single_delete_of_many_rows_rolls_back() -> Result<(), Box<dyn std::error::Error>> {
    let client = Postgrest::new(REST_URL);
    let text = "maybe_single rollback";
    let row = NewMessage {
        message: text,
        channel_id: 1,
        username: "supabot",
    };
    let clean_up = || client.from("messages").eq("message", text).delete();
    clean_up().execute::<()>().await?;
    client
        .from("messages")
        .insert(&[&row, &row])
        .execute::<()>()
        .await?;

    let result = client
        .from("messages")
        .eq("message", text)
        .delete()
        .maybe_single()
        .execute::<Option<Message>>()
        .await;
    assert_eq!(api_error(result).code.as_deref(), Some("PGRST116"));

    let left: Vec<Message> = client
        .from("messages")
        .select("id,message")
        .eq("message", text)
        .execute()
        .await?;
    assert_eq!(left.len(), 2);

    clean_up().execute::<()>().await?;
    Ok(())
}
