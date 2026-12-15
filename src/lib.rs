//! # postgrest-rs
//!
//! [PostgREST][postgrest] client-side library.
//!
//! This library is a thin wrapper that brings an ORM-like interface to
//! PostgREST. Request bodies and results are typed with serde.
//!
//! ## Usage
//!
//! Reading rows into your own type:
//! ```
//! use postgrest::Postgrest;
//! use serde::Deserialize;
//!
//! #[derive(Deserialize)]
//! struct Country {
//!     id: i64,
//!     name: String,
//! }
//!
//! # async fn run() -> postgrest::Result<()> {
//! let client = Postgrest::new("https://your.postgrest.endpoint");
//! let countries: Vec<Country> = client
//!     .from("countries")
//!     .select("id,name")
//!     .eq("name", "Germany")
//!     .execute()
//!     .await?;
//! # Ok(())
//! # }
//! ```
//!
//! Writing rows from your own type:
//! ```
//! # use postgrest::Postgrest;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize)]
//! struct NewUser<'a> {
//!     username: &'a str,
//! }
//!
//! #[derive(Deserialize)]
//! struct User {
//!     username: String,
//!     status: String,
//! }
//!
//! # async fn run() -> postgrest::Result<()> {
//! # let client = Postgrest::new("https://your.postgrest.endpoint");
//! let inserted: Vec<User> = client
//!     .from("users")
//!     .insert(&[NewUser { username: "soedirgo" }])
//!     .select("username,status")
//!     .execute()
//!     .await?;
//! # Ok(())
//! # }
//! ```
//!
//! Executing stored procedures:
//! ```
//! # use postgrest::Postgrest;
//! use serde_json::json;
//!
//! # async fn run() -> postgrest::Result<()> {
//! # let client = Postgrest::new("https://your.postgrest.endpoint");
//! let sum: i64 = client
//!     .rpc("add", &json!({ "a": 1, "b": 2 }))
//!     .execute()
//!     .await?;
//! # Ok(())
//! # }
//! ```
//!
//! JSON strings work too: [`QueryBuilder::insert_raw`], [`QueryBuilder::upsert_raw`],
//! [`QueryBuilder::update_raw`] and [`Postgrest::rpc_raw`] take the body as a
//! string, and [`Builder::execute_raw`] returns the response to read
//! yourself.
//!
//! A non-2xx response is [`Error::Api`], with PostgREST's `code`,
//! `message`, `details` and `hint`.
//!
//! ## Features
//!
//! - `rustls` (default): TLS with rustls and the aws-lc-rs crypto provider.
//! - `native-tls`: TLS with the platform's library (OpenSSL,
//!   Security.framework or SChannel).
//!
//! With both, reqwest uses native-tls, so to use only native-tls, also set
//! `default-features = false`. Without either, only `http` URLs work. On
//! wasm32, `fetch` does TLS, and these features change nothing. For other
//! reqwest features, see the [README][readme].
//!
//! Check out the [README][readme] for more info.
//!
//! [postgrest]: https://postgrest.org
//! [readme]: https://github.com/supabase-community/postgrest-rs

#![warn(missing_docs)]

mod access_token;
mod builder;
mod client_info;
mod clock;
pub mod codes;
mod deadline;
mod decode;
mod error;
mod filter;
pub mod phase;
mod response;
mod retry;

use std::{future::Future, sync::Arc, time::Duration};

use access_token::AccessToken;
pub use builder::{Builder, ExplainOptions, OrderOptions, PlanFormat, QueryBuilder, Returning};
use builder::{Core, Headers};
pub use decode::Decoder;
pub use error::{ApiError, Error, RequestError};
pub use filter::{FilterLiteral, TextSearchOptions};
/// The `http` version of [`Builder::into_http`] and [`Decoder`], to send
/// requests with another HTTP client.
///
/// These types are part of this crate's API: a move to a new `http` major
/// version is a major release of this crate.
pub use http;
/// The `reqwest` version this crate uses, to build the client for
/// [`Postgrest::with_client`] without a version mismatch.
///
/// reqwest types appear only in escape hatches: [`Postgrest::with_client`],
/// [`Builder::build`], [`Response::into_reqwest`] and
/// [`RequestError::as_reqwest`]. A move to a new reqwest major version is a
/// major release of this crate.
pub use reqwest;
use reqwest::Client;

/// A `Result` whose error is this crate's [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;
pub use response::Response;
use serde::Serialize;

/// A PostgREST client: the base URL, the schema and the headers sent with
/// every request. [`Postgrest::from`] and [`Postgrest::rpc`] start a
/// [`Builder`] for one request.
///
/// A clone shares the HTTP client and its connection pool, and copies the
/// URL, the schema and the headers.
#[derive(Clone, Debug)]
#[must_use = "a Postgrest client does nothing until you build a request with `from` or `rpc`"]
pub struct Postgrest {
    url: String,
    schema: Option<String>,
    headers: Headers,
    access_token: Option<AccessToken>,
    timeout: Option<Duration>,
    retry: bool,
    client: Client,
}

impl Postgrest {
    /// Creates a Postgrest client with a default `reqwest::Client`. To
    /// configure the HTTP client, use [`Postgrest::with_client`].
    ///
    /// The default client follows a redirect only within the origin (scheme,
    /// host and port) of the request. A redirect to another origin, also
    /// from `http` to `https` on the same host, is returned as the response,
    /// so [`Builder::execute`] returns it as [`Error::Api`]: the
    /// headers, such as the API key, and the body never reach the other
    /// origin. To read its `Location`, use [`Builder::send`].
    ///
    /// Where reqwest uses `fetch` (`wasm32-unknown-unknown` and
    /// `wasm32v1-none`), `fetch` follows redirects before reqwest sees them,
    /// so this does not apply there: see the README.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("http://your.postgrest.endpoint");
    /// ```
    pub fn new<T>(url: T) -> Self
    where
        T: Into<String>,
    {
        Self::with_client(url, default_client())
    }

    /// Creates a Postgrest client that sends its requests with `client`.
    ///
    /// Use it to set timeouts, proxies, TLS roots or connection pool options,
    /// or to share one connection pool with the rest of your application.
    /// An escape hatch: see [`postgrest::reqwest`](crate::reqwest).
    ///
    /// `Debug` for `Postgrest` prints `client`, with its default headers.
    /// Prefer [`Postgrest::insert_header`] for a key: `Debug` hides its
    /// value. For a key in the client's default headers, mark the value
    /// with `HeaderValue::set_sensitive(true)`.
    ///
    /// The redirect policy of `client` applies. It must not follow a
    /// redirect to another origin: the client would send the headers, such
    /// as the API key, there. reqwest's default policy does follow one, so
    /// set a policy, as in the example.
    ///
    /// The `X-Client-Info` header of this crate replaces one in the default
    /// headers of `client`. To send your own value, use
    /// [`Postgrest::insert_header`].
    ///
    /// # Example
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use postgrest::Postgrest;
    ///
    /// let http = postgrest::reqwest::Client::builder()
    ///     .timeout(Duration::from_secs(10))
    ///     .redirect(postgrest::reqwest::redirect::Policy::none())
    ///     .build()?;
    /// let client = Postgrest::with_client("http://your.postgrest.endpoint", http);
    /// # Ok::<(), postgrest::reqwest::Error>(())
    /// ```
    pub fn with_client<T>(url: T, client: Client) -> Self
    where
        T: Into<String>,
    {
        let mut headers = Headers::default();
        headers.map.insert("X-Client-Info", client_info::value());
        Postgrest {
            url: url.into(),
            schema: None,
            headers,
            access_token: None,
            timeout: None,
            retry: true,
            client,
        }
    }

    /// Returns this client set to the schema `schema`: the requests it builds
    /// read and write that schema. A clone made before, and the builders that
    /// already exist, keep their schema.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("http://your.postgrest.endpoint");
    /// let private = client.schema("private");
    /// let query = private.from("secrets");
    /// ```
    pub fn schema<T>(mut self, schema: T) -> Self
    where
        T: Into<String>,
    {
        self.schema = Some(schema.into());
        self
    }

    /// Add arbitrary headers to the request. For instance when you may want to connect
    /// through an API gateway that needs an API key header.
    ///
    /// If the name or the value is not a valid header, requests from this
    /// client return an error from [`Builder::execute`], until a later call
    /// sets a valid value for the same header.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint")
    ///     .insert_header("apikey", "super.secret.key")
    ///     .from("table");
    /// ```
    pub fn insert_header(
        mut self,
        header_name: impl AsRef<str>,
        header_value: impl AsRef<str>,
    ) -> Self {
        self.headers
            .insert_secret(header_name.as_ref(), header_value.as_ref());
        self
    }

    /// Returns this client set to send `token`, an access token (a JWT),
    /// with each request, in `Authorization: Bearer <token>`: a client
    /// scoped to one user, as the [access_token spec] defines it.
    ///
    /// It replaces an `Authorization` header of the client, such as the
    /// anon key. Other headers, such as `apikey`, stay. The later of `auth`
    /// and [`Postgrest::access_token`] applies, and [`Builder::auth`] on one
    /// request takes precedence. The token is not renewed: for a token that
    /// expires, use [`Postgrest::access_token`]. A clone made before, and
    /// the builders that already exist, keep their token.
    ///
    /// If `token` is not a valid header value, requests from this client
    /// return an error from [`Builder::execute`].
    ///
    /// [access_token spec]: https://github.com/supabase/sdk/blob/main/packages/capability-matrix/specs/database/configuration/access_token.md
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # let user_jwt = "";
    /// let client = Postgrest::new("https://your.supabase.endpoint/rest/v1")
    ///     .insert_header("apikey", "anon-key")
    ///     .auth(user_jwt);
    /// ```
    pub fn auth<T>(mut self, token: T) -> Self
    where
        T: AsRef<str>,
    {
        self.access_token = None;
        self.headers.insert_bearer(token.as_ref());
        self
    }

    /// Returns this client set to get the access token (a JWT) of each
    /// request from `token`, an async callback. The request then runs as the
    /// token's user, under its Row Level Security policies. See the
    /// [access_token spec].
    ///
    /// - The callback is called for each request that
    ///   [`Builder::execute`], [`Builder::execute_raw`] or [`Builder::send`]
    ///   sends. Its token goes in `Authorization: Bearer <token>`, in place
    ///   of an `Authorization` header of the client, such as the anon key.
    ///   Other headers, such as `apikey`, stay.
    /// - An error of the callback fails the request with
    ///   [`Error::AccessToken`], and the request is not sent.
    /// - When PostgREST rejects the token, with `401 Unauthorized` and
    ///   `WWW-Authenticate: Bearer error="invalid_token"` (an invalid or
    ///   expired JWT), the callback is called once more, and the request is
    ///   sent once more with the new token. The second response is the
    ///   result. Another `401`, such as one a function raises, is the
    ///   result at once.
    /// - [`Builder::auth`] sets the token of one request: the callback is
    ///   not called for it.
    /// - [`Builder::build`] and [`Builder::into_http`] cannot call an async
    ///   callback: they return [`Error::AccessToken`] for a request without
    ///   [`Builder::auth`].
    ///
    /// A clone made before, and the builders that already exist, keep their
    /// token. On wasm32, the callback and its future need not be `Send` or
    /// `Sync`.
    ///
    /// [access_token spec]: https://github.com/supabase/sdk/blob/main/packages/capability-matrix/specs/database/configuration/access_token.md
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn session_token() -> Result<String, std::io::Error> { Ok(String::new()) }
    /// let client = Postgrest::new("https://your.supabase.endpoint/rest/v1")
    ///     .insert_header("apikey", "anon-key")
    ///     // For example, the access token of the signed-in user, renewed
    ///     // when it expires.
    ///     .access_token(|| session_token());
    /// ```
    #[cfg(not(target_arch = "wasm32"))]
    pub fn access_token<F, Fut, T, E>(mut self, token: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<T, E>> + Send + 'static,
        T: Into<String>,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        self.access_token = Some(AccessToken::new(Arc::new(move || {
            let token = token();
            Box::pin(async move { token.await.map(Into::into).map_err(Into::into) })
        })));
        self
    }

    /// Returns this client set to get the access token of each request from
    /// `token`, an async callback. On wasm32, the callback and its future
    /// need not be `Send` or `Sync`; otherwise as on other targets.
    #[cfg(target_arch = "wasm32")]
    pub fn access_token<F, Fut, T, E>(mut self, token: F) -> Self
    where
        F: Fn() -> Fut + 'static,
        Fut: Future<Output = std::result::Result<T, E>> + 'static,
        T: Into<String>,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        self.access_token = Some(AccessToken::new(Arc::new(move || {
            let token = token();
            Box::pin(async move { token.await.map(Into::into).map_err(Into::into) })
        })));
        self
    }

    /// Returns this client set to fail a request that takes longer than
    /// `timeout`, from its start to the end of the response body, with an
    /// [`Error::Request`] that [`RequestError::is_timeout`] tells apart.
    ///
    /// The timeout is one deadline for the whole request: the callback of
    /// [`Postgrest::access_token`], the attempts of an automatic
    /// [`retry`](Postgrest::retry) and the waits between them, and the
    /// request sent again after a token renewal all count toward it. An
    /// attempt that reaches the deadline is not sent again, and a retry
    /// whose wait would pass it is not made: the last attempt's response or
    /// error is then the result. The callback itself is not cancelled.
    ///
    /// It works on every target, also on wasm32, where reqwest's client has
    /// no timeout. It replaces the timeout of a client passed to
    /// [`Postgrest::with_client`]. The request of [`Builder::into_http`]
    /// has no timeout: set it on the client that sends it.
    ///
    /// On wasm32, `fetch` waits at most about 24.8 days (`i32::MAX`
    /// milliseconds), and a timeout while the response body is read is an
    /// [`Error::Request`] that [`RequestError::is_timeout`] does not tell
    /// apart.
    ///
    /// # Example
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint")
    ///     .timeout(Duration::from_secs(10));
    /// ```
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Returns this client with automatic retries on (the default) or off.
    ///
    /// With retries on, a `GET` or `HEAD` request is sent again after a
    /// network failure (no connection, a dropped connection, or the timeout
    /// of a client passed to [`Postgrest::with_client`]) or a `503` or
    /// `520` response, at most 4 attempts in all. Reaching the
    /// [`timeout`](Postgrest::timeout) of this client is not retried. The last attempt's response or
    /// error is the result; after retries, the error message ends with the
    /// count, as in `(after 4 attempts)`. Before the n-th retry, the client waits the
    /// response's `Retry-After`, or a random time up to 1, 2 and then 4
    /// seconds, and it sends `X-Retry-Count: n`. A `Retry-After` over 30
    /// seconds ends the retries. Other methods are never sent again, because
    /// a write could take effect twice: a function call is retried only
    /// when it is sent as `GET`, with [`Builder::get`].
    ///
    /// [`Builder::retry`] replaces this switch for one request. Retries
    /// apply to [`Builder::execute`], [`Builder::send`] and the other send
    /// methods; the request of [`Builder::into_http`] is sent once by your
    /// own client. The request sent again after the token renewal of
    /// [`Postgrest::access_token`] gets attempts of its own. Drop the
    /// future to cancel a request, waits included.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint").retry(false);
    /// ```
    pub fn retry(mut self, enabled: bool) -> Self {
        self.retry = enabled;
        self
    }

    /// Perform a table operation.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("http://your.postgrest.endpoint");
    /// let query = client.from("table");
    /// ```
    pub fn from<T>(&self, table: T) -> QueryBuilder
    where
        T: AsRef<str>,
    {
        QueryBuilder::new(self.core(join_url(&self.url, &[table.as_ref()])))
    }

    /// Performs a stored procedure call with serializable `params`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde_json::json;
    ///
    /// # async fn run() -> postgrest::Result<()> {
    /// let client = Postgrest::new("http://your.postgrest.endpoint");
    /// let product: i64 = client
    ///     .rpc("multiply", &json!({ "a": 1, "b": 2 }))
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn rpc<T, U>(&self, function: T, params: &U) -> Builder<phase::Rpc>
    where
        T: AsRef<str>,
        U: Serialize + ?Sized,
    {
        Builder::new(
            self.rpc_core(function.as_ref()).json_body(params),
            phase::Rpc,
        )
    }

    /// Performs a stored procedure call with `params`, a JSON string.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("http://your.postgrest.endpoint");
    /// let query = client.rpc_raw("multiply", r#"{"a": 1, "b": 2}"#);
    /// ```
    pub fn rpc_raw<T, U>(&self, function: T, params: U) -> Builder<phase::Rpc>
    where
        T: AsRef<str>,
        U: Into<String>,
    {
        Builder::new(
            self.rpc_core(function.as_ref()).raw_body(params),
            phase::Rpc,
        )
    }

    fn rpc_core(&self, function: &str) -> Core {
        self.core(join_url(&self.url, &["rpc", function]))
            .with_method(reqwest::Method::POST)
    }

    fn core(&self, url: String) -> Core {
        let mut builder = Core::with_headers(
            url,
            self.schema.clone(),
            self.headers.clone(),
            self.client.clone(),
        );
        builder.access_token = self.access_token.clone();
        builder.timeout = self.timeout;
        builder.retry = self.retry;
        builder
    }
}

/// The client of [`Postgrest::new`]: reqwest's default, except that a
/// redirect to another origin is not followed.
/// See https://github.com/supabase/sdk/blob/main/docs/principles.md#redirects-stay-on-the-origin
fn default_client() -> Client {
    // The targets where reqwest uses `fetch`, which has no redirect policy:
    // it follows redirects itself.
    #[cfg(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none")))]
    {
        Client::new()
    }
    #[cfg(not(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none"))))]
    {
        use reqwest::redirect::Policy;

        let default = Policy::default();
        let policy = Policy::custom(move |attempt| {
            let origin = attempt.previous().first().map(reqwest::Url::origin);
            if origin.as_ref() == Some(&attempt.url().origin()) {
                default.redirect(attempt)
            } else {
                attempt.stop()
            }
        });
        Client::builder()
            .redirect(policy)
            .build()
            .expect("the default client builds, as with Client::new")
    }
}

/// Appends path `segments` to `base`, percent-encoding each one, so a name
/// with a space, `?`, `#`, `/` or `%` stays one segment. (URL rules drop the
/// names `.` and `..`.) Trailing slashes on `base` do not add empty
/// segments. If `base` is not a valid URL, the segments are joined as text,
/// and reqwest reports the error when the request is sent.
fn join_url(base: &str, segments: &[&str]) -> String {
    let base = base.trim_end_matches('/');
    reqwest::Url::parse(base)
        .ok()
        .and_then(|mut url| {
            url.path_segments_mut()
                .ok()?
                .pop_if_empty()
                .extend(segments);
            Some(url.into())
        })
        .unwrap_or_else(|| format!("{}/{}", base, segments.join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST_URL: &str = "http://localhost:3000";

    #[test]
    fn initialize() {
        assert_eq!(Postgrest::new(REST_URL).url, REST_URL);
    }

    #[test]
    fn switch_schema() {
        assert_eq!(
            Postgrest::new(REST_URL).schema("private").schema,
            Some("private".to_string())
        );
    }

    #[test]
    fn with_insert_header() {
        assert_eq!(
            Postgrest::new(REST_URL)
                .insert_header("apikey", "super.secret.key")
                .headers
                .map
                .get("apikey")
                .unwrap(),
            "super.secret.key"
        );
    }

    #[test]
    fn insert_header_accepts_header_name_constant() {
        let client =
            Postgrest::new(REST_URL).insert_header(reqwest::header::AUTHORIZATION, "Bearer token");
        assert_eq!(client.headers.map["authorization"], "Bearer token");
    }

    #[test]
    fn invalid_header_value_is_a_build_error() {
        let result = Postgrest::new(REST_URL)
            .insert_header("apikey", "bad\nkey")
            .from("table")
            .select("*")
            .build()
            .unwrap()
            .build();
        assert!(result.unwrap_err().is_builder());
    }

    #[test]
    fn invalid_header_name_is_a_build_error() {
        let result = Postgrest::new(REST_URL)
            .insert_header("bad name", "value")
            .rpc_raw("function", "{}")
            .build()
            .unwrap()
            .build();
        assert!(result.unwrap_err().is_builder());
    }

    fn sent_url<Op: phase::Operation>(builder: Builder<Op>) -> String {
        builder
            .build()
            .unwrap()
            .build()
            .unwrap()
            .url()
            .as_str()
            .to_owned()
    }

    #[test]
    fn into_http_carries_the_client_info() {
        let (request, _) = Postgrest::new(REST_URL)
            .from("users")
            .select("*")
            .into_http()
            .unwrap();
        let value = request.headers()["x-client-info"].to_str().unwrap();
        assert!(value.starts_with("postgrest-rs/"), "{value}");
    }

    #[test]
    fn base_url_trailing_slash_does_not_change_urls() {
        for base in [
            "http://localhost:3000",
            "http://localhost:3000/",
            "http://localhost:3000///",
        ] {
            let client = Postgrest::new(base);
            assert_eq!(
                sent_url(client.from("users").delete()),
                "http://localhost:3000/users"
            );
            assert_eq!(
                sent_url(client.rpc_raw("add", "{}")),
                "http://localhost:3000/rpc/add"
            );
        }
    }

    #[test]
    fn base_url_path_is_kept() {
        for base in [
            "https://ref.supabase.co/rest/v1",
            "https://ref.supabase.co/rest/v1/",
            "https://ref.supabase.co/rest/v1//",
        ] {
            assert_eq!(
                sent_url(Postgrest::new(base).from("users").delete()),
                "https://ref.supabase.co/rest/v1/users"
            );
        }
    }

    #[test]
    fn table_and_function_names_are_percent_encoded() {
        let client = Postgrest::new(REST_URL);
        assert_eq!(
            sent_url(client.from("my table").delete()),
            "http://localhost:3000/my%20table"
        );
        assert_eq!(
            sent_url(client.from("a?b#c/d").delete()),
            "http://localhost:3000/a%3Fb%23c%2Fd"
        );
        assert_eq!(
            sent_url(client.rpc_raw("my fn", "{}")),
            "http://localhost:3000/rpc/my%20fn"
        );
    }
}

/// Dropping a builder value is a warning, so a call such as
/// `client.schema("private");` cannot be lost:
///
/// ```compile_fail
/// #![deny(unused_must_use)]
/// let client = postgrest::Postgrest::new("http://localhost:3000");
/// client.from("users").select("*");
/// ```
///
/// ```compile_fail
/// #![deny(unused_must_use)]
/// let client = postgrest::Postgrest::new("http://localhost:3000");
/// client.schema("private");
/// ```
///
/// ```compile_fail
/// #![deny(unused_must_use)]
/// postgrest::OrderOptions::default().descending();
/// ```
///
/// ```compile_fail
/// #![deny(unused_must_use)]
/// postgrest::ExplainOptions::default().analyze(true);
/// ```
///
/// ```compile_fail
/// #![deny(unused_must_use)]
/// postgrest::TextSearchOptions::default().websearch();
/// ```
///
/// The same calls compile when their results are kept, so the failures above
/// come from `#[must_use]`, not from a mistake in the examples:
///
/// ```
/// #![deny(unused_must_use)]
/// let client = postgrest::Postgrest::new("http://localhost:3000");
/// let _query = client.from("users").select("*");
/// let _client = client.schema("private");
/// let _order = postgrest::OrderOptions::default().descending();
/// let _explain = postgrest::ExplainOptions::default().analyze(true);
/// let _search = postgrest::TextSearchOptions::default().websearch();
/// ```
#[cfg(doctest)]
pub struct MustUse;
