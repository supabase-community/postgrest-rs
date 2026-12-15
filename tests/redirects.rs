//! Redirects: the default client follows a redirect only within the origin
//! of the request, so the API key and the body never reach another origin.
//! See https://github.com/supabase/sdk/blob/main/docs/principles.md#redirects-stay-on-the-origin

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{REST_URL, api_error};
use postgrest::Postgrest;
use serde_json::Value;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{any, path},
};

/// A server that answers every request with a `307` to `location`.
async fn redirecting_to(location: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(307).insert_header("location", location))
        .mount(&server)
        .await;
    server
}

/// The PostgREST of `tests/db` (`localhost:3000`) is another host and port
/// than the mock server.
#[tokio::test]
async fn redirect_to_another_origin_is_returned_as_an_error() {
    let server = redirecting_to(&format!("{REST_URL}/users")).await;

    let result = Postgrest::new(server.uri())
        .insert_header("apikey", "secret-key")
        .from("users")
        .select("username")
        .execute::<Vec<Value>>()
        .await;

    assert_eq!(api_error(result).status, 307);
}

/// The two mock servers differ only by port.
#[tokio::test]
async fn another_origin_receives_nothing() {
    let other = MockServer::start().await;
    let target = format!("{}/users", other.uri());
    let server = redirecting_to(&target).await;

    let resp = Postgrest::new(server.uri())
        .insert_header("apikey", "secret-key")
        .from("users")
        .insert(&serde_json::json!({ "username": "x" }))
        .send()
        .await
        .expect("the redirect is a response");

    assert_eq!(resp.status(), 307);
    assert_eq!(resp.header("location"), Some(target.as_str()));
    let received = other.received_requests().await.expect("recording is on");
    assert!(received.is_empty(), "the other origin got {received:?}");
}

/// The same host and port with `https` is another origin.
#[tokio::test]
async fn redirect_to_https_is_returned_as_an_error() {
    let server = MockServer::start().await;
    let target = server.uri().replace("http://", "https://") + "/users";
    Mock::given(any())
        .respond_with(ResponseTemplate::new(301).insert_header("location", target.as_str()))
        .mount(&server)
        .await;

    let result = Postgrest::new(server.uri())
        .from("users")
        .select("*")
        .execute::<Vec<Value>>()
        .await;

    assert_eq!(api_error(result).status, 301);
}

#[tokio::test]
async fn redirect_within_the_origin_is_followed() {
    let server = MockServer::start().await;
    Mock::given(path("/old"))
        .respond_with(ResponseTemplate::new(307).insert_header("location", "/users"))
        .mount(&server)
        .await;
    Mock::given(path("/users"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"[{"username":"supabot"}]"#))
        .mount(&server)
        .await;

    let rows: Vec<Value> = Postgrest::new(server.uri())
        .from("old")
        .select("*")
        .execute()
        .await
        .expect("the redirect is followed");

    assert_eq!(rows, [serde_json::json!({ "username": "supabot" })]);
}

#[tokio::test]
async fn redirect_loop_within_the_origin_is_an_error() {
    let server = redirecting_to("/users").await;

    let result = Postgrest::new(server.uri())
        .from("users")
        .select("*")
        .execute::<Vec<Value>>()
        .await;

    assert!(
        matches!(result, Err(postgrest::Error::Request(_))),
        "{result:?}"
    );
}
