//! # postgrest-rs
//!
//! [PostgREST][postgrest] client-side library.
//!
//! This library is a thin wrapper that brings an ORM-like interface to
//! PostgREST.
//!
//! ## Usage
//!
//! Simple example:
//! ```
//! use postgrest::Postgrest;
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let client = Postgrest::new("https://your.postgrest.endpoint");
//! let resp = client
//!     .from("your_table")
//!     .select("*")
//!     .execute()
//!     .await?;
//! let body = resp
//!     .text()
//!     .await?;
//! # Ok(())
//! # }
//! ```
//!
//! Using filters:
//! ```
//! # use postgrest::Postgrest;
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! # let client = Postgrest::new("https://your.postgrest.endpoint");
//! let resp = client
//!     .from("countries")
//!     .eq("name", "Germany")
//!     .gte("id", "20")
//!     .select("*")
//!     .execute()
//!     .await?;
//! # Ok(())
//! # }
//! ```
//!
//! Updating a table:
//! ```
//! # use postgrest::Postgrest;
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! # let client = Postgrest::new("https://your.postgrest.endpoint");
//! let resp = client
//!     .from("users")
//!     .eq("username", "soedirgo")
//!     .update("{\"organization\": \"supabase\"}")
//!     .execute()
//!     .await?;
//! # Ok(())
//! # }
//! ```
//!
//! Executing stored procedures:
//! ```
//! # use postgrest::Postgrest;
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! # let client = Postgrest::new("https://your.postgrest.endpoint");
//! let resp = client
//!     .rpc("add", r#"{"a": 1, "b": 2}"#)
//!     .execute()
//!     .await?;
//! # Ok(())
//! # }
//! ```
//!
//! Check out the [README][readme] for more info.
//!
//! [postgrest]: https://postgrest.org
//! [readme]: https://github.com/supabase-community/postgrest-rs

#![warn(missing_docs)]

mod builder;
mod filter;
#[cfg(feature = "serde")]
mod serde_support;

use builder::Headers;
pub use builder::{Builder, ExplainOptions, PlanFormat};
/// The `reqwest` version this crate uses, to build the client for
/// [`Postgrest::with_client`] without a version mismatch.
pub use reqwest;
use reqwest::Client;
#[cfg(feature = "serde")]
pub use serde_support::{ApiError, PostgrestError};

/// A PostgREST client: the base URL, the schema and the headers sent with
/// every request. [`Postgrest::from`] and [`Postgrest::rpc`] start a
/// [`Builder`] for one request.
///
/// A clone shares the HTTP client and its connection pool, and copies the
/// URL, the schema and the headers.
#[derive(Clone, Debug)]
pub struct Postgrest {
    url: String,
    schema: Option<String>,
    headers: Headers,
    client: Client,
}

impl Postgrest {
    /// Creates a Postgrest client with a default `reqwest::Client`. To
    /// configure the HTTP client, use [`Postgrest::with_client`].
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
        Self::with_client(url, Client::new())
    }

    /// Creates a Postgrest client that sends its requests with `client`.
    ///
    /// Use it to set timeouts, proxies, TLS roots or connection pool options,
    /// or to share one connection pool with the rest of your application.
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
    ///     .build()?;
    /// let client = Postgrest::with_client("http://your.postgrest.endpoint", http);
    /// # Ok::<(), postgrest::reqwest::Error>(())
    /// ```
    pub fn with_client<T>(url: T, client: Client) -> Self
    where
        T: Into<String>,
    {
        Postgrest {
            url: url.into(),
            schema: None,
            headers: Headers::default(),
            client,
        }
    }

    /// Switches the schema.
    ///
    /// # Note
    ///
    /// You can only switch schemas before you call `from` or `rpc`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("http://your.postgrest.endpoint");
    /// client.schema("private");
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
            .insert_user(header_name.as_ref(), header_value.as_ref());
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
    /// client.from("table");
    /// ```
    pub fn from<T>(&self, table: T) -> Builder
    where
        T: AsRef<str>,
    {
        self.builder(join_url(&self.url, &[table.as_ref()]))
    }

    /// Perform a stored procedure call.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("http://your.postgrest.endpoint");
    /// client.rpc("multiply", r#"{"a": 1, "b": 2}"#);
    /// ```
    pub fn rpc<T, U>(&self, function: T, params: U) -> Builder
    where
        T: AsRef<str>,
        U: Into<String>,
    {
        self.builder(join_url(&self.url, &["rpc", function.as_ref()]))
            .rpc(params)
    }

    fn builder(&self, url: String) -> Builder {
        Builder::with_headers(
            url,
            self.schema.clone(),
            self.headers.clone(),
            self.client.clone(),
        )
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
            .build()
            .build();
        assert!(result.unwrap_err().is_builder());
    }

    #[test]
    fn invalid_header_name_is_a_build_error() {
        let result = Postgrest::new(REST_URL)
            .insert_header("bad name", "value")
            .rpc("function", "{}")
            .build()
            .build();
        assert!(result.unwrap_err().is_builder());
    }

    fn sent_url(builder: Builder) -> String {
        builder.build().build().unwrap().url().as_str().to_owned()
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
                sent_url(client.from("users")),
                "http://localhost:3000/users"
            );
            assert_eq!(
                sent_url(client.rpc("add", "{}")),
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
                sent_url(Postgrest::new(base).from("users")),
                "https://ref.supabase.co/rest/v1/users"
            );
        }
    }

    #[test]
    fn table_and_function_names_are_percent_encoded() {
        let client = Postgrest::new(REST_URL);
        assert_eq!(
            sent_url(client.from("my table")),
            "http://localhost:3000/my%20table"
        );
        assert_eq!(
            sent_url(client.from("a?b#c/d")),
            "http://localhost:3000/a%3Fb%23c%2Fd"
        );
        assert_eq!(
            sent_url(client.rpc("my fn", "{}")),
            "http://localhost:3000/rpc/my%20fn"
        );
    }
}
