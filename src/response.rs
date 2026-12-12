//! The response of a PostgREST request.

use serde::de::DeserializeOwned;

use crate::PostgrestError;

/// The HTTP response of a PostgREST request, from
/// [`Builder::execute_raw`](crate::Builder::execute_raw) or
/// [`Builder::send`](crate::Builder::send).
#[derive(Debug)]
pub struct Response {
    inner: reqwest::Response,
}

impl Response {
    pub(crate) fn new(inner: reqwest::Response) -> Self {
        Response { inner }
    }

    /// The HTTP status code, for example `200`.
    pub fn status(&self) -> u16 {
        self.inner.status().as_u16()
    }

    /// The value of the `name` header, if the response has it and it is
    /// visible ASCII. `name` is case-insensitive.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.inner.headers().get(name)?.to_str().ok()
    }

    /// Reads the body as text.
    pub async fn text(self) -> Result<String, PostgrestError> {
        self.inner.text().await.map_err(PostgrestError::request)
    }

    /// Reads the body as bytes.
    pub async fn bytes(self) -> Result<Vec<u8>, PostgrestError> {
        self.inner
            .bytes()
            .await
            .map(Vec::from)
            .map_err(PostgrestError::request)
    }

    /// Reads the JSON body and deserializes it into `T`. An empty body
    /// deserializes as JSON `null`.
    pub async fn json<T>(self) -> Result<T, PostgrestError>
    where
        T: DeserializeOwned,
    {
        let bytes = self.inner.bytes().await.map_err(PostgrestError::request)?;
        let json: &[u8] = if bytes.is_empty() { b"null" } else { &bytes };
        serde_json::from_slice(json).map_err(PostgrestError::Deserialize)
    }

    /// The underlying `reqwest` response.
    ///
    /// This is an escape hatch: its type is from the reqwest version that
    /// [`postgrest::reqwest`](crate::reqwest) re-exports, which can change
    /// in a minor release of this crate.
    pub fn into_reqwest(self) -> reqwest::Response {
        self.inner
    }
}
