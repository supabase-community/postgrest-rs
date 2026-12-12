//! The errors that [`Builder::execute`](crate::Builder::execute) returns.

use std::{fmt, sync::Arc};

use reqwest::StatusCode;
use serde_json::Value;

/// An error from [`Builder::execute`](crate::Builder::execute).
#[derive(Debug)]
#[non_exhaustive]
pub enum PostgrestError {
    /// The request could not be built or sent, or the body of a successful
    /// response could not be read.
    Request(reqwest::Error),
    /// PostgREST returned a non-success status code.
    Api(Box<ApiError>),
    /// A typed request body could not be serialized to JSON. The error is
    /// shared, because a cloned [`Builder`](crate::Builder) holds it too.
    Serialize(Arc<serde_json::Error>),
    /// The response body could not be deserialized into the target type.
    Deserialize(serde_json::Error),
}

/// An error response from PostgREST.
///
/// PostgREST error bodies have the fields `code`, `message`, `details` and
/// `hint`. Each field is `None` if the body does not contain it (for example,
/// if a proxy in front of PostgREST returned the error).
#[derive(Clone, Debug)]
pub struct ApiError {
    /// HTTP status code of the response.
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
        }
    }
}

impl PostgrestError {
    /// The PostgREST error, if this is [`PostgrestError::Api`].
    ///
    /// # Example
    ///
    /// ```
    /// # use postgrest::Postgrest;
    /// # async fn run() {
    /// # let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let result = client.from("users").select("*").single().execute::<serde_json::Value>().await;
    /// if let Err(error) = &result {
    ///     if error.api().and_then(|e| e.code.as_deref()) == Some("PGRST116") {
    ///         println!("no such user");
    ///     }
    /// }
    /// # }
    /// ```
    pub fn api(&self) -> Option<&ApiError> {
        match self {
            PostgrestError::Api(error) => Some(error),
            _ => None,
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PostgREST returned {}", self.status)?;
        if let Some(code) = &self.code {
            write!(f, " ({})", code)?;
        }
        match &self.message {
            Some(message) => write!(f, ": {}", message),
            None if !self.body.is_empty() => write!(f, ": {}", self.body),
            None => Ok(()),
        }
    }
}

impl std::error::Error for ApiError {}

impl fmt::Display for PostgrestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PostgrestError::Request(e) => write!(f, "request error: {}", e),
            PostgrestError::Api(e) => e.fmt(f),
            PostgrestError::Serialize(e) => write!(f, "serialization error: {}", e),
            PostgrestError::Deserialize(e) => write!(f, "deserialization error: {}", e),
        }
    }
}

impl std::error::Error for PostgrestError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PostgrestError::Request(e) => Some(e),
            PostgrestError::Api(e) => Some(e.as_ref()),
            PostgrestError::Serialize(e) => Some(e.as_ref()),
            PostgrestError::Deserialize(e) => Some(e),
        }
    }
}

impl From<reqwest::Error> for PostgrestError {
    fn from(e: reqwest::Error) -> Self {
        PostgrestError::Request(e)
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
