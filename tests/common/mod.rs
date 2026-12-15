//! Helpers shared by the integration test files.

// Each test file uses a different subset of these helpers.
#![allow(dead_code)]

use std::fmt::Debug;

use postgrest::ApiError;

/// The PostgREST of `tests/db/docker-compose.yml`.
pub const REST_URL: &str = "http://localhost:3000";

/// A JWT for the `rls_tester` role, signed with the `PGRST_JWT_SECRET` of
/// `tests/db/docker-compose.yml`.
pub const RLS_TESTER_JWT: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJyb2xlIjoicmxzX3Rlc3RlciJ9.9pOe3EfQ20tOE7IuGfIeUxB54vBJPRBE4MMROpIVfZU";

/// Returns the PostgREST error of a failed request.
#[track_caller]
pub fn api_error<T: Debug>(result: postgrest::Result<T>) -> ApiError {
    match result {
        Err(postgrest::Error::Api(error)) => *error,
        other => panic!("expected a PostgREST error, got {other:?}"),
    }
}

/// The major version of the PostgREST under test, from its `Server` header
/// (`postgrest/14.18`).
pub async fn postgrest_major() -> u32 {
    let resp = postgrest::Postgrest::new(REST_URL)
        .from("channels")
        .select("*")
        .send()
        .await
        .expect("PostgREST is reachable");
    let server = resp.header("server").expect("PostgREST sends Server");
    let version = server.strip_prefix("postgrest/").expect("postgrest/X.Y");
    version
        .split('.')
        .next()
        .and_then(|major| major.parse().ok())
        .expect("a numeric major version")
}

/// Starts a mock server that answers every request with `response`.
#[cfg(not(target_arch = "wasm32"))]
pub async fn server_responding(response: wiremock::ResponseTemplate) -> wiremock::MockServer {
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(response)
        .mount(&server)
        .await;
    server
}

/// The value of the header `name` of a request that a mock server received.
#[cfg(not(target_arch = "wasm32"))]
pub fn header<'a>(request: &'a wiremock::Request, name: &str) -> Option<&'a str> {
    request
        .headers
        .get(name)
        .map(|value| value.to_str().expect("ASCII header"))
}

/// The requests that a mock server received.
#[cfg(not(target_arch = "wasm32"))]
pub async fn received(server: &wiremock::MockServer) -> Vec<wiremock::Request> {
    server.received_requests().await.expect("recording is on")
}

/// PostgREST's `401` for a token it rejects (RFC 6750, section 3.1).
#[cfg(not(target_arch = "wasm32"))]
pub fn invalid_token() -> wiremock::ResponseTemplate {
    wiremock::ResponseTemplate::new(401).insert_header(
        "www-authenticate",
        r#"Bearer error="invalid_token", error_description="JWT expired""#,
    )
}
