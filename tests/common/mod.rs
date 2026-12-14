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

/// Deletes the users whose name starts with `prefix`, left by an earlier run.
pub async fn delete_users(prefix: &str) -> postgrest::Result<()> {
    postgrest::Postgrest::new(REST_URL)
        .from("users")
        .like("username", format!("{prefix}%"))
        .delete()
        .execute::<()>()
        .await
}
