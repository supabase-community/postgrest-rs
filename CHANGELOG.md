# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Breaking

- reqwest is now 0.13 (was 0.11). The reqwest types in the public API (the
  `RequestBuilder` from `Builder::build`, the `Response` and `Error` from
  `Builder::execute`, and the `HeaderMap` and `Client` that `Builder::new`
  takes) are the 0.13 types.
- The minimum supported Rust version is 1.85, the minimum of reqwest 0.13.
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
- `execute()` returns `Err(PostgrestError::Api(..))` for a non-2xx response,
  with PostgREST's `code`, `message`, `details` and `hint`, and
  `PostgrestError::Request` when the request cannot be built or sent. It used
  to return `Ok` with the response for any status
  ([#87](https://github.com/supabase-community/postgrest-rs/issues/87)).
  `PostgrestError` and `ApiError` no longer need the `serde` feature.

  Migration: code that checked `resp.status()` after `execute()` can match on
  `PostgrestError::Api` instead. To keep the old behaviour, call the new
  `send()`, which returns the response whatever its status. Code that called
  `reqwest::Error` methods on the error matches
  `PostgrestError::Request(e)` first.

### Added

- `serde` feature: `insert_json`, `upsert_json`, `update_json`, `rpc_json` and
  `execute_json`. A non-2xx response becomes `PostgrestError::Api` with
  PostgREST's `code`, `message`, `details` and `hint`
  ([#35](https://github.com/supabase-community/postgrest-rs/issues/35)).
- Response formats: `csv()`, `geojson()`, `explain()` and
  `explain_with_options()`.
- `Debug` for `Postgrest` and `Builder`.
- `Postgrest::with_client()` sends requests with your own `reqwest::Client`,
  for timeouts, proxies, TLS roots or a shared connection pool
  ([#86](https://github.com/supabase-community/postgrest-rs/issues/86)).
  `postgrest::reqwest` re-exports the reqwest version the crate uses.

### Fixed

- `order_with_options()` and chained `order()` calls build one `order`
  parameter instead of duplicates
  ([#73](https://github.com/supabase-community/postgrest-rs/issues/73)).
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
- `in_()` quotes values that contain `,`, `(`, `)`, `"`, `\` or whitespace
  ([#77](https://github.com/supabase-community/postgrest-rs/issues/77)).
- A trailing slash on the base URL no longer gives `//` in the request URL
  ([#78](https://github.com/supabase-community/postgrest-rs/issues/78)).

### Project

- The default branch moves from `master` to `main`; `master` stays as a
  mirror for a while ([#79](https://github.com/supabase-community/postgrest-rs/issues/79)).
- CI tests against PostgREST v10.1.2, v14.18 and v16.8.
- Releases are made with release-plz, and this changelog is kept from now on.

## 1.6.0 and earlier

See the [GitHub releases](https://github.com/supabase-community/postgrest-rs/releases).

[Unreleased]: https://github.com/supabase-community/postgrest-rs/compare/v1.6.0...HEAD
