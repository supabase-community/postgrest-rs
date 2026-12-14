//! Error codes that applications often handle, to compare with
//! [`Error::code`](crate::Error::code).
//!
//! A code is a PostgreSQL SQLSTATE, such as `23505`, or a PostgREST code,
//! such as `PGRST116`. This module names only a few of them. See the full
//! lists in the [PostgreSQL docs] and the [PostgREST docs].
//!
//! ```
//! use postgrest::{Postgrest, codes};
//!
//! # async fn run() -> postgrest::Result<()> {
//! let client = Postgrest::new("https://your.postgrest.endpoint");
//! let result = client
//!     .from("users")
//!     .insert(&serde_json::json!({"username": "supabot"}))
//!     .execute::<()>()
//!     .await;
//! match result {
//!     Err(error) if error.code() == Some(codes::UNIQUE_VIOLATION) => {
//!         println!("the user exists");
//!     }
//!     other => other?,
//! }
//! # Ok(())
//! # }
//! ```
//!
//! [PostgreSQL docs]: https://www.postgresql.org/docs/current/errcodes-appendix.html
//! [PostgREST docs]: https://docs.postgrest.org/en/stable/references/errors.html

/// `23505`: a row with the same value in a unique column, such as the
/// primary key, already exists.
pub const UNIQUE_VIOLATION: &str = "23505";

/// `23503`: a foreign key refers to a row that does not exist, or a row
/// that other rows refer to was deleted.
pub const FOREIGN_KEY_VIOLATION: &str = "23503";

/// `23502`: a `NOT NULL` column got no value.
pub const NOT_NULL_VIOLATION: &str = "23502";

/// `42501`: the role may not do this, for example because of a row level
/// security policy.
pub const INSUFFICIENT_PRIVILEGE: &str = "42501";

/// `PGRST116`: a request for one row, with
/// [`Builder::single`](crate::Builder::single), matched no row or more
/// than one.
pub const NOT_ONE_ROW: &str = "PGRST116";

/// `PGRST103`: PostgREST cannot return the requested range. For example,
/// [`Builder::range`](crate::Builder::range) starts after the last row of a
/// request with [`Builder::exact_count`](crate::Builder::exact_count).
pub const RANGE_NOT_SATISFIABLE: &str = "PGRST103";
