//! The phases of a request.
//!
//! [`Postgrest::from`](crate::Postgrest::from) gives a
//! [`QueryBuilder`](crate::QueryBuilder), which has only the verbs:
//! `select`, `insert`, `upsert`, `update` and `delete`.
//! [`Postgrest::rpc`](crate::Postgrest::rpc) gives a function call. Each verb
//! returns a [`Builder`](crate::Builder) in its phase, such as
//! `Builder<Select>`, and each phase has only the methods that PostgREST
//! applies to it. A filter on an insert, for example, does not compile,
//! because PostgREST would ignore it.
//!
//! The traits in this module say which phases have which methods. They are
//! sealed: you can use them as bounds, but you cannot implement them.
//!
//! ```
//! use postgrest::{
//!     Builder, Postgrest,
//!     phase::{Filterable, Format},
//! };
//!
//! // A helper for every request that takes filters.
//! fn by_name<Op: Filterable, F: Format>(b: Builder<Op, F>, n: &str) -> Builder<Op, F> {
//!     b.eq("name", n)
//! }
//!
//! let client = Postgrest::new("http://localhost:3000");
//! let _ = by_name(client.from("t").select("*"), "x");
//! let _ = by_name(client.from("t").update(&serde_json::json!({})), "x");
//! ```
//!
//! # What does not compile
//!
//! Each call below compiled with the single builder of earlier versions.
//! PostgREST ignored it, or it sent the wrong request.
//!
//! These compile:
//!
//! ```
//! # use postgrest::{OrderOptions, Postgrest, Returning};
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! let _ = client.from("t").select("*").eq("a", "1");
//! let _ = client.from("t").delete().eq("a", "1");
//! let _ = client
//!     .from("t")
//!     .update(&json!({}))
//!     .eq("a", "1")
//!     .max_affected(1)
//!     .returning(Returning::Minimal);
//! let _ = client
//!     .from("t")
//!     .upsert(&json!({}))
//!     .on_conflict("a")
//!     .ignore_duplicates()
//!     .default_to_null(false)
//!     .order("a", OrderOptions::default());
//! let _ = client.from("t").insert(&json!({})).select("*").single();
//! let _ = client.from("t").select("*").head();
//! let _ = client.rpc("f", &json!({})).get().eq("a", "1").limit(1);
//! let _ = client.rpc("f", &json!({})).max_affected(1);
//! let _ = client
//!     .from("t")
//!     .select("*")
//!     .csv()
//!     .eq("a", "1")
//!     .limit(1)
//!     .execute_raw()
//!     .await;
//! # }
//! ```
//!
//! A filter on an insert or an upsert:
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").insert(&json!({})).eq("a", "1");
//! # }
//! ```
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").upsert(&json!({})).eq("a", "1");
//! # }
//! ```
//!
//! A second verb, or a verb on a function call:
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").insert(&json!({})).delete();
//! # }
//! ```
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.rpc("f", &json!({})).insert(&json!({}));
//! # }
//! ```
//!
//! `get` on a table, and `head` on a write:
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").select("*").get();
//! # }
//! ```
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").delete().head();
//! # }
//! ```
//!
//! The upsert options on another verb:
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").insert(&json!({})).ignore_duplicates();
//! # }
//! ```
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").update(&json!({})).on_conflict("a");
//! # }
//! ```
//!
//! `default_to_null` off an insert or upsert:
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").update(&json!({})).default_to_null(false);
//! # }
//! ```
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.rpc("f", &json!({})).default_to_null(false);
//! # }
//! ```
//!
//! `max_affected` on a read or an insert:
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").select("*").max_affected(1);
//! # }
//! ```
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").insert(&json!({})).max_affected(1);
//! # }
//! ```
//!
//! `returning` on a read or a function call:
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").select("*").returning(postgrest::Returning::Minimal);
//! # }
//! ```
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.rpc("f", &json!({})).returning(postgrest::Returning::Minimal);
//! # }
//! ```
//!
//! `limit` or `range` on an insert or an upsert:
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").insert(&json!({})).limit(1);
//! # }
//! ```
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").upsert(&json!({})).range(0, 1);
//! # }
//! ```
//!
//! A JSON method after `csv`:
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").select("*").csv().execute::<serde_json::Value>().await;
//! # }
//! ```
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").select("*").csv().strip_nulls();
//! # }
//! ```
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").select("*").csv().single();
//! # }
//! ```
//!
//! A filter before the verb, and a read with no verb:
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").eq("a", "1");
//! # }
//! ```
//!
//! ```compile_fail
//! # use postgrest::Postgrest;
//! # use serde_json::json;
//! # async fn run(client: Postgrest) {
//! client.from("t").execute::<serde_json::Value>().await;
//! # }
//! ```

use std::fmt::Debug;

pub(crate) mod sealed {
    /// What a phase tells the builder. Private, so the phases are closed.
    pub trait Operation {
        /// Whether the request calls a function.
        const IS_RPC: bool = false;

        /// The `resolution` of the `Prefer` header: an upsert's.
        fn resolution(&self) -> Option<&'static str> {
            None
        }
    }

    pub trait Format {}
}

/// A phase of a request: [`Select`], [`Insert`], [`Upsert`], [`Update`],
/// [`Delete`], [`Rpc`] or [`RpcGet`]. Every [`Builder`](crate::Builder)
/// method that is on all phases has this bound.
pub trait Operation: sealed::Operation + Clone + Debug + Send + Sync + 'static {}

/// The phases that take filters, such as
/// [`eq`](crate::Builder::eq): [`Select`], [`Update`], [`Delete`], [`Rpc`]
/// and [`RpcGet`]. Not an insert or an upsert, which write new rows.
pub trait Filterable: Operation {}

/// The phases that take [`limit`](crate::Builder::limit) and
/// [`range`](crate::Builder::range): [`Select`], [`Update`], [`Delete`],
/// [`Rpc`] and [`RpcGet`]. PostgREST ignores them on an insert or an upsert.
pub trait Paginated: Operation {}

/// The writes to a table, which take
/// [`returning`](crate::Builder::returning): [`Insert`], [`Upsert`],
/// [`Update`] and [`Delete`].
pub trait Write: Operation {}

/// The writes of new rows, which take
/// [`default_to_null`](crate::Builder::default_to_null): [`Insert`] and
/// [`Upsert`].
pub trait NewRows: Write {}

/// The phases that take [`max_affected`](crate::Builder::max_affected):
/// [`Update`], [`Delete`] and [`Rpc`].
pub trait MaxAffected: Operation {}

/// The format of the response: [`Json`], or [`Csv`] after
/// [`csv`](crate::Builder::csv).
pub trait Format: sealed::Format + Clone + Debug + Send + Sync + 'static {}

/// A read: [`QueryBuilder::select`](crate::QueryBuilder::select).
#[derive(Clone, Copy, Debug, Default)]
pub struct Select;

/// An insert: [`QueryBuilder::insert`](crate::QueryBuilder::insert).
#[derive(Clone, Copy, Debug, Default)]
pub struct Insert;

/// An upsert: [`QueryBuilder::upsert`](crate::QueryBuilder::upsert).
#[derive(Clone, Copy, Debug, Default)]
pub struct Upsert {
    pub(crate) ignore_duplicates: bool,
}

/// An update: [`QueryBuilder::update`](crate::QueryBuilder::update).
#[derive(Clone, Copy, Debug, Default)]
pub struct Update;

/// A delete: [`QueryBuilder::delete`](crate::QueryBuilder::delete).
#[derive(Clone, Copy, Debug, Default)]
pub struct Delete;

/// A function call: [`Postgrest::rpc`](crate::Postgrest::rpc).
#[derive(Clone, Copy, Debug, Default)]
pub struct Rpc;

/// A read-only function call: [`get`](crate::Builder::<Rpc>::get) or
/// [`head`](crate::Builder::<Rpc>::head) on an [`Rpc`].
#[derive(Clone, Copy, Debug, Default)]
pub struct RpcGet;

/// A JSON response, the default.
#[derive(Clone, Copy, Debug, Default)]
pub struct Json;

/// A CSV response: [`csv`](crate::Builder::csv).
#[derive(Clone, Copy, Debug, Default)]
pub struct Csv;

impl sealed::Operation for Select {}
impl sealed::Operation for Insert {}
impl sealed::Operation for Upsert {
    fn resolution(&self) -> Option<&'static str> {
        Some(if self.ignore_duplicates {
            "ignore-duplicates"
        } else {
            "merge-duplicates"
        })
    }
}
impl sealed::Operation for Update {}
impl sealed::Operation for Delete {}
impl sealed::Operation for Rpc {
    const IS_RPC: bool = true;
}
impl sealed::Operation for RpcGet {
    const IS_RPC: bool = true;
}

impl Operation for Select {}
impl Operation for Insert {}
impl Operation for Upsert {}
impl Operation for Update {}
impl Operation for Delete {}
impl Operation for Rpc {}
impl Operation for RpcGet {}

impl Filterable for Select {}
impl Filterable for Update {}
impl Filterable for Delete {}
impl Filterable for Rpc {}
impl Filterable for RpcGet {}

impl Paginated for Select {}
impl Paginated for Update {}
impl Paginated for Delete {}
impl Paginated for Rpc {}
impl Paginated for RpcGet {}

impl Write for Insert {}
impl Write for Upsert {}
impl Write for Update {}
impl Write for Delete {}

impl NewRows for Insert {}
impl NewRows for Upsert {}

impl MaxAffected for Update {}
impl MaxAffected for Delete {}
impl MaxAffected for Rpc {}

impl sealed::Format for Json {}
impl sealed::Format for Csv {}
impl Format for Json {}
impl Format for Csv {}
