//! The range, array and full-text filters, against the users of `tests/db`
//! (`age_range int4range`, `catchphrase tsvector`).

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::REST_URL;
use postgrest::{Builder, OrderOptions, Postgrest, TextSearchOptions};
use serde::Deserialize;

#[derive(Deserialize)]
struct User {
    username: String,
}

/// The usernames that `filter` keeps, in order. Each assertion uses a value
/// for which a swapped operator keeps other rows.
async fn usernames(filter: impl FnOnce(Builder) -> Builder) -> Vec<String> {
    let users = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .order("username", OrderOptions::default());
    let users: Vec<User> = filter(users).execute().await.expect("the filter works");
    users.into_iter().map(|user| user.username).collect()
}

const AT_20: [&str; 2] = ["dragarcia", "ihave.special,c:haracter(s)"];

#[tokio::test]
async fn range_filters_take_any_range_literal() {
    assert_eq!(
        usernames(|b| b.range_lt("age_range", "[20,30)")).await,
        ["supabot"]
    );
    assert_eq!(
        usernames(|b| b.range_gt("age_range", "[1,20)")).await,
        ["awailas", AT_20[0], AT_20[1], "kiwicopple"]
    );
    assert_eq!(
        usernames(|b| b.range_gte("age_range", "[25,26]")).await,
        ["awailas", "kiwicopple"]
    );
    assert_eq!(
        usernames(|b| b.range_lte("age_range", "(,2)")).await,
        ["supabot"]
    );
}

/// `[2,20)` touches `[1,2)` and `[20,30)`: a bound that the old
/// `(i64, i64)` API, which always sent `(a,b)`, could not express.
#[tokio::test]
async fn range_adjacent_uses_the_given_bounds() {
    assert_eq!(
        usernames(|b| b.range_adjacent("age_range", "[2,20)")).await,
        [AT_20[0], AT_20[1], "supabot"]
    );
}

#[tokio::test]
async fn contains_contained_by_and_overlaps() {
    assert_eq!(
        usernames(|b| b.contains("age_range", "[26,32)")).await,
        ["awailas", "kiwicopple"]
    );
    assert_eq!(
        usernames(|b| b.contained_by("age_range", "[0,30)")).await,
        [AT_20[0], AT_20[1], "supabot"]
    );
    assert_eq!(
        usernames(|b| b.overlaps("age_range", "[29,40)")).await,
        ["awailas", AT_20[0], AT_20[1], "kiwicopple"]
    );
}

#[tokio::test]
async fn text_search_types() {
    let search = |query, options| usernames(move |b| b.text_search("catchphrase", query, options));
    // to_tsquery reads `|` as or; plainto_tsquery would not.
    assert_eq!(
        search("fat | bat", TextSearchOptions::default()).await,
        ["awailas", AT_20[0], AT_20[1], "kiwicopple", "supabot"]
    );
    assert_eq!(
        search("fat cat", TextSearchOptions::default().plain()).await,
        ["supabot"]
    );
    assert_eq!(
        search("fat -cat", TextSearchOptions::default().websearch()).await,
        [AT_20[0], AT_20[1]]
    );
    assert_eq!(
        search(
            "fat cat",
            TextSearchOptions::default().plain().config("simple")
        )
        .await,
        ["supabot"]
    );
}
