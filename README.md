# postgrest-rs

[![Build](https://github.com/supabase-community/postgrest-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/supabase-community/postgrest-rs/actions/workflows/ci.yml)
[![Crate](https://img.shields.io/crates/v/postgrest.svg)](https://crates.io/crates/postgrest)
[![API](https://docs.rs/postgrest/badge.svg)](https://docs.rs/postgrest)
[![License: Apache-2.0 OR MIT](https://img.shields.io/crates/l/postgrest.svg)](#license)

[PostgREST](https://postgrest.org/) client-side library 🦀. This library provides an ORM interface to PostgREST.

## Usage

Add this to your `Cargo.toml`. The examples also use serde to derive the row
types, and `serde_json::json!` for ad hoc bodies:

```toml
[dependencies]
postgrest = "2.0"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
```

Read rows into your own type:

```rust
use postgrest::Postgrest;
use serde::Deserialize;

#[derive(Deserialize)]
struct Country {
    id: i64,
    name: String,
}

let client = Postgrest::new("https://your.postgrest.endpoint");
let countries: Vec<Country> = client
    .from("countries")
    .select("id,name")
    .execute()
    .await?;
```

With Supabase, send the API key, and a user's JWT for row level security:

```rust
use postgrest::Postgrest;

let client = Postgrest::new("https://your.supabase.endpoint/rest/v1")
    // Read keys from the environment; never hard-code them.
    .insert_header("apikey", std::env::var("SUPABASE_ANON_KEY")?);
let countries: Vec<Country> = client
    .from("countries")
    .auth(user_jwt)
    .select("*")
    .execute()
    .await?;
```

To send the JWT with every request of a client, use `.auth(user_jwt)` on
the client instead.

To get the user's JWT for each request, for example from a session that
renews it, pass an async callback. When PostgREST rejects the token as
invalid or expired, the callback is asked once more for a new token:

```rust
let session = Arc::new(session);
let client = Postgrest::new("https://your.supabase.endpoint/rest/v1")
    .insert_header("apikey", std::env::var("SUPABASE_ANON_KEY")?)
    .access_token(move || {
        let session = Arc::clone(&session);
        async move { session.access_token().await }
    });
```

`.timeout(Duration::from_secs(10))` sets a timeout for every request, also on
wasm32. A `GET` or `HEAD` request that fails with a network error or a `503`
is retried, at most 4 attempts in all; `.retry(false)` turns this off. The
timeout covers the whole request, retries and their waits included. For other HTTP client settings (proxies, TLS), pass your own client
with `Postgrest::with_client(url, client)`. `postgrest::reqwest` is the
reqwest version this crate uses.

### Building queries

`.from()` and `.rpc()` start a query builder. `execute()` sends it and
deserializes the JSON response into the type you ask for: `Vec<T>` for rows,
`T` with `.single()`.

`.from()` gives only the verbs: `select`, `insert`, `upsert`, `update` and
`delete` (and `auth` and `retry`). The filters and the other methods come
after the verb, and each verb has only the ones that PostgREST applies to
it. A filter on an insert, or `ignore_duplicates` on an update, does not
compile. The [`phase`](https://docs.rs/postgrest/latest/postgrest/phase/)
module lists which verb has which methods.

Writing rows from your own type:

```rust
use serde::Serialize;

#[derive(Serialize)]
struct NewCountry<'a> {
    name: &'a str,
}

let inserted: Vec<Country> = client
    .from("countries")
    .insert(&[NewCountry { name: "Germany" }])
    .select("*") // A write returns rows only with `select`.
    .execute()
    .await?;

let updated: Vec<Country> = client
    .from("countries")
    .update(&serde_json::json!({ "name": "Deutschland" }))
    .eq("name", "Germany")
    .select("*")
    .execute()
    .await?;
```

Without `select`, PostgREST returns no rows. Execute the write as `()`:

```rust
client
    .from("countries")
    .delete()
    .eq("name", "Deutschland")
    .execute::<()>()
    .await?;
```

Finding one row: `.single()` fails unless exactly one row matches, and
`.maybe_single()` returns `None` when no row matches:

```rust
let country: Option<Country> = client
    .from("countries")
    .select("*")
    .eq("id", "1")
    .maybe_single()
    .execute()
    .await?;
```

Reading related rows: name the related table in `select`. PostgREST joins
it through the foreign key. `!inner` keeps only the rows that have a
related row, and a filter on `table.column` filters on the related rows:

```rust
#[derive(Deserialize)]
struct CountryWithCities {
    name: String,
    cities: Vec<City>, // a `City` struct with a `name` field
}

let countries: Vec<CountryWithCities> = client
    .from("countries")
    .select("name, cities!inner(name)")
    .eq("cities.name", "Berlin") // only the countries with a city named Berlin
    .execute()
    .await?;
```

Paginating with the total number of rows: `range` picks the rows, and
`exact_count` with `execute_with_count` returns the total. Past the last row,
PostgREST answers `416 Range Not Satisfiable` when a count is asked for, so
read that as an empty page:

```rust
use postgrest::{OrderOptions, http::StatusCode};

let result = client
    .from("countries")
    .select("*")
    .order("name", OrderOptions::default())
    .range(page * 10, page * 10 + 9)
    .exact_count()
    .execute_with_count::<Vec<Country>>()
    .await;
let (countries, total) = match result {
    Err(error) if error.api().map(|e| e.status) == Some(StatusCode::RANGE_NOT_SATISFIABLE) => {
        (Vec::new(), None)
    }
    result => result?,
};
```

Executing stored procedures:

```rust
let sum: i64 = client
    .rpc("add", &serde_json::json!({ "a": 1, "b": 2 }))
    .execute()
    .await?;
```

_Not enough filters_:

```rust
use postgrest::TextSearchOptions;

let countries: Vec<Country> = client
    .from("countries")
    .select("*")
    .eq("name", "New Zealand")                        // You can filter for equality...
    .gt("id", 20)
    .lt("id", 20)
    .gte("id", 20)
    .lte("id", 20)
    .like("name", "%United%")                         // ...do pattern matching...
    .ilike("name", "%United%")
    .is("name", "null")
    .in_("name", vec!["China", "France"])
    .neq("name", "China")
    .text_search("phrase", "The Fat Cats",            // ...do full text search...
        TextSearchOptions::default().websearch().config("english"))
    .contains("languages", ["en", "de"])              // a list is quoted for you
    .contained_by("languages", ["en", "de", "fr"])
    .overlaps("population_range", "[100,500)")
    .range_lt("population_range", "[100,500)")        // ...and range operations!
    .range_gt("population_range", "[100,500)")        // Find out more about the filters at:
    .range_gte("population_range", "[100,500)")       // https://postgrest.org/en/stable/api.html#operators
    .range_lte("population_range", "[100,500)")
    .range_adjacent("population_range", "[100,500)")
    .select("*")
    .execute()
    .await?;
```

### Exact numbers

PostgREST sends a `numeric` column as a JSON number. By default serde_json
reads it as an `f64`, which loses digits: money needs an exact type. Turn on
serde_json's `arbitrary_precision` feature, for example through
[rust_decimal](https://docs.rs/rust_decimal)'s
`serde-with-arbitrary-precision` feature, and read the column as a
`Decimal`. The feature changes serde_json for the whole build; postgrest-rs
works with it, and CI runs its tests with it on.

```toml
rust_decimal = { version = "1", features = ["serde-with-arbitrary-precision"] }
```

```rust
#[derive(Deserialize)]
struct Expense {
    amount: rust_decimal::Decimal,
}
```

### JSON strings and raw responses

The typed methods have string forms: `insert_raw`, `upsert_raw`,
`update_raw` and `rpc_raw` take the body as a JSON string. `execute_raw()`
returns the response to read yourself, for example with `.csv()`:

```rust
let csv = client
    .from("countries")
    .select("*")
    .csv()
    .execute_raw()
    .await?
    .text()
    .await?;
```

### Without Tokio or with another HTTP client

`execute()` sends the request with reqwest, which needs a Tokio runtime. To
send it another way, for example from a game engine, `into_http()` gives a
plain `http::Request` and a `Decoder`. The decoder reads the response with
the same results and errors as `execute()`. Your client must return 4xx and
5xx responses as responses, not as errors, so the decoder can read
PostgREST's error:

```rust
let (request, decoder) = client
    .from("countries")
    .select("*")
    .into_http()?;
// Send `request` with any HTTP client, for example ureq, and read the
// whole body into an `http::Response<Vec<u8>>`.
let countries: Vec<Country> = decoder.decode(&response)?;
```

### Errors

`execute()` and `execute_raw()` return an error for a non-2xx response:
`postgrest::Error::Api`, with PostgREST's `code`, `message`, `details` and
`hint`. Use `send()` to get the response as it is, whatever its status.

`error.code()` returns the PostgreSQL or PostgREST code, and
`postgrest::codes` names the common ones:

```rust
use postgrest::codes;

match client.from("users").insert(&user).execute::<()>().await {
    Err(error) if error.code() == Some(codes::UNIQUE_VIOLATION) => println!("taken"),
    result => result?,
}
```

Check out the [API docs](https://docs.rs/postgrest) for more info!

## Features

| Feature | Default | What it does |
| --- | --- | --- |
| `rustls` | yes | TLS with rustls and the aws-lc-rs crypto provider. |
| `native-tls` | no | TLS with the platform's library (OpenSSL, Security.framework or SChannel). |

With both, reqwest uses native-tls. Without either, only `http` URLs work. On
wasm32, `fetch` does TLS, and these features change nothing. To use
`native-tls` only, turn off the default:

```toml
postgrest = { version = "2.0", default-features = false, features = ["native-tls"] }
```

Other reqwest features, such as `http2`, `charset` or `native-tls-vendored`,
can be turned on in your own `Cargo.toml`. Cargo adds
them to the reqwest that this crate uses:

```toml
reqwest = { version = "0.13", default-features = false, features = ["http2"] }
```

## WebAssembly

The crate builds for `wasm32-unknown-unknown`. There, reqwest sends requests
with the JavaScript `fetch`, so no Tokio runtime is needed and this crate's
API is the same, except that `RequestError::is_connect()` is always `false`.
reqwest's own client has fewer options there: no timeout, proxy or TLS
settings on its `ClientBuilder`. In a browser, the server's CORS rules apply.

`fetch` follows redirects itself, also to another origin, before reqwest sees
them. Elsewhere, the client of `Postgrest::new` follows a redirect only within
the origin (scheme, host and port) of the request, and returns a redirect to
another origin as an error. With `fetch` it cannot, so point the client at the
final URL of your PostgREST.

## Minimum supported Rust version

The MSRV is Rust 1.85 (`rust-version` in `Cargo.toml`), the minimum of
reqwest 0.13. CI builds the crate and runs the unit tests on it.

The MSRV goes up only in a minor release, never in a patch release, and only
to a Rust version released at least 6 months before. Raising it is not a
breaking change. A commit that raises it must be a `feat:` commit, so that the
release tooling makes a minor release.

## Supported PostgREST versions

CI runs the integration tests against PostgREST v10.1.2 (the oldest supported
version), v14.18 (what Supabase runs today) and v16.8 (the latest release).
Versions in between are expected to work.

## Default branch: `main`

The default branch moved from `master` to `main`
([#79](https://github.com/supabase-community/postgrest-rs/issues/79)).
`master` is kept as a read-only mirror of `main`, so git dependencies with
`branch = "master"` still get the latest commit until some time after the
2.0.0 release. Switch to `branch = "main"`.

To update a local clone:

```sh
git branch -m master main
git fetch origin
git branch -u origin/main main
git remote set-head origin -a
```

If you already have a local `main`, run `git switch main && git branch -D master`
instead of the first command.

## Contributing

Contributions are welcome! There might be some features you want in, or some
unclear documentation, or a bug—either way, feel free to create an issue, and
we'll work it out!

See [CONTRIBUTING.md](CONTRIBUTING.md) for how to run the tests and write
commit messages, and [SECURITY.md](SECURITY.md) to report a vulnerability.

Boring stuff below.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as below, without any additional terms or conditions.

## License

Licensed under either of

-   Apache License, Version 2.0, ([LICENSE-APACHE](LICENSE-APACHE) or
    https://www.apache.org/licenses/LICENSE-2.0)
-   MIT license ([LICENSE-MIT](LICENSE-MIT) or https://opensource.org/licenses/MIT)

at your option.

---

![](https://camo.githubusercontent.com/f266fbf746ee25b75480696176e356b84688f1e9/68747470733a2f2f67697463646e2e78797a2f7265706f2f73757061626173652f6d6f6e6f7265706f2f6d61737465722f7765622f7374617469632f77617463682d7265706f2e676966)
