use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fmt,
    marker::PhantomData,
    sync::Arc,
    time::Duration,
};

use serde::{
    Serialize,
    de::{DeserializeOwned, IgnoredAny},
};
use serde_json::{Map, Value};

use crate::{
    Decoder, Error, Response,
    access_token::AccessToken,
    deadline::Deadline,
    decode::check_rollback,
    filter::push_quoted,
    phase::{
        Csv, Delete, Format, Insert, Json, MaxAffected, NewRows, Operation, Paginated, Rpc, RpcGet,
        Select, Update, Upsert, Write,
    },
    retry,
};
use reqwest::{
    Client, Method, RequestBuilder,
    header::{HeaderMap, HeaderName, HeaderValue},
};

/// The `Accept` type for one JSON object instead of an array.
const OBJECT_JSON: &str = "application/vnd.pgrst.object+json";
const JSON: &str = "application/json";
const ARRAY_JSON_WITHOUT_NULLS: &str = "application/vnd.pgrst.array+json;nulls=stripped";
const OBJECT_JSON_WITHOUT_NULLS: &str = "application/vnd.pgrst.object+json;nulls=stripped";

/// Request headers, plus the headers given with an invalid name or value.
/// An invalid header becomes a request error in [`Headers::apply`] instead
/// of a panic. As in a `HeaderMap`, the last value for a name wins, so a
/// later valid value fixes an invalid one.
#[derive(Clone, Default)]
pub(crate) struct Headers {
    pub(crate) map: HeaderMap,
    invalid: Vec<(String, String)>,
}

// Shows only the names of invalid headers: their values can be tokens.
impl fmt::Debug for Headers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let invalid_names: Vec<&str> = self.invalid.iter().map(|(n, _)| n.as_str()).collect();
        f.debug_struct("Headers")
            .field("map", &self.map)
            .field("invalid_names", &invalid_names)
            .finish()
    }
}

impl Headers {
    /// Inserts a header given as user strings.
    pub(crate) fn insert_user(&mut self, name: &str, value: &str) {
        self.invalid.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        match (HeaderName::try_from(name), HeaderValue::try_from(value)) {
            (Ok(name), Ok(value)) => {
                self.map.insert(name, value);
            }
            _ => self.invalid.push((name.to_owned(), value.to_owned())),
        }
    }

    /// Like [`Headers::insert_user`], for a value that can be a key or a
    /// token: it is marked sensitive, so `Debug` does not print it.
    pub(crate) fn insert_secret(&mut self, name: &str, value: &str) {
        self.insert_user(name, value);
        if let Some(value) = self.map.get_mut(name) {
            value.set_sensitive(true);
        }
    }

    /// Sets `Authorization: Bearer <token>`, hidden from `Debug`.
    pub(crate) fn insert_bearer(&mut self, token: &str) {
        self.insert_secret("Authorization", &format!("Bearer {token}"));
    }

    fn apply(self, request: RequestBuilder) -> RequestBuilder {
        let request = request.headers(self.map);
        match self.invalid.into_iter().next() {
            // reqwest rejects the invalid pair and keeps the error until the
            // request is built or sent.
            Some((name, value)) => request.header(name, value),
            None => request,
        }
    }
}

/// The verbs of a table: [`select`](QueryBuilder::select),
/// [`insert`](QueryBuilder::insert), [`upsert`](QueryBuilder::upsert),
/// [`update`](QueryBuilder::update) and [`delete`](QueryBuilder::delete).
/// [`Postgrest::from`](crate::Postgrest::from) returns it.
///
/// Each verb returns a [`Builder`] in its phase, which has the filters and
/// the modifiers that apply to it. See [`phase`](crate::phase).
#[derive(Clone, Debug)]
#[must_use = "a QueryBuilder sends nothing: pick a verb with select, insert, upsert, update or delete"]
pub struct QueryBuilder {
    core: Core,
}

/// Builds one request: filters, modifiers and the body. Send it with
/// [`Builder::execute`] to get a typed result, with [`Builder::execute_raw`]
/// or [`Builder::send`] to get the response, or get the `reqwest` request with
/// [`Builder::build`].
///
/// `Op` is the phase of the request, such as [`Select`] or [`Insert`]: it
/// decides which methods the builder has. `F` is the format of the response:
/// [`Json`], or [`Csv`] after [`Builder::csv`]. See [`phase`](crate::phase).
#[derive(Clone, Debug)]
#[must_use = "a Builder sends nothing until you call `execute`, `execute_with_count`, `execute_raw` or `send`, or turn it into a request with `build` or `into_http`"]
pub struct Builder<Op, F = Json> {
    pub(crate) core: Core,
    op: Op,
    format: PhantomData<F>,
}

impl<Op, F> Builder<Op, F> {
    pub(crate) fn new(core: Core, op: Op) -> Self {
        Builder {
            core,
            op,
            format: PhantomData,
        }
    }
}

/// The state that every phase shares.
#[derive(Clone, Debug)]
pub(crate) struct Core {
    /// Set by the verb; `get` and `head` on a function call set `GET`.
    method: Method,
    url: String,
    schema: Option<String>,
    // Need this to allow access from `filter.rs`
    pub(crate) queries: Vec<(String, String)>,
    headers: Headers,
    prefer: Prefer,
    /// The JSON body, or the error from serializing a typed body, which
    /// `build` returns.
    body: Option<Result<String, Arc<serde_json::Error>>>,
    /// Set by `maybe_single`: `execute` reads "no row" as JSON `null`.
    maybe_single: bool,
    /// Set by `strip_nulls`: `build` asks for the JSON shape without nulls.
    strip_nulls: bool,
    /// Set by `head`: `build` sends a read as `HEAD`.
    head: bool,
    /// The callback of `Postgrest::access_token`, until `auth` sets a token
    /// for this request.
    pub(crate) access_token: Option<AccessToken>,
    /// The timeout of `Postgrest::timeout`.
    pub(crate) timeout: Option<Duration>,
    /// Set by `Postgrest::retry` and `Builder::retry`.
    pub(crate) retry: bool,
    // sharing a client is a good idea, performance wise
    // the client has to live at least as much as the builder
    client: Client,
}

/// Parts of the `Prefer` header. Methods set them independently, and
/// `build()` joins them into one header.
#[derive(Clone, Debug, Default)]
struct Prefer {
    return_: Option<&'static str>,
    missing: Option<&'static str>,
    count: Option<&'static str>,
    /// Set by `max_affected`; sent with `handling=strict`.
    max_affected: Option<u64>,
    /// Set by `dry_run`.
    tx_rollback: bool,
}

impl Prefer {
    /// The header value. A read sends only the count and tx parts, and only a
    /// request that can `limit` changes sends `max_affected`. A write with
    /// `select_rows` (a `select` on a table write) asks for the written rows,
    /// unless `return_` says otherwise; without either, PostgREST's default
    /// (no rows) applies. `resolution` is an upsert's.
    fn header_value(
        &self,
        is_read: bool,
        limit: bool,
        select_rows: bool,
        resolution: Option<&'static str>,
    ) -> Option<HeaderValue> {
        let return_ = self
            .return_
            .or(select_rows.then(|| Returning::Representation.prefer()));
        let max_affected = self.max_affected.filter(|_| limit);
        let max_affected_text = max_affected.map(|n| n.to_string());
        let parts = [
            ("return", return_),
            ("resolution", resolution),
            ("missing", self.missing),
            ("count", self.count),
            ("handling", max_affected.map(|_| "strict")),
            ("max-affected", max_affected_text.as_deref()),
            ("tx", self.tx_rollback.then_some("rollback")),
        ];
        let mut value = String::new();
        for (key, part) in parts {
            if is_read && !matches!(key, "count" | "tx") {
                continue;
            }
            if let Some(part) = part {
                if !value.is_empty() {
                    value.push(',');
                }
                value.push_str(key);
                value.push('=');
                value.push_str(part);
            }
        }
        (!value.is_empty())
            .then(|| HeaderValue::from_str(&value).expect("Prefer parts are ASCII constants"))
    }
}

/// What an insert, upsert, update or delete returns. See
/// [`Builder::returning`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Returning {
    /// The written rows (`Prefer: return=representation`).
    Representation,
    /// No body (`Prefer: return=minimal`), PostgREST's default.
    Minimal,
    /// No body, but the `Location` header of an inserted row
    /// (`Prefer: return=headers-only`).
    HeadersOnly,
}

impl Returning {
    fn prefer(self) -> &'static str {
        match self {
            Returning::Representation => "representation",
            Returning::Minimal => "minimal",
            Returning::HeadersOnly => "headers-only",
        }
    }
}

/// The `columns` query param for a JSON `body` that is an array of rows:
/// every key of every row, quoted. `None` for any other body.
fn columns_of(body: &str) -> Option<String> {
    let rows: Vec<BTreeMap<String, IgnoredAny>> = serde_json::from_str(body).ok()?;
    let columns: BTreeSet<&str> = rows
        .iter()
        .flat_map(BTreeMap::keys)
        .map(String::as_str)
        .collect();
    let mut value = String::new();
    for column in columns {
        if !value.is_empty() {
            value.push(',');
        }
        push_quoted(&mut value, column);
    }
    (!value.is_empty()).then_some(value)
}

/// The query param `key` for the main table, or `table.key` for a
/// referenced (embedded) table. An empty `table` means the main table.
pub(crate) fn param_key<'a>(table: Option<&str>, key: &'a str) -> Cow<'a, str> {
    match table {
        Some(table) if !table.is_empty() => Cow::Owned(format!("{}.{}", table, key)),
        _ => Cow::Borrowed(key),
    }
}

/// Options for [`Builder::order`] and [`Builder::referenced_order`].
///
/// The default is ascending, with PostgreSQL's default place for nulls
/// (last when ascending, first when descending).
///
/// ```
/// use postgrest::OrderOptions;
///
/// let newest_first = OrderOptions::default().descending().nulls_last();
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[must_use]
pub struct OrderOptions {
    descending: bool,
    nulls_first: Option<bool>,
}

impl OrderOptions {
    /// Orders from the largest to the smallest value.
    pub fn descending(mut self) -> Self {
        self.descending = true;
        self
    }

    /// Orders from the smallest to the largest value (the default).
    pub fn ascending(mut self) -> Self {
        self.descending = false;
        self
    }

    /// Puts nulls before the other values.
    pub fn nulls_first(mut self) -> Self {
        self.nulls_first = Some(true);
        self
    }

    /// Puts nulls after the other values.
    pub fn nulls_last(mut self) -> Self {
        self.nulls_first = Some(false);
        self
    }

    /// The order term for `column`, such as `name.desc.nullslast`.
    fn term(self, column: &str) -> String {
        let direction = if self.descending { "desc" } else { "asc" };
        let nulls = match self.nulls_first {
            Some(true) => ".nullsfirst",
            Some(false) => ".nullslast",
            None => "",
        };
        format!("{}.{}{}", column, direction, nulls)
    }
}

/// Output format of an execution plan. See [`Builder::explain_with_options`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlanFormat {
    /// `application/vnd.pgrst.plan+json`
    #[default]
    Json,
    /// `application/vnd.pgrst.plan+text`
    Text,
}

/// Options for [`Builder::explain_with_options`]. They map to the
/// PostgreSQL `EXPLAIN` options that PostgREST supports.
///
/// Start from `ExplainOptions::default()` and set options with the methods
/// of the same names:
///
/// ```
/// use postgrest::{ExplainOptions, PlanFormat};
///
/// let options = ExplainOptions::default()
///     .format(PlanFormat::Text)
///     .analyze(true);
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[must_use]
pub struct ExplainOptions {
    format: PlanFormat,
    analyze: bool,
    verbose: bool,
    settings: bool,
    buffers: bool,
    wal: bool,
    for_media_type: Option<String>,
}

impl ExplainOptions {
    /// Output format of the plan. Defaults to JSON.
    pub fn format(mut self, format: PlanFormat) -> Self {
        self.format = format;
        self
    }

    /// Run the query and show actual run times (`EXPLAIN ANALYZE`).
    ///
    /// Note: with `analyze`, PostgreSQL runs the query, including writes.
    pub fn analyze(mut self, analyze: bool) -> Self {
        self.analyze = analyze;
        self
    }

    /// Show additional information (`VERBOSE`).
    pub fn verbose(mut self, verbose: bool) -> Self {
        self.verbose = verbose;
        self
    }

    /// Show modified configuration parameters (`SETTINGS`).
    pub fn settings(mut self, settings: bool) -> Self {
        self.settings = settings;
        self
    }

    /// Show buffer usage (`BUFFERS`).
    pub fn buffers(mut self, buffers: bool) -> Self {
        self.buffers = buffers;
        self
    }

    /// Show WAL record generation (`WAL`).
    pub fn wal(mut self, wal: bool) -> Self {
        self.wal = wal;
        self
    }

    /// The media type to get the plan for, for example `"text/csv"`.
    /// PostgREST defaults to `application/json`.
    /// Characters that are not allowed in a quoted header parameter are
    /// removed.
    pub fn for_media_type(mut self, media_type: impl Into<String>) -> Self {
        self.for_media_type = Some(media_type.into());
        self
    }

    fn to_accept_header(&self) -> String {
        let format = match self.format {
            PlanFormat::Json => "json",
            PlanFormat::Text => "text",
        };
        let mut value = format!("application/vnd.pgrst.plan+{}", format);
        if let Some(media_type) = &self.for_media_type {
            let media_type: String = media_type
                .chars()
                .filter(|c| c.is_ascii_graphic() && *c != '"' && *c != '\\')
                .collect();
            value.push_str(&format!("; for=\"{}\"", media_type));
        }
        let options: Vec<&str> = [
            (self.analyze, "analyze"),
            (self.verbose, "verbose"),
            (self.settings, "settings"),
            (self.buffers, "buffers"),
            (self.wal, "wal"),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| *name)
        .collect();
        if !options.is_empty() {
            value.push_str(&format!("; options={}", options.join("|")));
        }
        value
    }
}

impl Core {
    /// Creates the state of a request to a `url` that is already joined,
    /// such as the ones `Postgrest::from` and `Postgrest::rpc` build.
    pub(crate) fn with_headers(
        url: String,
        schema: Option<String>,
        headers: Headers,
        client: Client,
    ) -> Self {
        let mut builder = Core {
            method: Method::GET,
            url,
            schema,
            queries: Vec::new(),
            headers,
            prefer: Prefer::default(),
            body: None,
            maybe_single: false,
            strip_nulls: false,
            head: false,
            access_token: None,
            timeout: None,
            retry: true,
            client,
        };
        builder
            .headers
            .map
            .insert("Accept", HeaderValue::from_static("application/json"));
        builder
    }

    /// Sets the HTTP method of a verb.
    pub(crate) fn with_method(mut self, method: Method) -> Self {
        self.method = method;
        self
    }

    fn with_token(&mut self, token: &str) {
        self.headers.insert_bearer(token);
    }

    fn auth(&mut self, token: &str) {
        // A token for this request takes precedence over the callback of
        // `Postgrest::access_token`.
        self.access_token = None;
        self.with_token(token);
    }

    /// Appends a term to the order param of `table` (or the main table), so
    /// chained order calls send one param instead of duplicates.
    fn append_order(&mut self, table: Option<&str>, column: &str, options: OrderOptions) {
        let key = param_key(table, "order");
        let term = options.term(column);
        match self.query_mut(&key) {
            Some(existing) => {
                existing.push(',');
                existing.push_str(&term);
            }
            None => self.queries.push((key.into_owned(), term)),
        }
    }

    /// The value of the first `key` query param, if there is one.
    fn query_mut(&mut self, key: &str) -> Option<&mut String> {
        self.queries
            .iter_mut()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    /// Sets the `key` query param, replacing any earlier value.
    fn set_query(&mut self, key: &str, value: String) {
        match self.query_mut(key) {
            Some(existing) => *existing = value,
            None => self.queries.push((key.to_owned(), value)),
        }
    }

    fn set_range(&mut self, table: Option<&str>, low: u64, high: u64) {
        let count = if high < low {
            0
        } else {
            (high - low).saturating_add(1)
        };
        self.set_query(&param_key(table, "offset"), low.to_string());
        self.set_query(&param_key(table, "limit"), count.to_string());
    }

    /// Whether the request only reads (`GET` or `HEAD`).
    fn is_read(&self) -> bool {
        matches!(self.method, Method::GET | Method::HEAD)
    }

    /// Sets the response format. Every format method goes through here, so
    /// a later one replaces [`Builder::maybe_single`].
    fn set_accept(&mut self, value: HeaderValue) {
        self.headers.map.insert("Accept", value);
        self.maybe_single = false;
    }

    /// Sends the `columns` param for an array of rows, so PostgREST writes
    /// every key of every row, not only the keys of the first row.
    fn with_columns(mut self) -> Self {
        if let Some(columns) = self
            .body
            .as_ref()
            .and_then(|b| b.as_ref().ok())
            .and_then(|b| columns_of(b))
        {
            self.set_query("columns", columns);
        }
        self
    }

    /// Sets the body to `body` serialized as JSON, or keeps the error for
    /// `build`.
    pub(crate) fn json_body<T>(mut self, body: &T) -> Self
    where
        T: Serialize + ?Sized,
    {
        let body = serde_json::to_string(body).and_then(|json| {
            // Rows and parameters are a JSON object or array. PostgREST takes
            // any other body as no rows and answers with a success, so
            // without this check the write would do nothing and report no
            // error.
            match json.as_bytes().first() {
                Some(b'{' | b'[') => Ok(json),
                // A `&str` is serialized as a JSON string: almost always a
                // JSON text meant for a `_raw` method, as in 1.x.
                Some(b'"') => Err(serde::ser::Error::custom(
                    "the body is a string, not an object or an array of rows or parameters; \
                     for a JSON text, use insert_raw, upsert_raw, update_raw or rpc_raw",
                )),
                _ => Err(serde::ser::Error::custom(
                    "the body is not an object or an array of rows or parameters",
                )),
            }
        });
        self.body = Some(body.map_err(Arc::new));
        self
    }

    pub(crate) fn raw_body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(Ok(body.into()));
        self
    }

    /// Sends a function call as a read, unless a param cannot travel in the
    /// query string: then it stays a `POST`.
    fn read_rpc(&mut self) {
        let fits = match &self.body {
            Some(Ok(body)) => params_fit_query(body),
            _ => true,
        };
        if fits {
            self.method = Method::GET;
        }
    }
}

impl<Op: Operation, F: Format> Builder<Op, F> {
    /// Turns automatic retries on or off for this request, in place of the
    /// client's [`Postgrest::retry`](crate::Postgrest::retry) switch, which
    /// says which requests retry and how.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("table").select("*").retry(false);
    /// ```
    pub fn retry(mut self, enabled: bool) -> Self {
        self.core.retry = enabled;
        self
    }

    /// Sends `token`, an access token (a JWT), with this request, in
    /// `Authorization: Bearer <token>`, in place of the client's token.
    ///
    /// If `token` is not a valid header value, [`Builder::execute`] returns
    /// an error.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("table")
    ///     .select("*")
    ///     .auth("supers.ecretjw.ttoken");
    /// ```
    pub fn auth<T>(mut self, token: T) -> Self
    where
        T: AsRef<str>,
    {
        self.core.auth(token.as_ref());
        self
    }

    /// Picks the columns to return (vertical filtering), with `select`.
    ///
    /// On an insert, upsert, update or delete, `select` also asks PostgREST
    /// for the written rows, with these columns
    /// (`Prefer: return=representation`). Without it, a write returns no
    /// rows: read its result with `execute::<()>()`. On a function call
    /// ([`Postgrest::rpc`](crate::Postgrest::rpc)), it only picks the columns
    /// of the result.
    ///
    /// A later call replaces an earlier one.
    ///
    /// # Note
    ///
    /// `columns` is whitespace-sensitive, so you need to omit them unless your
    /// column name contains whitespaces.
    ///
    /// # Example
    ///
    /// Simple example:
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let rows: Vec<serde_json::Value> = client
    ///     .from("table")
    ///     .select("*")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Renaming columns:
    ///
    /// ```
    /// # use postgrest::Postgrest;
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// # let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let rows: Vec<serde_json::Value> = client
    ///     .from("users")
    ///     .select("name:very_very_long_column_name")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Casting columns:
    ///
    /// ```
    /// # use postgrest::Postgrest;
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// # let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let rows: Vec<serde_json::Value> = client
    ///     .from("users")
    ///     .select("age::text")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// SELECTing JSON fields:
    ///
    /// ```
    /// # use postgrest::Postgrest;
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// # let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let rows: Vec<serde_json::Value> = client
    ///     .from("users")
    ///     .select("id,json_data->phones->0->>number")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Embedded filters (assume there is a foreign key constraint between
    /// tables `users` and `tweets`):
    ///
    /// ```
    /// # use postgrest::Postgrest;
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// # let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let rows: Vec<serde_json::Value> = client
    ///     .from("users")
    ///     .select("*,tweets(*)")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn select<T>(mut self, columns: T) -> Self
    where
        T: Into<String>,
    {
        self.core.set_query("select", columns.into());
        self
    }

    /// Orders the result by `column`, ascending by default. Chain calls to
    /// order by more columns: the first call is the main order.
    ///
    /// `column` is one column name, without `.asc` or other modifiers, or a
    /// JSON path such as `data->age`. Put a name that has `,`, `.`, `:` or
    /// spaces in double quotes: `"\"my,column\""`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::{OrderOptions, Postgrest};
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .order("username", OrderOptions::default().descending().nulls_first())
    ///     .order("age_range", OrderOptions::default());
    /// ```
    pub fn order<T>(mut self, column: T, options: OrderOptions) -> Self
    where
        T: AsRef<str>,
    {
        self.core.append_order(None, column.as_ref(), options);
        self
    }

    /// Orders the rows of the referenced (embedded) `table`, like
    /// [`Builder::order`] for the main table.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::{OrderOptions, Postgrest};
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("countries")
    ///     .select("name, cities(name)")
    ///     .referenced_order("cities", "name", OrderOptions::default().descending());
    /// ```
    pub fn referenced_order<T, U>(mut self, table: T, column: U, options: OrderOptions) -> Self
    where
        T: AsRef<str>,
        U: AsRef<str>,
    {
        self.core
            .append_order(Some(table.as_ref()), column.as_ref(), options);
        self
    }

    fn count(mut self, method: &'static str) -> Self {
        self.core.prefer.count = Some(method);
        self
    }

    /// Retrieves the (accurate) total size of the result.
    ///
    /// The rows are still returned, unless you add [`Builder::head`]. Read
    /// the total with [`Builder::execute_with_count`] or [`Response::count`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .exact_count();
    /// ```
    pub fn exact_count(self) -> Self {
        self.count("exact")
    }

    /// Estimates the total size of the result using PostgreSQL statistics. This
    /// is faster than using `exact_count()`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .planned_count();
    /// ```
    pub fn planned_count(self) -> Self {
        self.count("planned")
    }

    /// Retrieves the total size of the result using some heuristics:
    /// `exact_count` for smaller sizes, `planned_count` for larger sizes.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .estimated_count();
    /// ```
    pub fn estimated_count(self) -> Self {
        self.count("estimated")
    }

    /// Runs the request and rolls it back (`Prefer: tx=rollback`): the
    /// response is what the request would return, with the database's
    /// constraints, triggers and row level security applied, but nothing is
    /// saved.
    ///
    /// Only this request is rolled back. The requests sent before it, for
    /// example an upsert of the rows it refers to, are saved. To try several
    /// changes and save none of them, make them in one request, such as one
    /// [`Postgrest::rpc`](crate::Postgrest::rpc) call with `dry_run()`.
    ///
    /// The server must allow it with `db-tx-end = commit-allow-override`
    /// (or `rollback-allow-override`). PostgREST's default, `commit`, ignores
    /// the preference and commits. PostgREST confirms the rollback with
    /// `tx=rollback` in the `Preference-Applied` header, so without it
    /// [`Builder::execute`] and [`Builder::execute_raw`] return
    /// [`Error::DryRunUnconfirmed`]: on a server with the default, the
    /// change was saved. [`Builder::send`] returns the response as it is,
    /// for example to read the saved rows.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde_json::json;
    ///
    /// # async fn run() -> postgrest::Result<()> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// // The row that would be inserted; nothing is saved.
    /// let rows: Vec<serde_json::Value> = client
    ///     .from("countries")
    ///     .insert(&json!({"name": "France"}))
    ///     .select("*")
    ///     .dry_run()
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn dry_run(mut self) -> Self {
        self.core.prefer.tx_rollback = true;
        self
    }

    /// Builds the PostgREST request.
    ///
    /// An escape hatch to the underlying `reqwest` request, for example to
    /// set a per-request timeout: see [`postgrest::reqwest`](crate::reqwest). Returns
    /// [`Error::Serialize`] if a typed body cannot be serialized, or is not
    /// a JSON object or array.
    ///
    /// `build` cannot call the async callback of
    /// [`Postgrest::access_token`](crate::Postgrest::access_token): with a
    /// callback, set the token with [`Builder::auth`], or `build` returns
    /// [`Error::AccessToken`]. To see the URL only, use [`Builder::url`].
    pub fn build(self) -> crate::Result<RequestBuilder> {
        if self.core.access_token.is_some() {
            return Err(Error::AccessToken(
                "build() and into_http() cannot call the async access token callback; \
                 set the token with auth(), or call url() to see the URL"
                    .into(),
            ));
        }
        let timeout = self.core.timeout;
        let request = self.build_request()?;
        Ok(match timeout {
            Some(timeout) => request.timeout(fetch_safe(timeout)),
            None => request,
        })
    }

    /// Completes the query string as it is sent: the params of a function
    /// call read move there from the body, and a `maybe_single` read that
    /// counts the rows asks for at most two.
    fn finish_query(&mut self) -> crate::Result<()> {
        if Op::IS_RPC && self.core.is_read() {
            let params = self
                .core
                .body
                .take()
                .transpose()
                .map_err(Error::Serialize)?;
            self.core
                .queries
                .extend(params_of(&params.unwrap_or_default())?);
        }
        if self.core.maybe_single
            && self.counts_rows_for_maybe_single()
            && self.core.query_mut("limit").is_none()
        {
            // Two rows are enough to tell that there is more than one. A
            // function that returns one value answers `0-0/*` anyway.
            self.core.queries.push(("limit".to_owned(), "2".to_owned()));
        }
        Ok(())
    }

    fn build_request(mut self) -> crate::Result<RequestBuilder> {
        let is_read = self.core.is_read();
        self.finish_query()?;
        let body = self
            .core
            .body
            .take()
            .transpose()
            .map_err(Error::Serialize)?
            .unwrap_or_default();
        if let Some(schema) = self.core.schema.take() {
            let key = if is_read {
                "Accept-Profile"
            } else {
                "Content-Profile"
            };
            self.core.headers.insert_user(key, &schema);
        }
        let select_rows = !Op::IS_RPC && self.core.query_mut("select").is_some();
        if let Some(prefer) = self.core.prefer.header_value(
            is_read,
            self.can_limit(),
            select_rows,
            self.op.resolution(),
        ) {
            self.core.headers.map.insert("Prefer", prefer);
        }
        if !is_read {
            self.core
                .headers
                .map
                .insert("Content-Type", HeaderValue::from_static("application/json"));
            if self.core.maybe_single && !self.counts_rows_for_maybe_single() {
                // Lets PostgREST roll back a change to more than one row.
                self.core
                    .headers
                    .map
                    .insert("Accept", HeaderValue::from_static(OBJECT_JSON));
            }
        }
        if self.core.strip_nulls {
            let stripped = match self
                .core
                .headers
                .map
                .get("Accept")
                .map(HeaderValue::as_bytes)
            {
                Some(b) if b == JSON.as_bytes() => Some(ARRAY_JSON_WITHOUT_NULLS),
                Some(b) if b == OBJECT_JSON.as_bytes() => Some(OBJECT_JSON_WITHOUT_NULLS),
                _ => None,
            };
            if let Some(accept) = stripped {
                self.core
                    .headers
                    .map
                    .insert("Accept", HeaderValue::from_static(accept));
            }
        }
        let method = if is_read && self.core.head {
            Method::HEAD
        } else {
            self.core.method
        };
        let request = self
            .core
            .client
            .request(method, self.core.url)
            .query(&self.core.queries)
            .body(body);
        Ok(self.core.headers.apply(request))
    }

    /// Executes the PostgREST request and returns the response, for a body
    /// that is not JSON or that you want to read yourself.
    ///
    /// Like [`Builder::execute`], a non-success status code is
    /// [`Error::Api`]. To get the response whatever its status, use
    /// [`Builder::send`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let csv = client
    ///     .from("users")
    ///     .select("*")
    ///     .csv()
    ///     .execute_raw()
    ///     .await?
    ///     .text()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn execute_raw(self) -> crate::Result<Response> {
        let dry_run = self.core.prefer.tx_rollback;
        let resp = self.send().await?;
        if !resp.is_success() {
            return Err(resp.into_error().await);
        }
        if dry_run {
            check_rollback(resp.headers())?;
        }
        Ok(resp)
    }

    /// Builds the PostgREST request as a plain [`http::Request`], to send
    /// with another HTTP client or without a Tokio runtime. Read the response
    /// with the [`Decoder`] that comes with it, which gives the same results
    /// and errors as [`Builder::execute`].
    ///
    /// The request has the method, URL, headers and body that
    /// [`Builder::execute`] sends. Your client must return a 4xx or 5xx
    /// response as a response, not as an error (with ureq, set
    /// `http_status_as_error(false)`), so the decoder can read PostgREST's
    /// error. Settings of the `reqwest` client of
    /// [`Postgrest::with_client`](crate::Postgrest::with_client), such as
    /// its default headers or timeout, do not apply. Your client must not
    /// follow a redirect to another origin: it would send the headers, such
    /// as the API key, there.
    ///
    /// Returns [`Error::Serialize`] if a typed body cannot be
    /// serialized or is not a JSON object or array, and [`Error::Request`] for an invalid header or
    /// URL.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::{Postgrest, http};
    ///
    /// # fn send(request: http::Request<Vec<u8>>) -> http::Response<Vec<u8>> { unimplemented!() }
    /// # fn run() -> postgrest::Result<()> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let (request, decoder) = client
    ///     .from("users")
    ///     .select("username")
    ///     .into_http()?;
    /// // Send it with any HTTP client, for example ureq.
    /// let response: http::Response<Vec<u8>> = send(request);
    /// let users: Vec<serde_json::Value> = decoder.decode(&response)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn into_http(self) -> crate::Result<(http::Request<Vec<u8>>, Decoder)> {
        let decoder = self.decoder();
        let request = self.build()?.build().map_err(Error::request)?;
        let request = http::Request::try_from(request).map_err(Error::request)?;
        let request = request.map(|body| body.as_bytes().unwrap_or_default().to_vec());
        Ok((request, decoder))
    }

    /// The URL that the request is sent to, with its query string, for
    /// example to log or debug a query.
    ///
    /// Unlike [`Builder::build`] and [`Builder::into_http`], `url` works
    /// with an access token callback, which it does not call: the token
    /// goes in a header, not in the URL. Headers and a write body do not
    /// matter here. Returns [`Error::Serialize`] if the params of a function
    /// call read with [`Builder::get`] cannot be serialized, and
    /// [`Error::Request`] if the base URL of the client does not parse.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # fn run() -> postgrest::Result<()> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let url = client
    ///     .from("users")
    ///     .select("username")
    ///     .eq("status", "ONLINE")
    ///     .url()?;
    /// assert_eq!(
    ///     url.to_string(),
    ///     "https://your.postgrest.endpoint/users?select=username&status=eq.ONLINE"
    /// );
    /// # Ok(())
    /// # }
    /// ```
    pub fn url(&self) -> crate::Result<http::Uri> {
        let mut builder = self.clone();
        builder.finish_query()?;
        // Only the URL and the query string: no header or body can fail.
        let request = builder
            .core
            .client
            .request(Method::GET, builder.core.url)
            .query(&builder.core.queries)
            .build()
            .map_err(Error::request)?;
        let request = http::Request::try_from(request).map_err(Error::request)?;
        Ok(request.uri().clone())
    }

    /// How to read the response to this request.
    fn decoder(&self) -> Decoder {
        let mut decoder = Decoder::new(self.core.maybe_single, self.counts_rows_for_maybe_single());
        if self.core.prefer.tx_rollback {
            decoder = decoder.dry_run();
        }
        // A function call with `head()` may have fallen back to a `POST`,
        // which returns its rows: they are not read.
        if self.core.head && Op::IS_RPC {
            decoder.without_rows()
        } else {
            decoder
        }
    }

    /// Whether `maybe_single` counts the rows on the client, as the
    /// maybe_single_row spec says for a read and for any function call. For
    /// a table write, PostgREST counts them and rolls back more than one.
    fn counts_rows_for_maybe_single(&self) -> bool {
        self.core.is_read() || Op::IS_RPC
    }

    /// Whether `max_affected` applies: an update, a delete or a `POST` RPC.
    fn can_limit(&self) -> bool {
        matches!(self.core.method, Method::PATCH | Method::DELETE)
            || (Op::IS_RPC && !self.core.is_read())
    }

    /// Sends the PostgREST request and returns the response as it is: a
    /// non-success status code is not an error. Use [`Builder::execute`]
    /// or [`Builder::execute_raw`] to get PostgREST errors as
    /// [`Error::Api`].
    pub async fn send(mut self) -> crate::Result<Response> {
        let deadline = self.core.timeout.map(fetch_safe).and_then(Deadline::after);
        let Some(access_token) = self.core.access_token.take() else {
            return self.send_once(deadline).await;
        };
        let mut renewal = self.clone();
        let token = access_token.get().await?;
        self.core.with_token(&token);
        let resp = self.send_once(deadline).await?;
        if !rejects_the_token(&resp) {
            return Ok(resp);
        }
        // Reads the body, so the connection can serve the next request.
        let _ = resp.bytes().await;
        // The server rejected the token: ask for a new one and send the
        // request once more. The second answer is the result, whatever it
        // is, so the renewal cannot loop.
        let token = access_token.get().await?;
        renewal.core.with_token(&token);
        renewal.send_once(deadline).await
    }

    /// Sends the request by `deadline`, with the automatic retries of a
    /// `GET` or `HEAD`.
    async fn send_once(self, deadline: Option<Deadline>) -> crate::Result<Response> {
        let retry = self.core.retry;
        let (client, request) = self.build_request()?.build_split();
        let mut request = request.map_err(Error::request)?;
        if retry && retry::may_retry(request.method()) {
            return retry::send(&client, request, deadline).await;
        }
        *request.timeout_mut() = deadline.map(Deadline::remaining);
        let resp = client.execute(request).await;
        resp.map(Response::new).map_err(Error::request)
    }
}

impl<Op: Operation> Builder<Op, Json> {
    /// Retrieves only one row from the result.
    ///
    /// On an insert, upsert, update or delete, add [`Builder::select`] to get
    /// the row: without it, PostgREST returns no body.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .single();
    /// ```
    pub fn single(mut self) -> Self {
        self.core.set_accept(HeaderValue::from_static(OBJECT_JSON));
        self
    }

    /// Retrieves at most one row: like [`Builder::single`], but with no row
    /// [`Builder::execute`] returns JSON `null` instead of an error. Read it
    /// as an `Option`.
    ///
    /// More than one row is still [`Error::Api`] (`406`,
    /// `PGRST116`).
    ///
    /// A read, and any function call, keeps the usual `Accept`, sends
    /// `limit=2` unless you set a limit, and counts its rows from the
    /// `Content-Range` header, as the maybe_single_row spec says. A function
    /// that returns one array is one row: that array, except that an array
    /// of one element reads as the element, since it cannot be told apart
    /// from a set of one row. A `HEAD` request with more than one row is the
    /// error too. A function call is counted on the client, so a change it
    /// makes is not rolled back. [`Builder::execute_raw`] and
    /// [`Builder::send`] return the response as it is.
    /// An insert, update or delete asks PostgREST for one object, as
    /// [`Builder::single`] does, so PostgREST rolls back a change to more
    /// than one row. Add [`Builder::select`] to get the row: without it, the
    /// result is `None` whether or not a row changed.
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
    /// # async fn run() -> postgrest::Result<()> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let user: Option<User> = client
    ///     .from("users")
    ///     .select("username")
    ///     .eq("username", "supabot")
    ///     .maybe_single()
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn maybe_single(mut self) -> Self {
        self.core.set_accept(HeaderValue::from_static(JSON));
        self.core.maybe_single = true;
        self
    }

    /// Leaves out the fields whose value is `null` from the JSON objects of
    /// the response (`Accept: application/vnd.pgrst.array+json;nulls=stripped`,
    /// or the `object` form with [`Builder::single`]). Needs PostgREST 11.2.
    ///
    /// It applies to JSON results only: with [`Builder::geojson`] or
    /// [`Builder::explain`] it does nothing.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("users").select("username,bio").strip_nulls();
    /// ```
    pub fn strip_nulls(mut self) -> Self {
        self.core.strip_nulls = true;
        self
    }

    /// Asks PostgREST to return the response as CSV (`Accept: text/csv`).
    ///
    /// An embed, such as `merchant:merchants(name)`, is one CSV cell of JSON
    /// (`{"name" : "GitHub"}`). To get its columns as CSV columns, spread it
    /// with `...`, as in `...merchants(merchant:name)` (PostgREST 11 or
    /// later). When a row has several related rows, as with
    /// `...messages(message)` on `users`, each spread column is one cell
    /// with a JSON array of their values; older PostgREST versions reject
    /// that spread.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .csv();
    /// ```
    pub fn csv(mut self) -> Builder<Op, Csv> {
        self.core.set_accept(HeaderValue::from_static("text/csv"));
        Builder::new(self.core, self.op)
    }

    /// Asks PostgREST to return the response as GeoJSON
    /// (`Accept: application/geo+json`).
    ///
    /// # Note
    ///
    /// The table or view must have a PostGIS `geometry` or `geography`
    /// column.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("shops")
    ///     .select("*")
    ///     .geojson();
    /// ```
    pub fn geojson(mut self) -> Self {
        self.core
            .set_accept(HeaderValue::from_static("application/geo+json"));
        self
    }

    /// Asks PostgREST for the execution plan of the request in JSON format,
    /// instead of its result. Same as
    /// `explain_with_options(ExplainOptions::default())`.
    ///
    /// # Note
    ///
    /// The server must have `db-plan-enabled` set to `true`. Without it,
    /// PostgREST answers `406` with the code `PGRST107` and the message
    /// "None of these media types are available:
    /// application/vnd.pgrst.plan+json; ...".
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .explain();
    /// ```
    pub fn explain(self) -> Self {
        self.explain_with_options(ExplainOptions::default())
    }

    /// Asks PostgREST for the execution plan of the request, with `EXPLAIN`
    /// options. See [`ExplainOptions`].
    ///
    /// # Note
    ///
    /// The server must have `db-plan-enabled` set to `true`. Without it,
    /// PostgREST answers `406` with the code `PGRST107` and the message
    /// "None of these media types are available:
    /// application/vnd.pgrst.plan+json; ...".
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::{ExplainOptions, PlanFormat, Postgrest};
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .explain_with_options(
    ///         ExplainOptions::default()
    ///             .format(PlanFormat::Text)
    ///             .analyze(true)
    ///             .verbose(true),
    ///     );
    /// ```
    pub fn explain_with_options(mut self, options: ExplainOptions) -> Self {
        let value = HeaderValue::from_str(&options.to_accept_header())
            .expect("explain Accept header is always valid ASCII");
        self.core.set_accept(value);
        self
    }

    /// Executes the PostgREST request and deserializes the JSON response body
    /// into `T`.
    ///
    /// Use `Vec<T>` for rows, `T` with [`Builder::single`], and `()` or
    /// [`serde::de::IgnoredAny`] to ignore the body. An empty body has no
    /// rows: a `Vec<T>` is empty, an `Option<T>` is `None`, and any other
    /// type reads it as JSON `null`. An insert, upsert,
    /// update or delete has one unless you add [`Builder::select`].
    ///
    /// A typed body (from [`QueryBuilder::insert`], [`QueryBuilder::update`],
    /// [`QueryBuilder::upsert`] or [`Postgrest::rpc`](crate::Postgrest::rpc)) that
    /// cannot be serialized, or is not a JSON object or array, is
    /// [`Error::Serialize`], and nothing is sent. A non-success status
    /// code (4xx or 5xx) is an error: [`Error::Api`] with PostgREST's
    /// `code`, `message`, `details` and `hint` (see [`Error::api`]). For a body that is not JSON,
    /// such as [`Builder::csv`], use [`Builder::execute_raw`].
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
    /// # async fn run() -> postgrest::Result<()> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let users: Vec<User> = client
    ///     .from("users")
    ///     .select("username")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn execute<T>(self) -> crate::Result<T>
    where
        T: DeserializeOwned,
    {
        Ok(self.execute_with_count().await?.0)
    }

    /// Like [`Builder::execute`], and also returns the total number of rows
    /// of [`Builder::exact_count`], [`Builder::planned_count`] or
    /// [`Builder::estimated_count`] (see [`Response::count`]).
    ///
    /// The total is `None` without a count, and for a
    /// [`Builder::maybe_single`] write that matched no row.
    ///
    /// With a [`Builder::range`] past the end, an exact count makes
    /// PostgREST reject the request (`416`, `PGRST103`) instead of returning
    /// no rows: see "A range past the end" on [`Builder::range`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> postgrest::Result<()> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let (page, total): (Vec<serde_json::Value>, _) = client
    ///     .from("users")
    ///     .select("*")
    ///     .range(0, 9)
    ///     .exact_count()
    ///     .execute_with_count()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn execute_with_count<T>(self) -> crate::Result<(T, Option<u64>)>
    where
        T: DeserializeOwned,
    {
        let decoder = self.decoder();
        self.send().await?.decode(decoder).await
    }
}

impl<Op: Paginated, F: Format> Builder<Op, F> {
    /// Limits the result to `count` rows, with the `limit` query parameter.
    /// A later call replaces an earlier one.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .limit(20);
    /// ```
    pub fn limit(mut self, count: u64) -> Self {
        self.core.set_query("limit", count.to_string());
        self
    }

    /// Limits the rows of the referenced (embedded) `table` to `count`, like
    /// [`Builder::limit`] for the main table.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("countries")
    ///     .select("name, cities(name)")
    ///     .referenced_limit("cities", 1);
    /// ```
    pub fn referenced_limit<T>(mut self, table: T, count: u64) -> Self
    where
        T: AsRef<str>,
    {
        self.core
            .set_query(&param_key(Some(table.as_ref()), "limit"), count.to_string());
        self
    }

    /// Limits the result to the rows from `low` to `high`, inclusive and
    /// counted from 0, with the `offset` and `limit` query parameters.
    ///
    /// If `high` is below `low`, this sends `limit=0` and PostgREST rejects
    /// the request (`416`, `PGRST103`).
    ///
    /// # A range past the end
    ///
    /// A range that starts after the last row returns no rows. But with
    /// [`Builder::exact_count`], PostgREST knows the last row and rejects
    /// the range instead: [`Builder::execute`] returns [`Error::Api`] with
    /// status `416`, and the code [`codes::RANGE_NOT_SATISFIABLE`]
    /// (`PGRST103`) when the response has a body. A [`Builder::head`]
    /// response has none, so check the status. For pagination with an exact
    /// count, read that error as an empty page, as in the second example.
    ///
    /// [`Builder::planned_count`] and [`Builder::estimated_count`] compare
    /// the range with an estimate of the total, so their `416` can come
    /// before the real end, and does not mean that no rows are left.
    ///
    /// [`codes::RANGE_NOT_SATISFIABLE`]: crate::codes::RANGE_NOT_SATISFIABLE
    ///
    /// # Examples
    ///
    /// This retrieves the 2nd to 5th entries in the result:
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .select("*")
    ///     .range(1, 4);
    /// ```
    ///
    /// This retrieves page `page` of 10 rows, and the total:
    /// ```
    /// use postgrest::{Postgrest, http::StatusCode};
    ///
    /// # async fn run(page: u64) -> postgrest::Result<()> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let result = client
    ///     .from("users")
    ///     .select("*")
    ///     .range(page * 10, page * 10 + 9)
    ///     .exact_count()
    ///     .execute_with_count::<Vec<serde_json::Value>>()
    ///     .await;
    /// let past_the_end = |error: &postgrest::Error| {
    ///     error.api().map(|e| e.status) == Some(StatusCode::RANGE_NOT_SATISFIABLE)
    /// };
    /// let (rows, total) = match result {
    ///     Err(error) if past_the_end(&error) => (Vec::new(), None),
    ///     result => result?,
    /// };
    /// # Ok(())
    /// # }
    /// ```
    pub fn range(mut self, low: u64, high: u64) -> Self {
        self.core.set_range(None, low, high);
        self
    }

    /// Limits the rows of the referenced (embedded) `table` to the rows from
    /// `low` to `high`, like [`Builder::range`] for the main table.
    ///
    /// If `high` is below `low`, each embedded list is empty: PostgREST
    /// does not reject the request as it does for the main table.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("countries")
    ///     .select("name, cities(name)")
    ///     .referenced_range("cities", 0, 9);
    /// ```
    pub fn referenced_range<T>(mut self, table: T, low: u64, high: u64) -> Self
    where
        T: AsRef<str>,
    {
        self.core.set_range(Some(table.as_ref()), low, high);
        self
    }
}

impl<Op: Write, F: Format> Builder<Op, F> {
    /// Sets what an insert, upsert, update or delete returns, in place of
    /// what [`Builder::select`] asks for. Without either, PostgREST's default
    /// applies: no body.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::{Postgrest, Returning};
    /// use serde_json::json;
    ///
    /// # async fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let resp = client
    ///     .from("users")
    ///     .insert(&json!({ "username": "soedirgo" }))
    ///     .returning(Returning::HeadersOnly)
    ///     .execute_raw()
    ///     .await?;
    /// let location = resp.header("location");
    /// # Ok(())
    /// # }
    /// ```
    pub fn returning(mut self, returning: Returning) -> Self {
        self.core.prefer.return_ = Some(returning.prefer());
        self
    }
}

impl<Op: NewRows, F: Format> Builder<Op, F> {
    /// With `false`, the columns that a row of an insert or upsert leaves
    /// out get their default value instead of `NULL`
    /// (`Prefer: missing=default`). `true`, the default, sends `NULL`.
    ///
    /// PostgREST 11 or later.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde_json::json;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// // The second user gets the default status.
    /// let query = client
    ///     .from("users")
    ///     .insert(&json!([
    ///         { "username": "soedirgo", "status": "OFFLINE" },
    ///         { "username": "jose" },
    ///     ]))
    ///     .default_to_null(false);
    /// ```
    pub fn default_to_null(mut self, default_to_null: bool) -> Self {
        self.core.prefer.missing = (!default_to_null).then_some("default");
        self
    }
}

impl<Op: MaxAffected, F: Format> Builder<Op, F> {
    /// Makes an update, delete or `POST` RPC fail, and change nothing, if it would
    /// change more than `count` rows (`Prefer: handling=strict,
    /// max-affected=count`). The error is [`Error::Api`] with code
    /// `PGRST124`. A function call sent as `GET` (see [`Builder::get`]) does
    /// not send it. PostgREST 13 or later;
    /// earlier versions ignore it.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .delete()
    ///     .eq("username", "supabot")
    ///     .max_affected(1);
    /// ```
    pub fn max_affected(mut self, count: u64) -> Self {
        self.core.prefer.max_affected = Some(count);
        self
    }
}

impl<F: Format> Builder<Select, F> {
    /// Sends a read as a `HEAD` request: the response has the headers of
    /// the read, such as the count of [`Builder::exact_count`], but no rows.
    /// For a function call, see [`head`](Builder::<Rpc>::head) there.
    ///
    /// The empty body has no rows: a `Vec<T>` is empty, an `Option<T>` is
    /// `None`, and `()` ignores it.
    ///
    /// An error response has no body either, so its [`Error::Api`]
    /// has the status but no PostgREST code or message.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> postgrest::Result<()> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let ((), total) = client
    ///     .from("users")
    ///     .select("*")
    ///     .exact_count()
    ///     .head()
    ///     .execute_with_count()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn head(mut self) -> Self {
        self.core.head = true;
        self
    }
}

impl<F: Format> Builder<Rpc, F> {
    /// Calls the function of [`Postgrest::rpc`](crate::Postgrest::rpc) with
    /// `GET` instead of `POST`, for a read-only call: the params go in the
    /// query string, so the response can be cached or served by a read
    /// replica. Filters, [`head`](Builder::<RpcGet>::head) and the counts
    /// apply to its result as to a table read.
    ///
    /// The call stays the same `POST` as without `get()` when a param cannot
    /// travel in the query string: a `null`, array or object value; a name
    /// that PostgREST reads as an option (`select`, `columns`, `on_conflict`,
    /// `order`, `limit`, `offset`, `and`, `or`) or that has a `.`; or a value
    /// that starts like a filter, such as `eq.x` or `not.x`. See the
    /// [rpc spec](https://github.com/supabase/sdk/blob/main/packages/capability-matrix/specs/database/query/rpc.md).
    ///
    /// The params must be a JSON object: executing a `GET` RPC whose params
    /// are not an object returns
    /// [`Error::Serialize`](crate::Error::Serialize).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde_json::json;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .rpc("get_status", &json!({ "name_param": "supabot" }))
    ///     .get();
    /// ```
    pub fn get(mut self) -> Builder<RpcGet, F> {
        self.core.read_rpc();
        Builder::new(self.core, RpcGet)
    }

    /// Calls the function as with [`get`](Self::get), as a `HEAD` request:
    /// the response has the headers of the call, such as the count of
    /// [`Builder::exact_count`], but no rows. When a param cannot travel in
    /// the query string, the call stays a `POST`, and [`Builder::execute`]
    /// does not read the rows it returns.
    ///
    /// The empty body reads as JSON `null`, so execute it as `()`.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde_json::json;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .rpc("users_with_status", &json!({ "statuses": "{ONLINE}" }))
    ///     .head()
    ///     .exact_count();
    /// ```
    pub fn head(self) -> Builder<RpcGet, F> {
        self.get().head()
    }
}

impl<F: Format> Builder<RpcGet, F> {
    /// Sends the call as a `HEAD` request: see
    /// [`head`](Builder::<Rpc>::head) on a function call.
    pub fn head(mut self) -> Self {
        self.core.head = true;
        self
    }
}

impl<F: Format> Builder<Upsert, F> {
    /// Resolve upsert conflicts on unique columns other than the primary key.
    ///
    /// A later call replaces an earlier one.
    ///
    /// # Note
    ///
    /// This informs PostgREST to resolve upsert conflicts through an
    /// alternative, unique index other than the primary key of the table.
    /// See the related
    /// [PostgREST documentation](https://postgrest.org/en/stable/api.html?highlight=upsert#on-conflict).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// // Suppose `users` are keyed an SERIAL primary key,
    /// // but have a unique index on `username`.
    /// let query = client
    ///     .from("users")
    ///     .upsert_raw(r#"[{ "username": "soedirgo", "status": "online" },
    ///                     { "username": "jose", "status": "offline" }]"#)
    ///     .on_conflict("username");
    /// ```
    pub fn on_conflict<T>(mut self, columns: T) -> Self
    where
        T: Into<String>,
    {
        self.core.set_query("on_conflict", columns.into());
        self
    }

    /// Makes an upsert skip the rows that conflict with an existing row,
    /// instead of updating it (`Prefer: resolution=ignore-duplicates`).
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde_json::json;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .upsert(&json!([{ "username": "soedirgo", "status": "ONLINE" }]))
    ///     .ignore_duplicates();
    /// ```
    pub fn ignore_duplicates(mut self) -> Self {
        self.op.ignore_duplicates = true;
        self
    }
}

impl QueryBuilder {
    pub(crate) fn new(core: Core) -> Self {
        QueryBuilder { core }
    }

    /// Reads rows, with the `columns` to return, such as `"*"`. See
    /// [`Builder::select`] for the syntax.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// # async fn run() -> postgrest::Result<()> {
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let rows: Vec<serde_json::Value> = client
    ///     .from("users")
    ///     .select("username, status")
    ///     .eq("status", "ONLINE")
    ///     .execute()
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn select<T>(self, columns: T) -> Builder<Select>
    where
        T: Into<String>,
    {
        Builder::new(self.core, Select).select(columns)
    }

    /// Turns automatic retries on or off for this request, as
    /// [`Builder::retry`] does.
    pub fn retry(mut self, enabled: bool) -> Self {
        self.core.retry = enabled;
        self
    }

    /// Sends `token` with this request, in place of the client's token, as
    /// [`Builder::auth`] does.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("table")
    ///     .select("*")
    ///     .auth("supers.ecretjw.ttoken");
    /// ```
    pub fn auth<T>(mut self, token: T) -> Self
    where
        T: AsRef<str>,
    {
        self.core.auth(token.as_ref());
        self
    }

    /// Performs an INSERT of a serializable `body` into the table: one row,
    /// or a slice or `Vec` of rows.
    ///
    /// It returns no rows. To get the written rows, add [`Builder::select`].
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
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client.from("users").insert(&[
    ///     User { username: "soedirgo", status: "online" },
    ///     User { username: "jose", status: "offline" },
    /// ]);
    /// ```
    pub fn insert<T>(self, body: &T) -> Builder<Insert>
    where
        T: Serialize + ?Sized,
    {
        let core = self.core.with_method(Method::POST).json_body(body);
        Builder::new(core.with_columns(), Insert)
    }

    /// Performs an INSERT of the `body`, a JSON string, into the table.
    ///
    /// It returns no rows. To get the written rows, add [`Builder::select`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .insert_raw(r#"[{ "username": "soedirgo", "status": "online" },
    ///                     { "username": "jose", "status": "offline" }]"#);
    /// ```
    pub fn insert_raw<T>(self, body: T) -> Builder<Insert>
    where
        T: Into<String>,
    {
        let core = self.core.with_method(Method::POST).raw_body(body);
        Builder::new(core.with_columns(), Insert)
    }

    /// Performs an upsert of a serializable `body` into the table: the rows
    /// that conflict with an existing row update it. See [`QueryBuilder::insert`].
    ///
    /// A conflicting row is updated. To keep the existing row instead, add
    /// [`Builder::ignore_duplicates`].
    ///
    /// For an array of rows, every column that any row has is written, as
    /// with [`QueryBuilder::insert`]: a row that leaves out a column that another
    /// row has sets it to `NULL` (or its default, with
    /// [`Builder::default_to_null`]), also in an existing row it updates.
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde_json::json;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .upsert(&json!([{ "username": "soedirgo", "status": "online" }]));
    /// ```
    pub fn upsert<T>(self, body: &T) -> Builder<Upsert>
    where
        T: Serialize + ?Sized,
    {
        let core = self.core.with_method(Method::POST).json_body(body);
        Builder::new(core.with_columns(), Upsert::default())
    }

    /// Performs an upsert of the `body`, a JSON string, into the table. See
    /// [`QueryBuilder::upsert`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .upsert_raw(r#"[{ "username": "soedirgo", "status": "online" },
    ///                     { "username": "jose", "status": "offline" }]"#);
    /// ```
    pub fn upsert_raw<T>(self, body: T) -> Builder<Upsert>
    where
        T: Into<String>,
    {
        let core = self.core.with_method(Method::POST).raw_body(body);
        Builder::new(core.with_columns(), Upsert::default())
    }

    /// Performs an UPDATE using a serializable `body` on the table.
    ///
    /// It returns no rows. To get the written rows, add [`Builder::select`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    /// use serde_json::json;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .update(&json!({ "status": "offline" }))
    ///     .eq("username", "soedirgo");
    /// ```
    pub fn update<T>(self, body: &T) -> Builder<Update>
    where
        T: Serialize + ?Sized,
    {
        let core = self.core.with_method(Method::PATCH).json_body(body);
        Builder::new(core, Update)
    }

    /// Performs an UPDATE using the `body`, a JSON string, on the table.
    ///
    /// It returns no rows. To get the written rows, add [`Builder::select`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .update_raw(r#"{ "status": "offline" }"#)
    ///     .eq("username", "soedirgo");
    /// ```
    pub fn update_raw<T>(self, body: T) -> Builder<Update>
    where
        T: Into<String>,
    {
        let core = self.core.with_method(Method::PATCH).raw_body(body);
        Builder::new(core, Update)
    }

    /// Performs a DELETE on the table.
    ///
    /// It returns no rows. To get the written rows, add [`Builder::select`].
    ///
    /// # Example
    ///
    /// ```
    /// use postgrest::Postgrest;
    ///
    /// let client = Postgrest::new("https://your.postgrest.endpoint");
    /// let query = client
    ///     .from("users")
    ///     .delete()
    ///     .eq("username", "soedirgo");
    /// ```
    pub fn delete(self) -> Builder<Delete> {
        Builder::new(self.core.with_method(Method::DELETE), Delete)
    }
}

/// `timeout`, clamped on wasm32: `fetch` takes the timeout in `i32`
/// milliseconds, and reqwest panics on a longer one, so about 24.8 days is
/// as long as it waits.
fn fetch_safe(timeout: Duration) -> Duration {
    #[cfg(target_arch = "wasm32")]
    let timeout = timeout.min(Duration::from_millis(i32::MAX as u64));
    timeout
}

/// Whether `resp` rejects the access token: a `401` whose `WWW-Authenticate`
/// has `error="invalid_token"` (RFC 6750, section 3.1), which PostgREST
/// sends for an invalid or expired JWT. Another `401`, such as one a function
/// raises with `PT401`, does not ask for a new token: sending the request
/// again would run the function again.
fn rejects_the_token(resp: &Response) -> bool {
    resp.status() == http::StatusCode::UNAUTHORIZED
        && resp
            .header(http::header::WWW_AUTHENTICATE.as_str())
            .is_some_and(|value| value.contains(r#"error="invalid_token""#))
}

/// The query params of a `GET` RPC: each param of the JSON object `body`
/// as text. [`params_fit_query`] has kept out the params that cannot travel
/// this way.
fn params_of(body: &str) -> crate::Result<Vec<(String, String)>> {
    if body.is_empty() {
        return Ok(Vec::new());
    }
    let params = rpc_params(body).map_err(|error| Error::Serialize(Arc::new(error)))?;
    Ok(params
        .into_iter()
        .map(|(name, value)| match value {
            Value::String(text) => (name, text),
            other => (name, other.to_string()),
        })
        .collect())
}

/// Whether every param of the JSON object `body` can travel as a query
/// param, as the rpc spec defines it. A body that is not a JSON object
/// fits, so that `build` reports its error.
fn params_fit_query(body: &str) -> bool {
    rpc_params(body).map_or(true, |params| {
        params
            .iter()
            .all(|(name, value)| param_fits_query(name, value))
    })
}

/// The params of a function call: its JSON body as an object.
fn rpc_params(body: &str) -> serde_json::Result<Map<String, Value>> {
    serde_json::from_str(body)
}

/// The names that PostgREST reads as options of the request.
const RESERVED_PARAMS: [&str; 8] = [
    "select",
    "columns",
    "on_conflict",
    "order",
    "limit",
    "offset",
    "and",
    "or",
];

fn param_fits_query(name: &str, value: &Value) -> bool {
    if RESERVED_PARAMS.contains(&name) || name.contains('.') {
        return false;
    }
    match value {
        Value::Null | Value::Array(_) | Value::Object(_) => false,
        Value::String(text) => !starts_like_a_filter(text),
        Value::Bool(_) | Value::Number(_) => true,
    }
}

/// The operators that PostgREST reads at the start of a query param value.
const FILTER_OPERATORS: [&str; 25] = [
    "eq",
    "neq",
    "gt",
    "gte",
    "lt",
    "lte",
    "like",
    "ilike",
    "match",
    "imatch",
    "cs",
    "cd",
    "ov",
    "sl",
    "sr",
    "nxl",
    "nxr",
    "adj",
    "in",
    "is",
    "isdistinct",
    "fts",
    "plfts",
    "phfts",
    "wfts",
];

/// Whether PostgREST would read `value` as a filter: `not.`, or an operator
/// with an optional `(modifier)`, then a `.`.
fn starts_like_a_filter(value: &str) -> bool {
    let Some((head, _)) = value.split_once('.') else {
        return false;
    };
    let operator = match head.split_once('(') {
        Some((operator, modifier)) if modifier.ends_with(')') => operator,
        Some(_) => return false,
        None => head,
    };
    head == "not" || FILTER_OPERATORS.contains(&operator)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE_URL: &str = "http://localhost:3000";

    #[test]
    fn only_accept_json() {
        let builder = table_builder();
        assert_eq!(
            builder.core.headers.map.get("Accept").unwrap(),
            HeaderValue::from_static("application/json")
        );
    }

    #[test]
    fn auth_with_token() {
        let builder = table_builder().auth("$Up3rS3crET");
        assert_eq!(
            builder.core.headers.map.get("Authorization").unwrap(),
            HeaderValue::from_static("Bearer $Up3rS3crET")
        );
    }

    #[test]
    fn invalid_auth_token_is_a_build_error() {
        let result = table_builder()
            .auth("s3cr3t\ntoken")
            .build()
            .unwrap()
            .build();
        let error = result.unwrap_err();
        assert!(error.is_builder());
        // The error must not echo the secret token.
        assert!(!format!("{error} {error:?}").contains("s3cr3t"));
    }

    #[test]
    fn debug_does_not_print_invalid_header_value() {
        let builder = table_builder().auth("s3cr3t\ntoken");
        assert!(!format!("{builder:?}").contains("s3cr3t"));
    }

    #[test]
    fn later_valid_value_replaces_invalid_header() {
        let request = table_builder()
            .auth("bad\ntoken")
            .auth("good")
            .build()
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(request.headers()["Authorization"], "Bearer good");
    }

    #[test]
    fn fixing_one_invalid_header_keeps_the_other_error() {
        let mut headers = Headers::default();
        headers.insert_user("a", "bad\n");
        headers.insert_user("b", "bad\n");
        headers.insert_user("A", "good");
        let request = headers.apply(Client::new().get(BASE_URL)).build();
        assert!(request.unwrap_err().is_builder());
    }

    #[test]
    fn invalid_schema_is_a_build_error() {
        let builder = crate::Postgrest::new(BASE_URL)
            .schema("bad\nschema")
            .from("table")
            .select("*");
        assert!(builder.build().unwrap().build().unwrap_err().is_builder());
    }

    /// The headers of the request that `builder` builds.
    fn sent_headers<Op: Operation, F: Format>(builder: Builder<Op, F>) -> HeaderMap {
        builder.build().unwrap().build().unwrap().headers().clone()
    }

    #[test]
    fn insert_header_and_auth_values_are_sensitive() {
        let headers = sent_headers(
            crate::Postgrest::new(BASE_URL)
                .insert_header("apikey", "key")
                .from("table")
                .select("*")
                .auth("token"),
        );
        assert!(headers["apikey"].is_sensitive());
        assert!(headers["authorization"].is_sensitive());
    }

    #[test]
    fn schema_header_is_not_sensitive() {
        let headers = sent_headers(
            crate::Postgrest::new(BASE_URL)
                .schema("private")
                .from("table")
                .select("*"),
        );
        assert!(!headers["accept-profile"].is_sensitive());
    }

    #[test]
    fn in_leaves_plain_values_unquoted() {
        let builder = table_builder().in_("name", ["China", "France"]);
        assert_eq!(query_values(&builder, "name"), ["in.(China,France)"]);
    }

    #[test]
    fn in_quotes_values_with_reserved_characters() {
        let cases = [
            ("a,b", r#""a,b""#),
            ("carrot (big)", r#""carrot (big)""#),
            ("a)", r#""a)""#),
            ("a b", r#""a b""#),
            ("tab\tvalue", "\"tab\tvalue\""),
            (r#"say "hi""#, r#""say \"hi\"""#),
            (r"back\slash", r#""back\\slash""#),
            ("", r#""""#),
        ];
        for (value, quoted) in cases {
            let builder = table_builder().in_("name", [value, "x"]);
            assert_eq!(
                query_values(&builder, "name"),
                [format!("in.({quoted},x)")],
                "value {value:?}"
            );
        }
    }

    #[test]
    fn not_in_quotes_values_as_in_does() {
        let builder = table_builder().not_in("name", ["China", "a,b"]);
        assert_eq!(query_values(&builder, "name"), [r#"not.in.(China,"a,b")"#]);
    }

    #[test]
    fn pattern_quantifiers_send_an_array_of_patterns() {
        let builder = table_builder()
            .like_all("a", ["%x%", "y*"])
            .like_any("b", ["x"])
            .ilike_all("c", ["x", "y"])
            .ilike_any("d", ["%X"]);
        assert_eq!(query_values(&builder, "a"), ["like(all).{*x*,y*}"]);
        assert_eq!(query_values(&builder, "b"), ["like(any).{x}"]);
        assert_eq!(query_values(&builder, "c"), ["ilike(all).{x,y}"]);
        assert_eq!(query_values(&builder, "d"), ["ilike(any).{*X}"]);
    }

    /// The patterns go in a PostgreSQL array literal, where `{`, `}` and
    /// an unquoted `NULL` have a meaning too.
    #[test]
    fn pattern_quantifiers_quote_array_elements() {
        let cases = [
            ("a,b", r#""a,b""#),
            ("{x}", r#""{x}""#),
            ("a b", r#""a b""#),
            (r#"say "hi""#, r#""say \"hi\"""#),
            (r"back\slash", r#""back\\slash""#),
            ("", r#""""#),
            ("NULL", r#""NULL""#),
            ("null", r#""null""#),
            ("(s)", r#""(s)""#),
        ];
        for (pattern, quoted) in cases {
            let builder = table_builder().like_any("name", [pattern, "x"]);
            assert_eq!(
                query_values(&builder, "name"),
                [format!("like(any).{{{quoted},x}}")],
                "pattern {pattern:?}"
            );
        }
    }

    #[test]
    fn regex_and_is_distinct_send_their_operators() {
        let builder = table_builder()
            .regex("a", "^x.*$")
            .regex_icase("b", "^X")
            .is_distinct("c", "ONLINE");
        assert_eq!(query_values(&builder, "a"), ["match.^x.*$"]);
        assert_eq!(query_values(&builder, "b"), ["imatch.^X"]);
        assert_eq!(query_values(&builder, "c"), ["isdistinct.ONLINE"]);
    }

    #[test]
    fn referenced_or_filters_the_embedded_table() {
        let builder = table_builder()
            .referenced_or("cities", "id.eq.1,id.eq.2")
            .referenced_or("", "id.eq.3");
        assert_eq!(query_values(&builder, "cities.or"), ["(id.eq.1,id.eq.2)"]);
        assert_eq!(query_values(&builder, "or"), ["(id.eq.3)"]);
    }

    #[test]
    fn select_assert_query() {
        let builder = table_builder().select("some_table");
        assert_eq!(builder.core.method, Method::GET);
        assert!(
            builder
                .core
                .queries
                .contains(&("select".to_string(), "some_table".to_string()))
        );
    }

    #[test]
    fn order_defaults_to_ascending() {
        let builder = table_builder().order("id", OrderOptions::default());
        assert_eq!(query_values(&builder, "order"), ["id.asc"]);
    }

    #[test]
    fn order_options_set_direction_and_nulls() {
        let cases = [
            (OrderOptions::default().descending(), "name.desc"),
            (OrderOptions::default().nulls_first(), "name.asc.nullsfirst"),
            (
                OrderOptions::default().descending().nulls_last(),
                "name.desc.nullslast",
            ),
            (OrderOptions::default().descending().ascending(), "name.asc"),
        ];
        for (options, term) in cases {
            let builder = table_builder().order("name", options);
            assert_eq!(query_values(&builder, "order"), [term]);
        }
    }

    fn query_values<'a, Op, F>(builder: &'a Builder<Op, F>, key: &str) -> Vec<&'a str> {
        builder
            .core
            .queries
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    #[test]
    fn chained_order_merges_into_one_param() {
        let builder = table_builder()
            .order("name", OrderOptions::default())
            .order("age", OrderOptions::default().descending().nulls_first());
        assert_eq!(
            query_values(&builder, "order"),
            ["name.asc,age.desc.nullsfirst"]
        );
    }

    #[test]
    fn referenced_order_uses_its_own_param() {
        let builder = table_builder()
            .referenced_order("cities", "name", OrderOptions::default())
            .order("code", OrderOptions::default())
            .referenced_order("cities", "id", OrderOptions::default().descending());
        assert_eq!(query_values(&builder, "cities.order"), ["name.asc,id.desc"]);
        assert_eq!(query_values(&builder, "order"), ["code.asc"]);
    }

    #[test]
    fn limit_sets_limit_query_param() {
        let builder = table_builder().limit(20);
        assert_eq!(query_values(&builder, "limit"), ["20"]);
    }

    #[test]
    fn limit_zero_sets_limit_zero() {
        let builder = table_builder().limit(0);
        assert_eq!(query_values(&builder, "limit"), ["0"]);
    }

    #[test]
    fn later_limit_replaces_earlier_limit() {
        let builder = table_builder().limit(5).limit(10);
        assert_eq!(query_values(&builder, "limit"), ["10"]);
    }

    #[test]
    fn later_referenced_limit_replaces_earlier_one() {
        let builder = table_builder()
            .referenced_limit("cities", 20)
            .referenced_limit("cities", 5)
            .limit(3);
        assert_eq!(query_values(&builder, "cities.limit"), ["5"]);
        assert_eq!(query_values(&builder, "limit"), ["3"]);
    }

    #[test]
    fn empty_referenced_table_means_the_main_table() {
        let builder = table_builder()
            .referenced_order("", "id", OrderOptions::default())
            .referenced_limit("", 5);
        assert_eq!(query_values(&builder, "order"), ["id.asc"]);
        assert_eq!(query_values(&builder, "limit"), ["5"]);
    }

    #[test]
    fn referenced_range_sets_the_table_offset_and_limit() {
        let builder = table_builder()
            .referenced_range("cities", 10, 19)
            .range(0, 4);
        assert_eq!(query_values(&builder, "cities.offset"), ["10"]);
        assert_eq!(query_values(&builder, "cities.limit"), ["10"]);
        assert_eq!(query_values(&builder, "offset"), ["0"]);
        assert_eq!(query_values(&builder, "limit"), ["5"]);
    }

    #[test]
    fn range_sets_offset_and_limit() {
        let builder = table_builder().range(10, 20);
        assert_eq!(query_values(&builder, "offset"), ["10"]);
        assert_eq!(query_values(&builder, "limit"), ["11"]);
    }

    #[test]
    fn range_with_high_below_low_sends_limit_zero() {
        let builder = table_builder().range(5, 3);
        assert_eq!(query_values(&builder, "offset"), ["5"]);
        assert_eq!(query_values(&builder, "limit"), ["0"]);
    }

    #[test]
    fn limit_and_range_send_no_range_header() {
        for builder in [table_builder().limit(5), table_builder().range(1, 4)] {
            let request = builder.build().unwrap().build().unwrap();
            assert!(request.headers().get("Range").is_none());
            assert!(request.headers().get("Range-Unit").is_none());
        }
    }

    fn sent_accept<Op: Operation, F: Format>(builder: Builder<Op, F>) -> String {
        let request = builder.build().unwrap().build().unwrap();
        request.headers()["accept"].to_str().unwrap().to_owned()
    }

    #[test]
    fn maybe_single_reads_an_array_and_changes_one_object() {
        assert_eq!(
            sent_accept(table_builder().single().maybe_single()),
            "application/json"
        );
        assert_eq!(sent_accept(table().delete().maybe_single()), OBJECT_JSON);
    }

    #[test]
    fn a_later_format_replaces_maybe_single() {
        assert!(!table_builder().maybe_single().single().core.maybe_single);
        assert!(!table_builder().maybe_single().csv().core.maybe_single);
    }

    #[test]
    fn maybe_single_reads_at_most_two_rows() {
        fn limit<Op: Operation>(builder: Builder<Op>) -> Vec<String> {
            sent_query(builder, "limit")
        }
        assert_eq!(limit(table_builder().maybe_single()), ["2"]);
        assert_eq!(limit(table_builder().maybe_single().limit(5)), ["5"]);
        assert!(limit(table().delete().maybe_single()).is_empty());
    }

    #[test]
    fn single_assert_accept_header() {
        let builder = table_builder().single();
        assert_eq!(
            builder.core.headers.map.get("Accept").unwrap(),
            HeaderValue::from_static(OBJECT_JSON)
        );
    }

    /// The values of the `key` query param of the request that `builder`
    /// sends.
    fn sent_query<Op: Operation, F: Format>(builder: Builder<Op, F>, key: &str) -> Vec<String> {
        let request = builder.build().unwrap().build().unwrap();
        request
            .url()
            .query_pairs()
            .filter(|(k, _)| k == key)
            .map(|(_, value)| value.into_owned())
            .collect()
    }

    /// The `Prefer` header of the request that `builder` sends.
    fn sent_prefer<Op: Operation, F: Format>(builder: Builder<Op, F>) -> Option<String> {
        let request = builder.build().unwrap().build().unwrap();
        request
            .headers()
            .get("Prefer")
            .map(|v| v.to_str().unwrap().to_owned())
    }

    fn table() -> QueryBuilder {
        crate::Postgrest::new(BASE_URL).from("table")
    }

    fn table_builder() -> Builder<Select> {
        table().select("*")
    }

    #[test]
    fn into_http_sends_what_build_sends() {
        let client = crate::Postgrest::new(BASE_URL)
            .schema("private")
            .insert_header("apikey", "key");
        fn check<Op: Operation>(builder: Builder<Op>) {
            let expected = builder.clone().build().unwrap().build().unwrap();
            let (request, _) = builder.into_http().unwrap();
            assert_eq!(request.method(), expected.method());
            assert_eq!(request.uri().to_string(), expected.url().as_str());
            assert_eq!(request.headers(), expected.headers());
            let body = expected
                .body()
                .and_then(|b| b.as_bytes())
                .unwrap_or_default();
            assert_eq!(request.body().as_slice(), body);
        }
        check(
            client
                .from("users")
                .select("id")
                .eq("name", "a b")
                .auth("token"),
        );
        check(client.from("users").insert_raw(r#"{"id":1}"#).exact_count());
        check(client.from("users").select("*").maybe_single().head());
        check(client.rpc_raw("add", r#"{"a":1,"b":[2,3]}"#).get());
    }

    #[test]
    fn into_http_keeps_build_errors() {
        let header = table_builder().auth("bad\ntoken").into_http().unwrap_err();
        assert!(
            matches!(&header, Error::Request(e) if e.is_builder()),
            "{header:?}"
        );

        let body = crate::Postgrest::new(BASE_URL)
            .rpc_raw("f", "[1]")
            .get()
            .into_http()
            .unwrap_err();
        assert!(matches!(body, Error::Serialize(_)), "{body:?}");
    }

    #[test]
    fn into_http_decoder_follows_the_request() {
        fn decoder<Op: Operation>(builder: Builder<Op>) -> String {
            format!("{:?}", builder.into_http().unwrap().1)
        }
        let expected = |maybe_single, is_read| format!("{:?}", Decoder::new(maybe_single, is_read));
        assert_eq!(
            decoder(table_builder().maybe_single()),
            expected(true, true)
        );
        assert_eq!(
            decoder(table().delete().maybe_single()),
            expected(true, false)
        );
        assert_eq!(decoder(table_builder()), expected(false, true));
        assert_eq!(decoder(table().delete()), expected(false, false));
        // A function call is counted on the client, also as a `POST`.
        let call = crate::Postgrest::new(BASE_URL).rpc_raw("f", "{}");
        assert_eq!(decoder(call.maybe_single()), expected(true, true));
    }

    #[test]
    fn dry_run_asks_for_a_rollback_on_any_request() {
        assert_eq!(
            sent_prefer(table_builder().dry_run()).unwrap(),
            "tx=rollback"
        );
        assert_eq!(
            sent_prefer(table().insert_raw("{}").select("*").dry_run()).unwrap(),
            "return=representation,tx=rollback"
        );
        let call = crate::Postgrest::new(BASE_URL).rpc_raw("f", "{}").dry_run();
        assert_eq!(sent_prefer(call).unwrap(), "tx=rollback");
    }

    #[test]
    fn into_http_decoder_checks_the_rollback_of_a_dry_run() {
        let unconfirmed = http::Response::new("[]");
        let decode = |builder: Builder<Select>| {
            let (_, decoder) = builder.into_http().unwrap();
            decoder.decode::<serde_json::Value, _>(&unconfirmed)
        };
        assert!(matches!(
            decode(table_builder().dry_run()),
            Err(Error::DryRunUnconfirmed)
        ));
        assert!(decode(table_builder()).is_ok());
    }

    #[test]
    fn strip_nulls_asks_for_the_json_shape_without_nulls() {
        const ARRAY: &str = "application/vnd.pgrst.array+json;nulls=stripped";
        const OBJECT: &str = "application/vnd.pgrst.object+json;nulls=stripped";
        assert_eq!(sent_accept(table_builder().strip_nulls()), ARRAY);
        assert_eq!(sent_accept(table_builder().strip_nulls().single()), OBJECT);
        assert_eq!(sent_accept(table_builder().single().strip_nulls()), OBJECT);
        assert_eq!(
            sent_accept(table_builder().maybe_single().strip_nulls()),
            ARRAY
        );
        // A `maybe_single` write asks for one object.
        let write = table().delete().maybe_single().strip_nulls();
        assert_eq!(sent_accept(write), OBJECT);
        // Other formats have no nulls to strip.
        assert_eq!(sent_accept(table_builder().strip_nulls().csv()), "text/csv");
    }

    #[test]
    fn upsert_assert_prefer_header() {
        assert_eq!(
            sent_prefer(table().upsert_raw("ignored")).unwrap(),
            "resolution=merge-duplicates"
        );
    }

    #[test]
    fn select_sends_no_prefer_header() {
        assert_eq!(sent_prefer(table_builder().select("*")), None);
    }

    /// A method that keeps the phase, such as `Builder::exact_count`.
    type Step<Op> = fn(Builder<Op>) -> Builder<Op>;

    #[test]
    fn count_keeps_write_prefer_parts() {
        fn counts<Op: Operation>(write: fn() -> Builder<Op>, write_parts: &str) {
            let counts: [(Step<Op>, &str); 3] = [
                (Builder::exact_count, "count=exact"),
                (Builder::planned_count, "count=planned"),
                (Builder::estimated_count, "count=estimated"),
            ];
            for (count, count_part) in counts {
                let expected = format!("{write_parts}{count_part}");
                let prefer = sent_prefer(count(write()));
                assert_eq!(prefer.as_deref(), Some(&*expected));
            }
        }
        counts(|| table().insert_raw("{}"), "");
        counts(|| table().upsert_raw("{}"), "resolution=merge-duplicates,");
        counts(|| table().update_raw("{}"), "");
        counts(|| table().delete(), "");
    }

    #[test]
    fn upsert_options_join_in_one_prefer() {
        let upsert = table()
            .upsert_raw(r#"[{"a": 1}, {"b": 2}]"#)
            .ignore_duplicates()
            .default_to_null(false)
            .returning(Returning::Minimal);
        let expected = "return=minimal,resolution=ignore-duplicates,missing=default";
        assert_eq!(sent_prefer(upsert).unwrap(), expected);
    }

    #[test]
    fn max_affected_sends_strict_handling() {
        let delete = table().delete().max_affected(3);
        assert_eq!(
            sent_prefer(delete).unwrap(),
            "handling=strict,max-affected=3"
        );
    }

    #[test]
    fn returning_sets_the_return_part() {
        let cases = [
            (Returning::Representation, "return=representation"),
            (Returning::Minimal, "return=minimal"),
            (Returning::HeadersOnly, "return=headers-only"),
        ];
        for (returning, expected) in cases {
            let builder = table().delete().returning(returning);
            assert_eq!(sent_prefer(builder).unwrap(), expected);
        }
    }

    #[test]
    fn default_to_null_true_sends_no_missing_part() {
        let builder = table()
            .insert_raw("{}")
            .default_to_null(false)
            .default_to_null(true);
        assert_eq!(sent_prefer(builder), None);
    }

    #[test]
    fn array_inserts_send_every_column() {
        let rows = r#"[{"b": 1, "a": 2}, {"c": 3, "d.e": 4}]"#;
        let expected = [r#""a","b","c","d.e""#];
        assert_eq!(sent_query(table().insert_raw(rows), "columns"), expected);
        assert_eq!(sent_query(table().upsert_raw(rows), "columns"), expected);
        for body in [r#"{"a": 1}"#, "[1]", "[]", "not json"] {
            let builder = table().insert_raw(body);
            assert!(sent_query(builder, "columns").is_empty(), "{body}");
        }
    }

    #[test]
    fn reads_send_only_the_count_preference() {
        // `get` turns the call into a read, which drops `max_affected`.
        let call = crate::Postgrest::new(BASE_URL)
            .rpc_raw("f", "{}")
            .max_affected(1)
            .exact_count()
            .get();
        assert_eq!(sent_prefer(call).unwrap(), "count=exact");
    }

    #[test]
    fn count_sends_no_range_header() {
        type Step = fn(Builder<Select>) -> Builder<Select>;
        let counts: [Step; 3] = [
            Builder::exact_count,
            Builder::planned_count,
            Builder::estimated_count,
        ];
        for count in counts {
            let request = count(table_builder()).build().unwrap().build().unwrap();
            assert!(request.headers().get("Range").is_none());
            assert!(request.headers().get("Range-Unit").is_none());
        }
    }

    #[test]
    fn count_keeps_limit() {
        let builder = table_builder().limit(5).exact_count();
        assert_eq!(query_values(&builder, "limit"), ["5"]);
    }

    #[test]
    fn later_count_replaces_earlier_count() {
        assert_eq!(
            sent_prefer(table_builder().exact_count().planned_count()).unwrap(),
            "count=planned"
        );
    }

    #[test]
    fn csv_keeps_what_came_before() {
        let builder = table_builder().eq("a", "1").csv().limit(1);
        let request = builder.build().unwrap().build().unwrap();
        let query: Vec<(String, String)> = request.url().query_pairs().into_owned().collect();
        let query: Vec<(&str, &str)> = query.iter().map(|(k, v)| (&**k, &**v)).collect();
        assert_eq!(query, [("select", "*"), ("a", "eq.1"), ("limit", "1")]);
        assert_eq!(request.headers()["accept"], "text/csv");
    }

    #[test]
    fn select_on_a_write_asks_for_rows() {
        let rows = Some("return=representation");
        assert_eq!(
            sent_prefer(table().insert_raw("{}").select("a")).as_deref(),
            rows
        );
        assert_eq!(
            sent_prefer(table().upsert_raw("{}").select("a")).as_deref(),
            Some("return=representation,resolution=merge-duplicates")
        );
        assert_eq!(
            sent_prefer(table().update_raw("{}").select("a")).as_deref(),
            rows
        );
        assert_eq!(sent_prefer(table().delete().select("a")).as_deref(), rows);
        let call = crate::Postgrest::new(BASE_URL)
            .rpc_raw("f", "{}")
            .select("a");
        assert_eq!(sent_prefer(call), None);
    }

    #[test]
    fn ignore_duplicates_wins_in_any_order() {
        let ignore = Some("resolution=ignore-duplicates");
        let before = table()
            .upsert_raw("{}")
            .ignore_duplicates()
            .on_conflict("a");
        assert_eq!(sent_prefer(before).as_deref(), ignore);
        let after = table()
            .upsert_raw("{}")
            .on_conflict("a")
            .ignore_duplicates();
        assert_eq!(sent_prefer(after).as_deref(), ignore);
    }

    #[test]
    fn rpc_posts_the_params() {
        let builder = crate::Postgrest::new(BASE_URL).rpc_raw("add", "{\"a\": 1, \"b\": 2}");
        assert_eq!(builder.core.method, Method::POST);
        assert_eq!(builder.core.body.unwrap().unwrap(), "{\"a\": 1, \"b\": 2}");
    }

    #[test]
    fn chain_filters() -> Result<(), Box<dyn std::error::Error>> {
        let builder = table_builder()
            .eq("username", "supabot")
            .neq("message", "hello world")
            .gte("channel_id", "1")
            .select("*");

        let queries = builder.core.queries;
        assert_eq!(queries.len(), 4);
        assert!(queries.contains(&("username".into(), "eq.supabot".into())));
        assert!(queries.contains(&("message".into(), "neq.hello world".into())));
        assert!(queries.contains(&("channel_id".into(), "gte.1".into())));

        Ok(())
    }

    #[test]
    fn csv_assert_accept_header() {
        let builder = table_builder().csv();
        assert_eq!(builder.core.headers.map.get("Accept").unwrap(), "text/csv");
    }

    #[test]
    fn geojson_assert_accept_header() {
        let builder = table_builder().geojson();
        assert_eq!(
            builder.core.headers.map.get("Accept").unwrap(),
            "application/geo+json"
        );
    }

    #[test]
    fn explain_assert_accept_header() {
        let builder = table_builder().explain();
        assert_eq!(
            builder.core.headers.map.get("Accept").unwrap(),
            "application/vnd.pgrst.plan+json"
        );
    }

    #[test]
    fn explain_with_all_options_assert_accept_header() {
        let builder = table_builder().explain_with_options(ExplainOptions {
            format: PlanFormat::Text,
            analyze: true,
            verbose: true,
            settings: true,
            buffers: true,
            wal: true,
            for_media_type: Some("text/csv".into()),
        });
        assert_eq!(
            builder.core.headers.map.get("Accept").unwrap(),
            "application/vnd.pgrst.plan+text; for=\"text/csv\"; options=analyze|verbose|settings|buffers|wal"
        );
    }

    #[test]
    fn explain_strips_invalid_for_characters() {
        let builder = table_builder().explain_with_options(ExplainOptions {
            for_media_type: Some("text/\"csv\"\n".into()),
            ..Default::default()
        });
        assert_eq!(
            builder.core.headers.map.get("Accept").unwrap(),
            "application/vnd.pgrst.plan+json; for=\"text/csv\""
        );
    }

    #[test]
    fn unicode_filter_value_and_column() {
        let builder = table_builder().select("名前,住所").eq("名前", "日本語");
        assert!(
            builder
                .core
                .queries
                .contains(&("select".into(), "名前,住所".into()))
        );
        assert!(
            builder
                .core
                .queries
                .contains(&("名前".into(), "eq.日本語".into()))
        );
    }
}
