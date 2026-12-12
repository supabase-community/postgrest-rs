#![cfg(feature = "serde")]

use postgrest::{Postgrest, PostgrestError};
use serde::{Deserialize, Serialize};

const REST_URL: &str = "http://localhost:3000";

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
async fn execute_json_vec() -> Result<(), PostgrestError> {
    let users: Vec<User> = Postgrest::new(REST_URL)
        .from("users")
        .select("username,status")
        .eq("username", "kiwicopple")
        .execute_json()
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
async fn execute_json_single() -> Result<(), PostgrestError> {
    let user: User = Postgrest::new(REST_URL)
        .from("users")
        .select("username,status")
        .eq("username", "kiwicopple")
        .single()
        .execute_json()
        .await?;
    assert_eq!(user.username, "kiwicopple");
    Ok(())
}

#[tokio::test]
async fn execute_json_returns_api_error() {
    let err = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .eq("username", "no-such-user")
        .single()
        .execute_json::<User>()
        .await
        .unwrap_err();
    match err {
        PostgrestError::Api(api) => {
            assert_eq!(api.status.as_u16(), 406);
            assert!(api.code.is_some(), "body: {}", api.body);
            assert!(api.message.is_some(), "body: {}", api.body);
        }
        other => panic!("expected an API error, got {other:?}"),
    }
}

#[tokio::test]
async fn insert_json_and_update_json() -> Result<(), Box<dyn std::error::Error>> {
    let client = Postgrest::new(REST_URL);
    let inserted: Vec<Message> = client
        .from("messages")
        .insert_json(&[NewMessage {
            message: "serde message",
            channel_id: 1,
            username: "kiwicopple",
        }])?
        .execute_json()
        .await?;
    assert_eq!(inserted.len(), 1);
    assert_eq!(inserted[0].message, "serde message");

    let updated: Vec<Message> = client
        .from("messages")
        .eq("id", inserted[0].id.to_string())
        .update_json(&serde_json::json!({ "message": "serde message updated" }))?
        .execute_json()
        .await?;
    assert_eq!(updated[0].message, "serde message updated");
    Ok(())
}

#[tokio::test]
async fn rpc_json() -> Result<(), Box<dyn std::error::Error>> {
    let status: String = Postgrest::new(REST_URL)
        .rpc_json(
            "get_status",
            &serde_json::json!({ "name_param": "kiwicopple" }),
        )?
        .execute_json()
        .await?;
    assert_eq!(status, "OFFLINE");
    Ok(())
}
