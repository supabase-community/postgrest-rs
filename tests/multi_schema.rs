mod common;

use common::{REST_URL, api_error};
use postgrest::reqwest::Response;
use postgrest::{Postgrest, PostgrestError};

use serde_json::{Value, json};
use std::error::Error;

#[tokio::test]
async fn read_other_schema() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("users")
        .select("username")
        .eq("username", "leroyjenkins")
        .execute()
        .await?;
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert_eq!(body, json!([]));

    let other_client = Postgrest::new(REST_URL).schema("personal");
    let other_resp = other_client
        .from("users")
        .select("username")
        .eq("username", "leroyjenkins")
        .execute()
        .await?;
    let other_body = other_resp.text().await?;
    let other_body = serde_json::from_str::<Value>(&other_body)?;

    assert_eq!(other_body, json!([{"username": "leroyjenkins"}]));

    Ok(())
}

#[tokio::test]
async fn write_other_schema() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL);
    let resp = client
        .from("users")
        .select("status")
        .eq("username", "supabot")
        .execute()
        .await?;
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert_eq!(body[0]["status"], "ONLINE");

    let other_client = Postgrest::new(REST_URL).schema("personal");
    let other_resp = other_client
        .from("users")
        .update("{\"status\": \"OFFLINE\"}")
        .eq("username", "supabot")
        .execute()
        .await?;
    let other_body = other_resp.text().await?;
    let other_body = serde_json::from_str::<Value>(&other_body)?;

    assert_eq!(other_body[0]["status"], "OFFLINE");

    Ok(())
}

#[tokio::test]
async fn read_nonexisting_schema() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL).schema("private");
    let result = client.from("channels").select("*").execute().await;
    assert_unknown_schema(result);
    Ok(())
}

#[tokio::test]
async fn write_nonexisting_schema() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL).schema("private");
    let result = client
        .from("channels")
        .update("{\"slug\": \"private\"}")
        .eq("slug", "random")
        .execute()
        .await;
    assert_unknown_schema(result);
    Ok(())
}

#[tokio::test]
async fn other_schema_rpc() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL).schema("personal");
    let resp = client
        .rpc("get_status", "{\"name_param\": \"leroyjenkins\"}")
        .execute()
        .await?;
    let body = resp.text().await?;
    let body = serde_json::from_str::<Value>(&body)?;

    assert_eq!(body, "ONLINE");

    Ok(())
}

#[tokio::test]
async fn nonexisting_rpc_in_schema() {
    let client = Postgrest::new(REST_URL).schema("personal");
    let error = api_error(
        client
            .rpc("nonexistent_procedure", "{\"param\": 0}")
            .execute()
            .await,
    );

    assert_eq!(
        error.message.as_deref(),
        Some(
            "Could not find the function personal.nonexistent_procedure(param) in the schema cache"
        )
    );
}

#[tokio::test]
async fn nonexisting_schema_for_rpc() -> Result<(), Box<dyn Error>> {
    let client = Postgrest::new(REST_URL).schema("private");
    let result = client
        .rpc("get_status", "{\"name_param\": \"leroyjenkins\"}")
        .execute()
        .await;
    assert_unknown_schema(result);
    Ok(())
}

/// Checks the error for a schema that PostgREST does not expose. The message
/// changed across PostgREST versions; the status and the code did not.
#[track_caller]
fn assert_unknown_schema(result: Result<Response, PostgrestError>) {
    let error = api_error(result);
    assert_eq!(error.status.as_u16(), 406);
    assert_eq!(error.code.as_deref(), Some("PGRST106"));
}
