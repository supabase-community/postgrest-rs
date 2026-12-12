# postgrest-rs

[![Build](https://github.com/supabase-community/postgrest-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/supabase-community/postgrest-rs/actions/workflows/ci.yml)
[![Crate](https://img.shields.io/crates/v/postgrest.svg)](https://crates.io/crates/postgrest)
[![API](https://docs.rs/postgrest/badge.svg)](https://docs.rs/postgrest)
[![License: Apache-2.0 OR MIT](https://img.shields.io/crates/l/postgrest.svg)](#license)

[PostgREST](https://postgrest.org/) client-side library 🦀. This library provides an ORM interface to PostgREST.

## Usage

Add this to your `Cargo.toml`:

```toml
[dependencies]
postgrest = "1.0"
```

Simple example:

```rust
use postgrest::Postgrest;

let client = Postgrest::new("https://your.postgrest.endpoint");
let resp = client
    .from("your_table")
    .select("*")
    .execute()
    .await?;
let body = resp
    .text()
    .await?;
```

Simple example with JWT auth

```rust
use postgrest::Postgrest;

let client = Postgrest::new("https://your.postgrest.endpoint");
let resp = client
    .from("your_table")
    .auth("VerySensitiveJWTValueAsStringOrStr")
    .select("*")
    .execute()
    .await?;
let body = resp
    .text()
    .await?;
```

Simplified example using a custom header (e.g. for API gateway authentication with Supabase).

```rust
use postgrest::Postgrest;

let client = Postgrest::new("https://your.supabase.endpoint/rest/v1")
    .insert_header("apikey", "ExampleAPIKeyValue"); // EXAMPLE ONLY!
// Don't actually hard code this value, that's really bad. Use environment
// variables like with the dotenv(https://crates.io/crates/dotenv) crate to inject
let resp = client
    .from("your_table")
    .select("*")
    .execute()
    .await?;
let body = resp
    .text()
    .await?;
```

**Secure** example with authenticated API gateway using the dotenv crate to correctly retrieve sensitive values.

```rust
use postgrest::Postgrest;
use dotenv;

dotenv::dotenv().ok();

let client = Postgrest::new("https://your.supabase.endpoint/rest/v1")
    .insert_header(
        "apikey",
        dotenv::var("SUPABASE_PUBLIC_API_KEY").unwrap())
let resp = client
    .from("your_table")
    .select("*")
    .execute()
    .await?;
let body = resp
    .text()
    .await?;
```

if you have RLS enabled you're required to add an extra header for this libary to  function correctly.

```rust
use postgrest::Postgrest;
use dotenv;

dotenv::dotenv().ok();

let client = Postgrest::new("https://your.supabase.endpoint/rest/v1/")
    .insert_header(
        "apikey",
        dotenv::var("SUPABASE_PUBLIC_API_KEY").unwrap())
    .insert_header("Authorization", format!("Bearer {}", SERVICE_KEY));

let resp = client
    .from("your_table")
    .select("*")
    .execute()
    .await?;
let body = resp
    .text()
    .await?;
```

### Building Queries

These examples assume you've already initialized the client.  The methods `.from()` and `.rpc()` initalizes the query builder inside the client.

Using filters:

```rust
let resp = client
    .from("your_table")
    .eq("country", "Germany")
    .gte("id", "20")
    .select("*")
    .execute()
    .await?;
```

Updating a table:

```rust
let resp = client
    .from("your_table")
    .eq("username", "soedirgo")
    .update("{\"organization\": \"supabase\"}")
    .execute()
    .await?;
```

Executing stored procedures:

```rust
let resp = client
    .rpc("add", "{\"a\": 1, \"b\": 2}")
    .execute()
    .await?;
```

_Not enough filters_:

```rust
let resp = client
    .from("countries")
    .eq("name", "New Zealand")                        // You can filter for equality...
    .gt("id", "20")
    .lt("id", "20")
    .gte("id", "20")
    .lte("id", "20")
    .like("name", "%United%")                         // ...do pattern matching...
    .ilike("name", "%United%")
    .is("name", "null")
    .in_("name", vec!["China", "France"])
    .neq("name", "China")
    .fts("phrase", "The Fat Cats", Some("english"))   // ...do full text search...
    .plfts("phrase", "The Fat Cats", None)
    .phfts("phrase", "The Fat Cats", Some("english"))
    .wfts("phrase", "The Fat Cats", None)
    .cs("countries", "(10,20)")
    .cd("countries", "(10,20)")
    .ov("population_range", "(100,500)")
    .sl("population_range", (100, 500))               // ...and range operations!
    .sr("population_range", (100, 500))               // Find out more about the filters at:
    .nxl("population_range", (100, 500))              // https://postgrest.org/en/stable/api.html#operators
    .nxr("population_range", (100, 500))
    .adj("population_range", (100, 500))
    .select("*")
    .execute()
    .await?;
```

### Errors

`execute()` returns an error for a non-2xx response:
`PostgrestError::Api` with PostgREST's `code`, `message`, `details` and
`hint`. Use `send()` to get the response as it is, whatever its status.

```rust
use postgrest::{Postgrest, PostgrestError};

let result = client
    .from("users")
    .eq("username", "nobody")
    .single()
    .execute()
    .await;
match result {
    Ok(resp) => println!("{}", resp.text().await?),
    Err(PostgrestError::Api(error)) if error.code.as_deref() == Some("PGRST116") => {
        println!("no such user")
    }
    Err(error) => return Err(error.into()),
}
```

Check out the [API docs](https://docs.rs/postgrest) for more info!

### Typed requests and responses with serde

Turn on the `serde` feature:

```toml
[dependencies]
postgrest = { version = "1.0", features = ["serde"] }
```

```rust
use postgrest::Postgrest;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct NewUser<'a> { username: &'a str }

#[derive(Deserialize)]
struct User { username: String }

let client = Postgrest::new("https://your.postgrest.endpoint");

// Serialize the body with serde.
let inserted: Vec<User> = client
    .from("users")
    .insert_json(&[NewUser { username: "soedirgo" }])?
    .execute_json()
    .await?;

// Non-2xx responses become `PostgrestError::Api` with PostgREST's
// `code`, `message`, `details` and `hint`.
let user: User = client
    .from("users")
    .eq("username", "soedirgo")
    .single()
    .execute_json()
    .await?;
```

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

The default branch moves from `master` to `main`
([#79](https://github.com/supabase-community/postgrest-rs/issues/79)). After the move,
`master` is kept as a read-only mirror of `main`, so git dependencies with
`branch = "master"` still get the latest commit until some time after the
2.0.0 release. Switch to `branch = "main"`.

To update a local clone after the move:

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
