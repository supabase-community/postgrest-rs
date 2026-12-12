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
    assert_eq!(error.status.as_u16(), 406);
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
        .execute()
        .await?;
    assert_eq!(inserted.len(), 1);
    assert_eq!(inserted[0].message, "serde message");

    let updated: Vec<Message> = client
        .from("messages")
        .eq("id", inserted[0].id.to_string())
        .update(&serde_json::json!({ "message": "serde message updated" }))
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
