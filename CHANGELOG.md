# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Breaking

- The builder has phases, so a query that PostgREST would ignore or send
  wrong does not compile:
  - `from()` returns a `QueryBuilder`, which has only the verbs (`select`,
    `insert`, `upsert`, `update`, `delete`) and `auth` and `retry`. The
    filters and the other methods come after the verb:
    `.from("t").eq("id", 1).delete()` is now `.from("t").delete().eq("id", 1)`.
  - A read needs `select`: `.from("t").execute()` is now
    `.from("t").select("*").execute()`, and sends `select=*`, which
    PostgREST reads the same as no `select`.
  - `Builder` is now `Builder<Op, F = Json>`. `Op` is the phase, from the
    new `postgrest::phase` module: `Select`, `Insert`, `Upsert`, `Update`,
    `Delete`, `Rpc`, or `RpcGet` after `get()` or `head()` on a function
    call. A helper that takes a builder names the phase
    (`Builder<phase::Select>`) or is generic over a trait of `phase`, such
    as `Filterable`.
  - `csv()` returns `Builder<Op, Csv>`, which has no `execute()`,
    `execute_with_count()`, `single()`, `maybe_single()`, `strip_nulls()`,
    `geojson()` or `explain()`. Read the CSV with `execute_raw()` or
    `send()`.
  - These calls no longer compile. PostgREST ignored them, or the request
    was wrong:
    - Filters on `insert` and `upsert`.
    - A second verb, such as `.insert(a).delete()` (the last one won), and
      a verb on `rpc()` (it sent the rows to `/rpc/<function>`).
    - `get()` on a table, and `head()` on a write.
    - `on_conflict()` and `ignore_duplicates()` off `upsert`, and
      `default_to_null()` off `insert` and `upsert`.
    - `max_affected()` on a read, an insert or an upsert. It stays on
      `update`, `delete` and a `POST` function call.
    - `returning()` on a read or a function call.
    - `limit()`, `range()`, `referenced_limit()` and `referenced_range()` on
      `insert` and `upsert`. `order()` stays: PostgREST orders the returned
      rows.
- reqwest is now 0.13 (was 0.11), and its types are no longer part of the
  main API ([#89](https://github.com/supabase-community/postgrest-rs/issues/89)):
  - `execute_raw()` and `send()` return `postgrest::Response`, with
    `status() -> http::StatusCode`, `is_success()`, `header(name)`, `text()`,
    `bytes() -> Vec<u8>`, `json::<T>()` and `into_reqwest()`. For the other
    reqwest response methods (`headers()`, `url()`, `bytes()` as `Bytes`, ...),
    call `into_reqwest()` first.
  - `Error::Request` holds a `postgrest::RequestError`, with
    `is_timeout()`, `is_connect()`, `is_builder()`, `is_body()` and
    `as_reqwest()`. `From<reqwest::Error> for Error` is removed: map
    a reqwest error yourself instead of using `?`.
  - `ApiError::status` is an `http::StatusCode`, as is `Response::status()`
    ([#144](https://github.com/supabase-community/postgrest-rs/issues/144)).
    It compares with a number (`status == 404`) and has `is_client_error()`.
  - `Builder::new` is no longer public: start requests with
    `Postgrest::from` and `Postgrest::rpc`.

  reqwest types remain only in documented escape hatches
  (`Postgrest::with_client`, `Builder::build`, `Response::into_reqwest`,
  `RequestError::as_reqwest`, and the `postgrest::reqwest` re-export). A move
  to a new reqwest major version is a major release of this crate
  ([#135](https://github.com/supabase-community/postgrest-rs/issues/135)).
- The error type is `postgrest::Error`, and `postgrest::Result<T>` is a
  `Result` with it
  ([#144](https://github.com/supabase-community/postgrest-rs/issues/144)).
- `ApiError`, `PlanFormat` and `ExplainOptions` are `#[non_exhaustive]`, so
  later releases can add fields and variants. The `ExplainOptions` fields are
  private: build it with `ExplainOptions::default().format(..).analyze(..)`
  instead of a struct literal
  ([#89](https://github.com/supabase-community/postgrest-rs/issues/89)).
- The minimum supported Rust version is 1.85, the minimum of reqwest 0.13.
- TLS is chosen with features: `rustls` (the default, as before) or
  `native-tls`. With both, reqwest uses native-tls. With
  `default-features = false` and neither feature, only `http` URLs work
  ([#136](https://github.com/supabase-community/postgrest-rs/issues/136)).
- Table and function names are percent-encoded as one path segment
  ([#78](https://github.com/supabase-community/postgrest-rs/issues/78)).
  A name that was percent-encoded by hand, or that carried a path or a query,
  now gives a different URL. Pass plain names.
- `limit()` and `range()` send the `limit` and `offset` query parameters
  instead of a `Range` header
  ([#75](https://github.com/supabase-community/postgrest-rs/issues/75),
  [#91](https://github.com/supabase-community/postgrest-rs/issues/91)).
- `insert_header()` takes any `AsRef<str>` name instead of `IntoHeaderName`.
  `HeaderName` constants still work.
- `execute()` returns `Err(Error::Api(..))` for a non-2xx response,
  with PostgREST's `code`, `message`, `details` and `hint`
  ([#87](https://github.com/supabase-community/postgrest-rs/issues/87)). A
  request error is `Error::Request`. To get the response whatever
  its status, call the new `send()`.
- Typed bodies and results are the main API, and the `serde` feature is gone:
  serde is always a dependency
  ([#88](https://github.com/supabase-community/postgrest-rs/issues/88)). The
  short names take and return your serde types; the JSON-string forms have a
  `_raw` suffix:

  | 1.x | 2.0 |
  | --- | --- |
  | `insert("[..]")`, `upsert(..)`, `update(..)` | `insert_raw(..)`, `upsert_raw(..)`, `update_raw(..)` |
  | `client.rpc("fn", "{..}")` | `client.rpc_raw("fn", "{..}")` |
  | `execute()` returning the response | `execute_raw()` |
  | `insert_json(&rows)?`, `upsert_json`, `update_json`, `rpc_json` | `insert(&rows)`, `upsert`, `update`, `rpc` |
  | `execute_json::<T>()` | `execute::<T>()` |

  A body that cannot be serialized is `Error::Serialize` from
  `execute()`, so the chain no longer needs `?`. A 1.x call that still passes
  a JSON string to `insert`, `upsert`, `update` or `rpc` compiles, but
  returns `Error::Serialize` naming the `_raw` method to use. Any other
  typed body that is not a JSON object or array, such as `None` or a
  number, is `Error::Serialize` too: PostgREST answers it with a success
  and writes nothing
  ([#148](https://github.com/supabase-community/postgrest-rs/issues/148)).
  `Builder::build()` returns a `Result`. `Builder::rpc()` and
  `From<serde_json::Error> for Error` are removed.
- An insert, upsert, update or delete returns no rows unless you chain
  `select(columns)`, as in the other Supabase SDKs
  ([#137](https://github.com/supabase-community/postgrest-rs/issues/137)).
  1.x always asked for the written rows (`Prefer: return=representation`).
  Without `select`, PostgREST's default applies: no body, which
  `execute::<()>()` reads. A count, such as `exact_count()`, no longer
  brings the rows with it.

  | 1.x | 2.0 |
  | --- | --- |
  | `insert(..).execute()` returning rows | `insert(..).select("*").execute()` |
  | `delete().execute()` returning rows | `delete().select("*").execute()` |
  | `update(..).single()` or `.maybe_single()` returning the row | `update(..).select("*").single()` |
- `not(column, operator, value)` takes its arguments in the order of
  `filter()` and supabase-js; 1.x had `not(operator, column, value)`
  ([#138](https://github.com/supabase-community/postgrest-rs/issues/138)).
  All three are strings, so a 1.x call still compiles: swap the first two
  arguments.

  | 1.x | 2.0 |
  | --- | --- |
  | `not("eq", "name", "x")` | `not("name", "eq", "x")` |
- The array, range and full-text filters use the names of the Supabase
  registry and the other SDKs, and the range filters take a range literal
  with its bounds, such as `[1,10)`, instead of `(i64, i64)`, which always
  sent `(a,b)`
  ([#139](https://github.com/supabase-community/postgrest-rs/issues/139),
  [#140](https://github.com/supabase-community/postgrest-rs/issues/140)).
  `filter(column, "cs", value)` still takes the PostgREST operators.

  | 1.x | 2.0 |
  | --- | --- |
  | `cs(col, v)`, `cd(col, v)`, `ov(col, v)` | `contains(col, v)`, `contained_by(col, v)`, `overlaps(col, v)` |
  | `sl(col, (1, 2))`, `sr(..)` | `range_lt(col, "(1,2)")`, `range_gt(..)` |
  | `nxl(..)`, `nxr(..)`, `adj(..)` | `range_gte(..)`, `range_lte(..)`, `range_adjacent(..)` |
  | `fts(col, q, Some("english"))` | `text_search(col, q, TextSearchOptions::default().config("english"))` |
  | `plfts(..)`, `phfts(..)`, `wfts(..)` | `text_search(..)` with `.plain()`, `.phrase()`, `.websearch()` |
- `limit()`, `range()`, `referenced_limit()` and `referenced_range()` take
  `u64`, as `max_affected()` and the counts do; they took `usize`, which is
  32 bits on wasm32. Literals still compile; convert a `usize` variable with
  `n as u64`. `like()` and `ilike()` take any `AsRef<str>` pattern, such as
  an `Arc<str>`; a `char` pattern needs `.to_string()`
  ([#143](https://github.com/supabase-community/postgrest-rs/issues/143)).
- Filter values take any `Display` type, so `.eq("id", 20)` and
  `.is("done", true)` compile
  ([#182](https://github.com/supabase-community/postgrest-rs/issues/182)).
  This covers `filter()`, `not()`, `match_()`, `eq()` to `lte()`, `is()`,
  `is_distinct()`, `in_()` and `not_in()`. The value is sent as its
  `Display` text, not its `AsRef<str>` text: check a type whose two texts
  differ. A `serde_json::Value` string displays in quotes; pass
  `value.as_str()`. Patterns, range and array literals still take
  `AsRef<str>`.
- `contains()`, `contained_by()` and `overlaps()` take a `FilterLiteral`
  ([#183](https://github.com/supabase-community/postgrest-rs/issues/183)).
  A list (`Vec`, array or slice of `Display` values) is sent as an array
  literal, with each element quoted: `.contains("tags", ["a,b"])` matches
  the one tag `a,b`. A string is still a raw literal, such as `{a,b}`,
  `[1,5)` or `{"a":1}`. `&str`, `String`, `&String`, `Cow<str>`, `Box<str>`,
  `Arc<str>` and `Rc<str>` still work; another `AsRef<str>` type needs
  `.as_ref()`. Collect an iterator into a `Vec` first.
- Ordering takes `OrderOptions`
  ([#90](https://github.com/supabase-community/postgrest-rs/issues/90)):
  `order("name", OrderOptions::default().descending().nulls_last())`
  replaces both `order("name.desc.nullslast")` and
  `order_with_options(..)`. One call orders by one column; chain calls to
  order by several. Options for an embedded table moved to their own
  methods, with the table name first:

  | 1.x | 2.0 |
  | --- | --- |
  | `order("a,b.desc")` | `order("a", OrderOptions::default()).order("b", OrderOptions::default().descending())` |
  | `order_with_options(col, Some(table), asc, nulls_first)` | `referenced_order(table, col, options)` |
  | `foreign_table_limit(n, table)` | `referenced_limit(table, n)` |

### Added

- After automatic retries, the error message says how many attempts ran,
  as in `request error: ... (after 4 attempts)` or `PostgREST returned 503
  Service Unavailable (after 4 attempts)`
  ([#189](https://github.com/supabase-community/postgrest-rs/issues/189)).
- `Builder::url()` returns the URL that the request is sent to, as an
  `http::Uri`. It works with an `access_token` callback, which `build()`
  and `into_http()` refuse
  ([#188](https://github.com/supabase-community/postgrest-rs/issues/188)).
- The `csv()` docs say that an embed is one cell of JSON, and that a spread
  embed (`...table(columns)`, PostgREST 11 or later) gives flat columns
  ([#192](https://github.com/supabase-community/postgrest-rs/issues/192)).
- The `dry_run()` docs say that it rolls back only its own request, not the
  requests sent before it
  ([#191](https://github.com/supabase-community/postgrest-rs/issues/191)).
- The `explain()` docs name the error of a server without
  `db-plan-enabled`: `406` with `PGRST107`
  ([#190](https://github.com/supabase-community/postgrest-rs/issues/190)).
- `Error::code()` returns the PostgreSQL or PostgREST error code, and the
  `codes` module names the common ones, such as `codes::UNIQUE_VIOLATION`
  and `codes::NOT_ONE_ROW`
  ([#185](https://github.com/supabase-community/postgrest-rs/issues/185)):
  `error.code() == Some(codes::UNIQUE_VIOLATION)`.
- The docs of `range()` and `execute_with_count()` say that a range past
  the end returns no rows, but with an exact count PostgREST rejects it
  (`416`, `PGRST103`), and show how to read that as an empty page
  ([#186](https://github.com/supabase-community/postgrest-rs/issues/186)).
- The README covers writes without `select`, `maybe_single`, embeds with
  `!inner` and a filter on them, pagination with a total, and exact
  `numeric` values with serde_json's `arbitrary_precision`, which CI now
  tests ([#187](https://github.com/supabase-community/postgrest-rs/issues/187)).
- Typed requests and responses with serde: `insert`, `upsert`, `update` and
  `rpc` take any `Serialize` body, and `execute::<T>()` deserializes the
  result ([#35](https://github.com/supabase-community/postgrest-rs/issues/35),
  [#88](https://github.com/supabase-community/postgrest-rs/issues/88)).
- Response formats: `csv()`, `geojson()`, `explain()` and
  `explain_with_options()`.
- Every request carries `X-Client-Info: postgrest-rs/<version>`, with the
  `platform` and `platform-architecture` when they are known, as every
  Supabase SDK does. A value set with `insert_header("X-Client-Info", ..)`
  replaces it. It replaces an `X-Client-Info` in the default headers of a
  client passed to `with_client`
  ([#146](https://github.com/supabase-community/postgrest-rs/issues/146)).
- `Postgrest::access_token(callback)`: an async callback that gives the
  access token of each request. A failure of the callback fails the request
  with the new `Error::AccessToken`. When PostgREST rejects the token
  (`401` with `error="invalid_token"`), the callback is called once more and
  the request is sent once more. `Builder::auth` on one
  request takes precedence
  ([#154](https://github.com/supabase-community/postgrest-rs/issues/154)).
- `Postgrest::auth(token)`: an access token for every request of the
  client, with the `Bearer` prefix added, as `Builder::auth` does for one
  request. The later of `auth` and `access_token` wins.
- Automatic retries, on by default, as in the other Supabase SDKs
  ([#153](https://github.com/supabase-community/postgrest-rs/issues/153)):
  a `GET` or `HEAD` request is sent again after a network failure or a
  `503` or `520`, at most 4 attempts in all, with a random wait (up to 1, 2
  and 4 s) or the response's `Retry-After` (up to 30 s), and with
  `X-Retry-Count`. Writes and `POST` function calls are never sent again.
  `Postgrest::retry(false)` turns retries off, and `Builder::retry` sets
  them for one request. Each attempt gets its own `timeout`.
- `Postgrest::timeout(duration)`: a timeout for every request, also on
  wasm32, where reqwest's client has none
  ([#154](https://github.com/supabase-community/postgrest-rs/issues/154)).
- `Debug` for `Postgrest` and `Builder`.
- `Postgrest`, `Builder`, `OrderOptions`, `ExplainOptions` and
  `TextSearchOptions` are `#[must_use]`, so a dropped builder, such as a
  `client.schema("private");` whose result is lost, is a warning
  ([#145](https://github.com/supabase-community/postgrest-rs/issues/145)).
- `Postgrest::with_client()` sends requests with your own `reqwest::Client`,
  for timeouts, proxies, TLS roots or a shared connection pool
  ([#86](https://github.com/supabase-community/postgrest-rs/issues/86)).
  `postgrest::reqwest` re-exports the reqwest version the crate uses.
- `maybe_single()`: like `single()`, but no row is `None` when you
  `execute::<Option<T>>()`
  ([#92](https://github.com/supabase-community/postgrest-rs/issues/92)).
  It follows the Supabase maybe_single_row spec
  ([#142](https://github.com/supabase-community/postgrest-rs/issues/142)): a
  read or a function call, `POST` included, is counted on the client from
  `Content-Range`, so a function that returns one array (such as `int[]`)
  is that array, an array of one element reads as the element, and
  `head()` with more than one row is an error. A function call is not
  rolled back when it changes more than one row; a table write is.
- Write options
  ([#93](https://github.com/supabase-community/postgrest-rs/issues/93)):
  `ignore_duplicates()` for upserts, `default_to_null(false)` for inserts
  that leave columns out (PostgREST 11+), and
  `returning(Returning::HeadersOnly)` for the `Location` of an inserted
  row.
- `head()` sends a read as a `HEAD` request. `execute_with_count()` and
  `Response::count()` read the total of `Content-Range`, so
  `exact_count().head().execute_with_count::<()>()` gets a count without rows
  ([#94](https://github.com/supabase-community/postgrest-rs/issues/94)).
- `filter(column, operator, value)` for any PostgREST operator, and
  `match_(pairs)` for an `eq` filter on each pair
  ([#95](https://github.com/supabase-community/postgrest-rs/issues/95)).
- `dry_run()` runs a request and rolls it back (`Prefer: tx=rollback`)
  ([#152](https://github.com/supabase-community/postgrest-rs/issues/152)).
  The server must allow it with `db-tx-end = commit-allow-override`:
  PostgREST's default ignores it and commits. So when PostgREST does not
  confirm the rollback in `Preference-Applied`, `execute()` and
  `execute_raw()` return the new `Error::DryRunUnconfirmed`, as supabase-py
  does.
- `strip_nulls()` leaves out the `null` fields of JSON results
  (`nulls=stripped`, PostgREST 11.2+)
  ([#152](https://github.com/supabase-community/postgrest-rs/issues/152)).
- The filters of the Supabase registry that had no method
  ([#151](https://github.com/supabase-community/postgrest-rs/issues/151)):
  `like_all`, `like_any`, `ilike_all` and `ilike_any` (PostgREST 11+),
  `regex` and `regex_icase`, `is_distinct` (PostgREST 11+), `not_in`, which
  quotes its values as `in_` does, and `referenced_or(table, filters)` for
  the rows of an embedded table.
- `max_affected(n)` makes an update or delete that would change more than
  `n` rows fail and change nothing (PostgREST 13+)
  ([#96](https://github.com/supabase-community/postgrest-rs/issues/96)).
- `rpc(..).get()` calls a function with `GET`, with its params in the
  query string, so filters, `head()` and counts apply to its result
  ([#97](https://github.com/supabase-community/postgrest-rs/issues/97)).
  As the Supabase rpc spec says, the call stays a `POST` when a param
  cannot travel in the query string: a `null`, array or object value, a
  name such as `select` or `limit`, or a value that starts like a filter,
  such as `eq.x`. The same holds for `head()` on a call, and `execute()`
  then reads only the count
  ([#141](https://github.com/supabase-community/postgrest-rs/issues/141)).
- `referenced_range(table, low, high)` pages the rows of an embedded table
  ([#90](https://github.com/supabase-community/postgrest-rs/issues/90)).
- `into_http()` builds the request as a plain `http::Request`, to send with
  another HTTP client or without a Tokio runtime. Its `Decoder` reads the
  response with the same results and errors as `execute()`
  ([#58](https://github.com/supabase-community/postgrest-rs/issues/58)).
  `postgrest::http` re-exports the `http` version the crate uses.
- The crate builds and is tested on `wasm32-unknown-unknown`, where reqwest
  uses the JavaScript `fetch`
  ([#43](https://github.com/supabase-community/postgrest-rs/issues/43)).

### Fixed

- `execute()` and `Decoder` read the empty body of a success, as from
  `head()` or a write without `select()`, as no rows: a `Vec<T>` is empty.
  Before, it was JSON `null`, and a `Vec<T>` failed with `invalid type:
  null, expected a sequence`
  ([#184](https://github.com/supabase-community/postgrest-rs/issues/184)).
  Any other type still reads it as `null`, so an `Option<T>` is `None`.
  `Response::json()`, which does not check the status, is unchanged.
- An insert or upsert of an array of rows sends the `columns` param with
  every key of every row, so a key that only later rows have is no longer
  dropped ([#93](https://github.com/supabase-community/postgrest-rs/issues/93)).
  For an upsert, a row that leaves out a column another row has now sets
  it to `NULL` in the row it updates, as in supabase-js.
- Chained `order()` calls build one `order`
  parameter instead of duplicates
  ([#73](https://github.com/supabase-community/postgrest-rs/issues/73)).
- A later `select()` or `on_conflict()` replaces the earlier one. Before,
  both were sent, and PostgREST used the first
  ([#147](https://github.com/supabase-community/postgrest-rs/issues/147)).
- The `Prefer` header parts (`return`, `resolution`, `count`) no longer
  overwrite each other
  ([#74](https://github.com/supabase-community/postgrest-rs/issues/74)).
- The count methods no longer send `Range: 0-0`, which made a GET return one
  row and PATCH/DELETE fail
  ([#102](https://github.com/supabase-community/postgrest-rs/issues/102)).
- `limit(0)` no longer panics
  ([#75](https://github.com/supabase-community/postgrest-rs/issues/75)).
- An invalid header value in `auth()`, `insert_header()` or `schema()` is an
  error from `execute()` instead of a panic, and `Debug` does not print it
  ([#76](https://github.com/supabase-community/postgrest-rs/issues/76)).
- `Debug` for `Postgrest` and `Builder` no longer prints the values of the
  headers from `insert_header()` and `auth()`, such as the API key or the
  user's JWT. It prints `Sensitive` instead
  ([#133](https://github.com/supabase-community/postgrest-rs/issues/133)).
- `in_()` quotes values that contain `,`, `(`, `)`, `"`, `\` or whitespace
  ([#77](https://github.com/supabase-community/postgrest-rs/issues/77)).
- A trailing slash on the base URL no longer gives `//` in the request URL
  ([#78](https://github.com/supabase-community/postgrest-rs/issues/78)).
- The client of `Postgrest::new` no longer follows a redirect to another
  origin, which received the API key and the request body. It returns the
  redirect as `Error::Api`, also for a redirect from `http` to
  `https` on the same host: use the final URL. A redirect within the origin
  is still followed. A client from `with_client` keeps its own redirect policy, so set
  one that does not leave the origin, such as `Policy::none()`
  ([#134](https://github.com/supabase-community/postgrest-rs/issues/134)).

### Project

- The default branch moved from `master` to `main`; `master` stays as a
  read-only mirror for a while ([#79](https://github.com/supabase-community/postgrest-rs/issues/79)).
- CI tests against PostgREST v10.1.2, v14.18 and v16.8.
- The published package holds only the library source, the examples, the
  README, the CHANGELOG and the licenses, plus the files cargo adds. The
  crates.io categories are `database`, `api-bindings` and
  `web-programming::http-client`
  ([#150](https://github.com/supabase-community/postgrest-rs/issues/150)).
- Compile-time tests check that the public types are `Send + Sync` and
  that the futures of `execute`, `execute_with_count`, `execute_raw` and
  `send`, and of `Response::text`, `bytes` and `json`, are `Send + 'static`,
  so they keep working with `tokio::spawn`
  ([#149](https://github.com/supabase-community/postgrest-rs/issues/149)).
- Releases are made with release-plz, and this changelog is kept from now on.

## 1.6.0 and earlier

See the [GitHub releases](https://github.com/supabase-community/postgrest-rs/releases).

[Unreleased]: https://github.com/supabase-community/postgrest-rs/compare/v1.6.0...HEAD
