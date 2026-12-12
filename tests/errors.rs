//! PostgREST errors from `execute()`, against a running PostgREST (see
//! `tests/db`).

use postgrest::reqwest::Response;
use postgrest::{ApiError, Postgrest, PostgrestError};

const REST_URL: &str = "http://localhost:3000";

/// A JWT for the `rls_tester` role, signed with the `PGRST_JWT_SECRET` of
/// `tests/db/docker-compose.yml`.
const RLS_TESTER_JWT: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJyb2xlIjoicmxzX3Rlc3RlciJ9.9pOe3EfQ20tOE7IuGfIeUxB54vBJPRBE4MMROpIVfZU";

/// Returns the PostgREST error of a failed request.
#[track_caller]
fn api_error(result: Result<Response, PostgrestError>) -> Box<ApiError> {
    match result {
        Err(PostgrestError::Api(error)) => error,
        other => panic!("expected a PostgREST error, got {other:?}"),
    }
}

#[tokio::test]
async fn row_level_security_violation() {
    let result = Postgrest::new(REST_URL)
        .from("rls_notes")
        .auth(RLS_TESTER_JWT)
        .insert(r#"{"note": "blocked"}"#)
        .execute()
        .await;

    let error = api_error(result);
    assert_eq!(error.status.as_u16(), 403);
    assert_eq!(error.code.as_deref(), Some("42501"));
    let message = error.message.as_deref().unwrap_or_default();
    assert!(message.contains("row-level security"), "{message}");
}

#[tokio::test]
async fn unique_violation() {
    let result = Postgrest::new(REST_URL)
        .from("users")
        .insert(r#"{"username": "supabot"}"#)
        .execute()
        .await;

    let error = api_error(result);
    assert_eq!(error.status.as_u16(), 409);
    assert_eq!(error.code.as_deref(), Some("23505"));
    assert!(error.message.is_some());
    assert!(error.details.is_some());
}

#[tokio::test]
async fn single_with_no_rows() {
    let result = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .eq("username", "no-such-user")
        .single()
        .execute()
        .await;

    let error = api_error(result);
    assert_eq!(error.status.as_u16(), 406);
    assert_eq!(error.code.as_deref(), Some("PGRST116"));
    assert!(error.message.is_some());
    assert!(error.details.is_some());
}

#[tokio::test]
async fn send_returns_the_error_response() -> Result<(), Box<dyn std::error::Error>> {
    let resp = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .eq("username", "no-such-user")
        .single()
        .send()
        .await?;

    assert_eq!(resp.status().as_u16(), 406);
    assert!(resp.text().await?.contains("PGRST116"));
    Ok(())
}
