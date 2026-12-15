//! The errors that [`Builder::execute`](crate::Builder::execute) returns.

use std::{fmt, sync::Arc};

use http::StatusCode;
use serde_json::Value;

/// The error of this crate: from [`Builder::execute`](crate::Builder::execute)
/// and the other methods that send or build a request.
///
/// `Display` shows the message of the wrapped error, and
/// [`source`](std::error::Error::source) goes on with that error's own
/// source, so a reporter such as `anyhow` prints each message once. To read
/// the wrapped error itself, match the variant.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The request could not be built or sent, or the body of a successful
    /// response could not be read.
    Request(RequestError),
    /// PostgREST returned a non-success status code.
    Api(Box<ApiError>),
    /// A typed request body could not be serialized to JSON, or is not a
    /// JSON object or array (rows or parameters). The error is shared, because a cloned [`Builder`](crate::Builder) holds it too.
    Serialize(Arc<serde_json::Error>),
    /// The response body could not be deserialized into the target type.
    Deserialize(serde_json::Error),
    /// The callback of [`Postgrest::access_token`](crate::Postgrest::access_token)
    /// failed, so the request was not sent. Also returned by
    /// [`Builder::build`](crate::Builder::build) and
    /// [`Builder::into_http`](crate::Builder::into_http), which cannot call
    /// the async callback, for a request without
    /// [`Builder::auth`](crate::Builder::auth).
    AccessToken(Box<dyn std::error::Error + Send + Sync>),
    /// A request with [`Builder::dry_run`](crate::Builder::dry_run) succeeded,
    /// but PostgREST did not confirm its rollback. With `db-tx-end =
    /// commit`, PostgREST's default, the change was saved: the server needs
    /// `commit-allow-override`. (With `db-tx-end = rollback`, which rolls back
    /// every request without saying so, nothing was saved.) To read the
    /// response, such as the saved rows, use
    /// [`Builder::send`](crate::Builder::send).
    DryRunUnconfirmed,
}

/// An error response from PostgREST.
///
/// PostgREST error bodies have the fields `code`, `message`, `details` and
/// `hint`. Each field is `None` if the body does not contain it (for example,
/// if a proxy in front of PostgREST returned the error).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ApiError {
    /// HTTP status code of the response, for example
    /// [`StatusCode::NOT_ACCEPTABLE`] (406).
    pub status: StatusCode,
    /// PostgREST or PostgreSQL error code, for example `"PGRST116"` or
    /// `"23505"`.
    pub code: Option<String>,
    /// Error message.
    pub message: Option<String>,
    /// Error details.
    pub details: Option<String>,
    /// Hint to fix the error.
    pub hint: Option<String>,
    /// The raw response body.
    pub body: String,
    /// How many times the request was sent; more than 1 after retries.
    pub(crate) attempts: u32,
}

impl ApiError {
    pub(crate) fn new(status: StatusCode, body: String) -> Self {
        // Read each field on its own, so one field of another type (for
        // example a numeric `code` from a gateway) does not hide the others.
        let parsed: Value = serde_json::from_str(&body).unwrap_or_default();
        let field = |name: &str| match parsed.get(name)? {
            Value::Null => None,
            Value::String(text) => Some(text.clone()),
            other => Some(other.to_string()),
        };
        ApiError {
            status,
            code: field("code"),
            message: field("message"),
            details: field("details"),
            hint: field("hint"),
            body,
            attempts: 1,
        }
    }
}

impl Error {
    /// The PostgREST error, if this is [`Error::Api`].
    ///
    /// # Example
    ///
    /// ```
    /// # use postgrest::Postgrest;
    /// # async fn run() {
    /// # let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let result = client.from("users").select("*").single().execute::<serde_json::Value>().await;
    /// if let Some(error) = result.as_ref().err().and_then(|e| e.api()) {
    ///     println!("{} {:?}", error.status, error.message);
    /// }
    /// # }
    /// ```
    pub fn api(&self) -> Option<&ApiError> {
        match self {
            Error::Api(error) => Some(error),
            _ => None,
        }
    }

    /// The PostgreSQL or PostgREST error code, such as `23505` or
    /// `PGRST116`, if this is [`Error::Api`] and the body has one. Compare
    /// it with the constants in [`codes`](crate::codes).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::{Postgrest, codes};
    ///
    /// # async fn run() {
    /// # let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let result = client.from("users").select("*").eq("username", "supabot").single().execute::<serde_json::Value>().await;
    /// if let Err(error) = &result {
    ///     if error.code() == Some(codes::NOT_ONE_ROW) {
    ///         println!("no such user");
    ///     }
    /// }
    /// # }
    /// ```
    pub fn code(&self) -> Option<&str> {
        self.api()?.code.as_deref()
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PostgREST returned {}", self.status.as_u16())?;
        if let Some(reason) = self.status.canonical_reason() {
            write!(f, " {reason}")?;
        }
        if let Some(code) = &self.code {
            write!(f, " ({})", code)?;
        }
        match &self.message {
            Some(message) => write!(f, ": {}", message)?,
            None if !self.body.is_empty() => write!(f, ": {}", self.body)?,
            None => {}
        }
        write_attempts(f, self.attempts)
    }
}

/// ` (after 4 attempts)`, when the request was sent more than once.
fn write_attempts(f: &mut fmt::Formatter<'_>, attempts: u32) -> fmt::Result {
    if attempts > 1 {
        write!(f, " (after {attempts} attempts)")?;
    }
    Ok(())
}

impl std::error::Error for ApiError {}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Request(e) => write!(f, "request error: {}", e),
            Error::Api(e) => e.fmt(f),
            Error::Serialize(e) => write!(f, "serialization error: {}", e),
            Error::Deserialize(e) => write!(f, "deserialization error: {}", e),
            Error::AccessToken(e) => write!(f, "access token error: {}", e),
            Error::DryRunUnconfirmed => f.write_str(
                "PostgREST did not confirm the rollback of the dry run, so the change may be \
                 saved (the server needs db-tx-end = commit-allow-override)",
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        // `Display` shows the wrapped error's message: see the doc of `Error`.
        match self {
            Error::Request(e) => e.source(),
            Error::Api(e) => e.source(),
            Error::Serialize(e) => e.source(),
            Error::Deserialize(e) => e.source(),
            Error::AccessToken(e) => e.source(),
            Error::DryRunUnconfirmed => None,
        }
    }
}

/// A request that could not be built or sent, or a response body that could
/// not be read: an invalid header, a connection error or a timeout.
#[derive(Debug)]
pub struct RequestError {
    error: reqwest::Error,
    /// How many times the request was sent; more than 1 after retries.
    attempts: u32,
}

impl RequestError {
    /// Whether the request timed out.
    pub fn is_timeout(&self) -> bool {
        self.error.is_timeout()
    }

    /// Whether the connection to the server failed. Always `false` on
    /// `wasm32-unknown-unknown`, where reqwest uses `fetch`, which does not
    /// tell why a request failed.
    pub fn is_connect(&self) -> bool {
        // The targets where reqwest uses `fetch` and has no `is_connect`.
        #[cfg(not(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none"))))]
        {
            self.error.is_connect()
        }
        #[cfg(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none")))]
        {
            false
        }
    }

    /// Whether the request could not be built, for example because of an
    /// invalid header.
    pub fn is_builder(&self) -> bool {
        self.error.is_builder()
    }

    /// Whether the response body could not be read, for example because the
    /// connection closed.
    pub fn is_body(&self) -> bool {
        self.error.is_body() || self.error.is_decode()
    }

    /// The underlying `reqwest` error. An escape hatch: see
    /// [`postgrest::reqwest`](crate::reqwest).
    pub fn as_reqwest(&self) -> &reqwest::Error {
        &self.error
    }
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)?;
        write_attempts(f, self.attempts)
    }
}

impl std::error::Error for RequestError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.error.source()
    }
}

impl Error {
    /// Wraps a reqwest error. A function instead of a `From` impl, which
    /// would be public and put the reqwest type in the API.
    pub(crate) fn request(error: reqwest::Error) -> Self {
        Error::Request(RequestError { error, attempts: 1 })
    }

    /// Records that the request was sent `attempts` times, for the message
    /// of a network failure or an error response.
    pub(crate) fn after_attempts(mut self, attempts: u32) -> Self {
        match &mut self {
            Error::Request(error) => error.attempts = attempts,
            Error::Api(error) => error.attempts = attempts,
            _ => {}
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_error_parses_postgrest_body() {
        let body = r#"{"code":"PGRST116","details":"The result contains 0 rows","hint":null,"message":"JSON object requested, multiple (or no) rows returned"}"#;
        let err = ApiError::new(StatusCode::NOT_ACCEPTABLE, body.to_string());
        assert_eq!(err.code.as_deref(), Some("PGRST116"));
        assert_eq!(err.details.as_deref(), Some("The result contains 0 rows"));
        assert_eq!(err.hint, None);
        assert_eq!(
            err.to_string(),
            "PostgREST returned 406 Not Acceptable (PGRST116): JSON object requested, multiple (or no) rows returned"
        );
    }

    #[test]
    fn api_error_keeps_fields_when_one_has_another_type() {
        let body = r#"{"code":401,"message":"Invalid API key","details":{"a":1}}"#;
        let err = ApiError::new(StatusCode::UNAUTHORIZED, body.to_string());
        assert_eq!(err.code.as_deref(), Some("401"));
        assert_eq!(err.message.as_deref(), Some("Invalid API key"));
        assert_eq!(err.details.as_deref(), Some(r#"{"a":1}"#));
        assert_eq!(err.hint, None);
    }

    #[test]
    fn api_error_without_a_reason_phrase_shows_only_the_code() {
        let err = ApiError::new(StatusCode::from_u16(599).unwrap(), "upstream down".into());
        assert_eq!(err.to_string(), "PostgREST returned 599: upstream down");
    }

    #[test]
    fn api_error_keeps_non_json_body() {
        let err = ApiError::new(StatusCode::BAD_GATEWAY, "upstream down".to_string());
        assert_eq!(err.code, None);
        assert_eq!(err.body, "upstream down");
        assert_eq!(
            err.to_string(),
            "PostgREST returned 502 Bad Gateway: upstream down"
        );
    }
}
