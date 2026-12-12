//! Optional serde support, enabled with the `serde` feature.

use std::fmt;

use reqwest::StatusCode;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{Builder, Postgrest};

/// An error from [`Builder::execute_json`].
#[derive(Debug)]
#[non_exhaustive]
pub enum PostgrestError {
    /// The HTTP request failed, or the response body could not be read.
    Request(reqwest::Error),
    /// PostgREST returned a non-success status code.
    Api(Box<ApiError>),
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

#[derive(Deserialize)]
struct ApiErrorBody {
    code: Option<String>,
    message: Option<String>,
    details: Option<String>,
    hint: Option<String>,
}

impl ApiError {
    fn new(status: StatusCode, body: String) -> Self {
        let parsed: Option<ApiErrorBody> = serde_json::from_str(&body).ok();
        let (code, message, details, hint) = match parsed {
            Some(b) => (b.code, b.message, b.details, b.hint),
            None => (None, None, None, None),
        };
        ApiError {
            status,
            code,
            message,
            details,
            hint,
            body,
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
            PostgrestError::Deserialize(e) => write!(f, "deserialization error: {}", e),
        }
    }
}

impl std::error::Error for PostgrestError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PostgrestError::Request(e) => Some(e),
            PostgrestError::Api(e) => Some(e.as_ref()),
            PostgrestError::Deserialize(e) => Some(e),
        }
    }
}

impl From<reqwest::Error> for PostgrestError {
    fn from(e: reqwest::Error) -> Self {
        PostgrestError::Request(e)
    }
}

impl From<serde_json::Error> for PostgrestError {
    fn from(e: serde_json::Error) -> Self {
        PostgrestError::Deserialize(e)
    }
}

impl Builder {
    /// Performs an INSERT of a serializable `body` into the table.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde::Serialize;
    ///
    /// #[derive(Serialize)]
    /// struct User<'a> {
    ///     username: &'a str,
    ///     status: &'a str,
    /// }
    ///
    /// # fn run() -> Result<(), serde_json::Error> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// client
    ///     .from("users")
    ///     .insert_json(&[User { username: "soedirgo", status: "online" }])?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn insert_json<T>(self, body: &T) -> Result<Self, serde_json::Error>
    where
        T: Serialize + ?Sized,
    {
        Ok(self.insert(serde_json::to_string(body)?))
    }

    /// Performs an upsert of a serializable `body` into the table.
    /// See [`Builder::upsert`].
    pub fn upsert_json<T>(self, body: &T) -> Result<Self, serde_json::Error>
    where
        T: Serialize + ?Sized,
    {
        Ok(self.upsert(serde_json::to_string(body)?))
    }

    /// Performs an UPDATE using a serializable `body` on the table.
    /// See [`Builder::update`].
    pub fn update_json<T>(self, body: &T) -> Result<Self, serde_json::Error>
    where
        T: Serialize + ?Sized,
    {
        Ok(self.update(serde_json::to_string(body)?))
    }

    /// Executes the request and deserializes the JSON response body into `T`.
    ///
    /// If PostgREST returns a non-success status code, this returns
    /// [`PostgrestError::Api`] with the parsed PostgREST error.
    ///
    /// Use `Vec<T>` for normal requests, and `T` with [`Builder::single`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// struct User {
    ///     username: String,
    /// }
    ///
    /// # async fn run() -> Result<(), postgrest::PostgrestError> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let users: Vec<User> = client
    ///     .from("users")
    ///     .select("username")
    ///     .execute_json()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn execute_json<T>(self) -> Result<T, PostgrestError>
    where
        T: DeserializeOwned,
    {
        let resp = self.execute().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await?;
            return Err(PostgrestError::Api(Box::new(ApiError::new(status, body))));
        }
        let bytes = resp.bytes().await?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

impl Postgrest {
    /// Performs a stored procedure call with serializable `params`.
    /// See [`Postgrest::rpc`].
    pub fn rpc_json<T, U>(&self, function: T, params: &U) -> Result<Builder, serde_json::Error>
    where
        T: AsRef<str>,
        U: Serialize + ?Sized,
    {
        Ok(self.rpc(function, serde_json::to_string(params)?))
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
