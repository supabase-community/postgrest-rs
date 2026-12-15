//! The response of a PostgREST request.

use http::StatusCode;
use serde::de::DeserializeOwned;

use crate::{
    Error,
    decode::{self, Decoder},
};

/// The HTTP response of a PostgREST request, from
/// [`Builder::execute_raw`](crate::Builder::execute_raw) or
/// [`Builder::send`](crate::Builder::send).
#[derive(Debug)]
pub struct Response {
    inner: reqwest::Response,
    /// How many times the request was sent, for the error it may become.
    attempts: u32,
}

impl Response {
    pub(crate) fn new(inner: reqwest::Response) -> Self {
        Response { inner, attempts: 1 }
    }

    /// The response to the last of `attempts` sends.
    pub(crate) fn after_attempts(mut self, attempts: u32) -> Self {
        self.attempts = attempts;
        self
    }

    /// The HTTP status code, for example [`StatusCode::OK`].
    pub fn status(&self) -> StatusCode {
        self.inner.status()
    }

    /// Whether the status code is a success (2xx).
    pub fn is_success(&self) -> bool {
        self.inner.status().is_success()
    }

    /// The first value of the `name` header, if the response has it and it
    /// is visible ASCII. `name` is case-insensitive. For every value of a
    /// repeated header, or a value with other bytes, use
    /// [`Response::into_reqwest`].
    pub fn header(&self, name: &str) -> Option<&str> {
        decode::header(self.inner.headers(), name)
    }

    pub(crate) fn headers(&self) -> &reqwest::header::HeaderMap {
        self.inner.headers()
    }

    /// The total number of rows, from the `Content-Range` header (`0-24/3573`
    /// or `*/3573`). PostgREST sends it with [`Builder::exact_count`],
    /// [`Builder::planned_count`] or [`Builder::estimated_count`]; without
    /// one of them, or when the total is unknown (`0-24/*`), this is `None`.
    ///
    /// [`Builder::exact_count`]: crate::Builder::exact_count
    /// [`Builder::planned_count`]: crate::Builder::planned_count
    /// [`Builder::estimated_count`]: crate::Builder::estimated_count
    pub fn count(&self) -> Option<u64> {
        decode::content_range(self.inner.headers()).and_then(decode::total)
    }

    /// Reads the body as text.
    pub async fn text(self) -> crate::Result<String> {
        let read_error = self.read_error();
        self.inner.text().await.map_err(read_error)
    }

    /// Reads the body as bytes. This can copy the body; for the shared
    /// buffer, use [`Response::into_reqwest`] and its `bytes()`.
    pub async fn bytes(self) -> crate::Result<Vec<u8>> {
        let read_error = self.read_error();
        self.inner.bytes().await.map(Vec::from).map_err(read_error)
    }

    /// Reads the JSON body and deserializes it into `T`. An empty body
    /// deserializes as JSON `null`. The status code is not checked, so an
    /// empty error body is `null` too.
    pub async fn json<T>(self) -> crate::Result<T>
    where
        T: DeserializeOwned,
    {
        let read_error = self.read_error();
        let bytes = self.inner.bytes().await.map_err(read_error)?;
        decode::from_json(&bytes)
    }

    /// Reads the body as `decoder` says, for [`Builder::execute`].
    ///
    /// [`Builder::execute`]: crate::Builder::execute
    pub(crate) async fn decode<T>(mut self, decoder: Decoder) -> crate::Result<(T, Option<u64>)>
    where
        T: DeserializeOwned,
    {
        let status = self.inner.status();
        let headers = std::mem::take(self.inner.headers_mut());
        let attempts = self.attempts;
        let body = self.body().await?;
        decoder
            .read(status, &headers, body.as_ref())
            .map_err(|error| error.after_attempts(attempts))
    }

    /// The PostgREST error of a non-success response, for
    /// [`Builder::execute_raw`].
    ///
    /// [`Builder::execute_raw`]: crate::Builder::execute_raw
    pub(crate) async fn into_error(self) -> Error {
        let status = self.inner.status();
        let attempts = self.attempts;
        match self.body().await {
            Ok(body) => Error::Api(Box::new(decode::api_error(status, body.as_ref())))
                .after_attempts(attempts),
            Err(error) => error,
        }
    }

    /// Reads the body. The body of an error is read as text (UTF-8, or the
    /// charset of the response with reqwest's `charset` feature); if it
    /// cannot be read, it is empty, so the error keeps its status.
    async fn body(self) -> crate::Result<impl AsRef<[u8]>> {
        if self.is_success() {
            let read_error = self.read_error();
            return self.inner.bytes().await.map_err(read_error);
        }
        Ok(self.inner.text().await.unwrap_or_default().into())
    }

    /// The error of a failed body read, which counts the attempts.
    fn read_error(&self) -> impl FnOnce(reqwest::Error) -> Error + use<> {
        let attempts = self.attempts;
        move |error| Error::request(error).after_attempts(attempts)
    }

    /// The underlying `reqwest` response. An escape hatch: see
    /// [`postgrest::reqwest`](crate::reqwest).
    pub fn into_reqwest(self) -> reqwest::Response {
        self.inner
    }
}
