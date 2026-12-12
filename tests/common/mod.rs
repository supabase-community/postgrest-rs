//! Helpers shared by the integration test files.

// Each test file uses a different subset of these helpers.
#![allow(dead_code)]

use std::fmt::Debug;

use postgrest::{ApiError, PostgrestError};

/// The PostgREST of `tests/db/docker-compose.yml`.
pub const REST_URL: &str = "http://localhost:3000";

/// Returns the PostgREST error of a failed request.
#[track_caller]
pub fn api_error<T: Debug>(result: Result<T, PostgrestError>) -> ApiError {
    match result {
        Err(PostgrestError::Api(error)) => *error,
        other => panic!("expected a PostgREST error, got {other:?}"),
    }
}
