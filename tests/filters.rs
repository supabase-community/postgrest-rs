//! The range, array and full-text filters, against the users of `tests/db`
//! (`age_range int4range`, `catchphrase tsvector`).

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{REST_URL, postgrest_major};
use postgrest::{Builder, OrderOptions, Postgrest, TextSearchOptions, phase::Select};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct User {
    username: String,
}

/// The users of `tests/db/01-dummy-data.sql`. Other tests add users while
/// these run, so the filters apply only to these.
const SEED_USERS: [&str; 5] = [
    "awailas",
    "dragarcia",
    "ihave.special,c:haracter(s)",
    "kiwicopple",
    "supabot",
];

/// The seed usernames that `filter` keeps, in order. Each assertion uses a
/// value for which a swapped operator keeps other rows.
async fn usernames(filter: impl FnOnce(Builder<Select>) -> Builder<Select>) -> Vec<String> {
    let users = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .in_("username", SEED_USERS)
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

#[derive(Deserialize)]
struct Tagged {
    name: String,
}

/// The names of the `tagged` rows that `filter` keeps, in order. Their tags
/// are `{a,b}` (plain), `{"a,b"}` (comma), `{"work}"}` (brace) and
/// `{"say \"hi\""}` (quote).
async fn tagged(filter: impl FnOnce(Builder<Select>) -> Builder<Select>) -> Vec<String> {
    let rows = Postgrest::new(REST_URL)
        .from("tagged")
        .select("name")
        .order("name", OrderOptions::default());
    let rows: Vec<Tagged> = filter(rows).execute().await.expect("the filter works");
    rows.into_iter().map(|row| row.name).collect()
}

/// A list of elements is quoted, so a comma, a brace or a quote in a tag
/// matches that one tag. As a raw literal, `{a,b}` is two tags.
#[tokio::test]
async fn array_filters_take_a_list_of_elements() {
    assert_eq!(tagged(|b| b.contains("tags", ["a,b"])).await, ["comma"]);
    assert_eq!(tagged(|b| b.contains("tags", "{a,b}")).await, ["plain"]);
    assert_eq!(tagged(|b| b.contains("tags", ["work}"])).await, ["brace"]);
    assert_eq!(
        tagged(|b| b.contains("tags", vec![r#"say "hi""#.to_string()])).await,
        ["quote"]
    );
    assert_eq!(
        tagged(|b| b.contained_by("tags", ["a", "b", "a,b"])).await,
        ["comma", "plain"]
    );
    let tags = vec!["work}".to_string(), "b".to_string()];
    assert_eq!(
        tagged(|b| b.overlaps("tags", &tags)).await,
        ["brace", "plain"]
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

#[tokio::test]
async fn not_in_keeps_the_other_rows() {
    assert_eq!(
        usernames(|b| b.not_in("username", ["supabot", "ihave.special,c:haracter(s)"])).await,
        ["awailas", "dragarcia", "kiwicopple"]
    );
}

#[tokio::test]
async fn regex_filters_match_case_sensitively_or_not() {
    assert_eq!(
        usernames(|b| b.regex("username", "^[ak]")).await,
        ["awailas", "kiwicopple"]
    );
    assert!(usernames(|b| b.regex("username", "^[AK]")).await.is_empty());
    assert_eq!(
        usernames(|b| b.regex_icase("username", "^[AK]")).await,
        ["awailas", "kiwicopple"]
    );
}

/// `like(any)`, `like(all)` and `isdistinct` need PostgREST 11.
#[tokio::test]
async fn pattern_quantifiers_match_any_or_all_patterns() {
    if postgrest_major().await < 11 {
        return;
    }
    // A pattern with `,` and `()` goes in quotes.
    assert_eq!(
        usernames(|b| b.like_any("username", ["%bot", "ihave.special,c:haracter(s)"])).await,
        [AT_20[1], "supabot"]
    );
    assert_eq!(
        usernames(|b| b.like_all("username", ["%a%", "%r%"])).await,
        [AT_20[0], AT_20[1]]
    );
    assert!(
        usernames(|b| b.like_any("username", ["%BOT"]))
            .await
            .is_empty()
    );
    assert_eq!(
        usernames(|b| b.ilike_any("username", ["%BOT"])).await,
        ["supabot"]
    );
    assert_eq!(
        usernames(|b| b.ilike_all("username", ["%A%", "%R%"])).await,
        [AT_20[0], AT_20[1]]
    );
}

/// Unlike `neq`, `is_distinct` keeps a row whose value is `null`.
#[tokio::test]
async fn is_distinct_keeps_null_and_other_values() -> postgrest::Result<()> {
    if postgrest_major().await < 11 {
        return Ok(());
    }
    let client = Postgrest::new(REST_URL);
    let prefix = "is-distinct-";
    client
        .from("users")
        .delete()
        .like("username", format!("{prefix}%"))
        .execute::<()>()
        .await?;
    client
        .from("users")
        .insert(&json!([
            {"username": "is-distinct-null", "status": null},
            {"username": "is-distinct-offline", "status": "OFFLINE"},
            {"username": "is-distinct-online", "status": "ONLINE"},
        ]))
        .execute::<()>()
        .await?;

    let rows: Vec<User> = client
        .from("users")
        .select("username")
        .like("username", format!("{prefix}%"))
        .is_distinct("status", "ONLINE")
        .order("username", OrderOptions::default())
        .execute()
        .await?;
    client
        .from("users")
        .delete()
        .like("username", format!("{prefix}%"))
        .execute::<()>()
        .await?;

    let names: Vec<_> = rows.iter().map(|user| user.username.as_str()).collect();
    assert_eq!(names, ["is-distinct-null", "is-distinct-offline"]);
    Ok(())
}

/// `referenced_or` filters the embedded rows, not the main rows.
#[tokio::test]
async fn referenced_or_filters_the_embedded_rows() {
    #[derive(Deserialize)]
    struct Author {
        messages: Vec<Message>,
    }
    #[derive(Deserialize)]
    struct Message {
        message: String,
    }

    let author: Author = Postgrest::new(REST_URL)
        .from("users")
        .select("messages(message)")
        .eq("username", "supabot")
        .referenced_or("messages", "message.like.Hello*,message.eq.none")
        .single()
        .execute()
        .await
        .unwrap();

    let messages: Vec<_> = author.messages.iter().map(|m| m.message.as_str()).collect();
    assert_eq!(messages, ["Hello World 👋"]);
}

/// The ids of the seed messages (1 and 2) that `filter` keeps, in order.
async fn message_ids(filter: impl FnOnce(Builder<Select>) -> Builder<Select>) -> Vec<i64> {
    #[derive(Deserialize)]
    struct Message {
        id: i64,
    }
    let messages = Postgrest::new(REST_URL)
        .from("messages")
        .select("id")
        .lte("id", 2)
        .order("id", OrderOptions::default());
    let messages: Vec<Message> = filter(messages).execute().await.expect("the filter works");
    messages.into_iter().map(|message| message.id).collect()
}

/// Against PostgREST: a filter value can be a number, not only a string.
#[tokio::test]
async fn filter_values_take_numbers() {
    assert_eq!(message_ids(|q| q.eq("id", 2)).await, [2]);
    assert_eq!(message_ids(|q| q.neq("id", 2_i64)).await, [1]);
    assert_eq!(message_ids(|q| q.gt("id", 1_u32)).await, [2]);
    assert_eq!(message_ids(|q| q.in_("id", [1, 2])).await, [1, 2]);
    assert_eq!(message_ids(|q| q.not_in("id", [1])).await, [2]);
    assert_eq!(message_ids(|q| q.not("id", "eq", 1)).await, [2]);
    assert_eq!(
        message_ids(|q| q.match_([("id", 1), ("channel_id", 1)])).await,
        [1]
    );
}
