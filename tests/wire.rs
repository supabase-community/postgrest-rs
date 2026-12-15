//! Wire-level tests: each public builder method, checked on the HTTP request
//! that reaches a mock server (method, path, query, headers and body).
//!
//! The integration tests in `client.rs` need a running PostgREST; these do not.

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{header, server_responding};

use std::time::Duration;

use serde::{Deserialize, Serialize};

use postgrest::{
    Builder, ExplainOptions, OrderOptions, PlanFormat, Postgrest, Returning, TextSearchOptions,
    phase::{Format, Operation, Rpc, RpcGet, Select},
};
use reqwest::{Client, header::HeaderMap};
use wiremock::{MockServer, Request, ResponseTemplate};

/// A builder method that takes no arguments, such as `Builder::csv`.
type Modifier = fn(Builder<Select>) -> Builder<Select>;

/// Starts a mock server that answers every request with `200 []`.
async fn server() -> MockServer {
    server_with_body("[]").await
}

/// Starts a mock server that answers every request with `200 <body>`.
async fn server_with_body(body: &str) -> MockServer {
    server_responding(ResponseTemplate::new(200).set_body_string(body)).await
}

/// Returns the one request the server received.
async fn received(server: &MockServer) -> Request {
    let mut requests = server.received_requests().await.expect("recording is on");
    assert_eq!(requests.len(), 1, "requests received");
    requests.pop().unwrap()
}

/// Sends the request that `make` builds from a client for the mock server,
/// and returns it as the server received it.
async fn sent<Op: Operation, F: Format>(make: impl FnOnce(Postgrest) -> Builder<Op, F>) -> Request {
    sent_with(Client::new(), make).await
}

/// Like [`sent`], with a client that sends through `http`.
async fn sent_with<Op: Operation, F: Format>(
    http: Client,
    make: impl FnOnce(Postgrest) -> Builder<Op, F>,
) -> Request {
    let server = server().await;
    make(Postgrest::with_client(server.uri(), http))
        .send()
        .await
        .expect("request is sent");
    received(&server).await
}

/// Checks the decoded query pairs, in order.
#[track_caller]
fn assert_query(request: &Request, expected: &[(&str, &str)]) {
    let actual: Vec<(String, String)> = request.url.query_pairs().into_owned().collect();
    let actual: Vec<(&str, &str)> = actual.iter().map(|(k, v)| (&**k, &**v)).collect();
    assert_eq!(actual, expected);
}

fn body(request: &Request) -> &str {
    std::str::from_utf8(&request.body).expect("UTF-8 body")
}

/// `url()` is the URL that the request is sent to, also with an access
/// token callback, which `url()` does not call.
#[tokio::test]
async fn url_is_the_url_that_is_sent() {
    let server = server().await;
    let client = Postgrest::new(server.uri())
        .access_token(|| async { Ok::<_, std::convert::Infallible>("token") });
    let table = client
        .from("users")
        .select("username")
        .eq("status", "ONLINE")
        .range(0, 9);
    assert_url_is_sent(&server, table).await;
    let maybe_single = client.from("users").select("*").maybe_single();
    assert_url_is_sent(&server, maybe_single).await;
    let rpc = client
        .rpc("add", &serde_json::json!({"a": 1, "b": 2}))
        .get();
    assert_url_is_sent(&server, rpc).await;
}

/// Sends `query` and checks that `url()` is the URL that was sent.
async fn assert_url_is_sent<Op: postgrest::phase::Operation>(
    server: &MockServer,
    query: postgrest::Builder<Op>,
) {
    let url = query.url().expect("the URL builds");
    query.send().await.expect("request is sent");
    let requests = server.received_requests().await.expect("recording is on");
    // wiremock records the host as `localhost`, so compare the rest.
    let sent = &requests.last().expect("a request").url;
    let sent = match sent.query() {
        Some(query) => format!("{}?{query}", sent.path()),
        None => sent.path().to_owned(),
    };
    assert_eq!(url.path_and_query().map(|p| p.as_str()), Some(&*sent));
    assert!(url.to_string().starts_with(&server.uri()), "{url}");
}

/// A bad header or a write body that fails to serialize does not go in the
/// URL, so `url()` still works.
#[test]
fn url_ignores_the_headers_and_a_write_body() {
    struct Unserializable;
    impl Serialize for Unserializable {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("no"))
        }
    }
    let client = Postgrest::new("http://localhost:3000").insert_header("apikey", "bad\nkey");
    let url = client.from("users").auth("tok\n").select("*").url();
    assert_eq!(
        url.unwrap().to_string(),
        "http://localhost:3000/users?select=*"
    );
    let url = client.from("users").insert(&Unserializable).url();
    assert_eq!(url.unwrap().to_string(), "http://localhost:3000/users");
}

/// `Response::json` does not check the status: an empty error body is
/// JSON `null`, not an empty list of rows.
#[tokio::test]
async fn response_json_does_not_read_an_empty_error_as_no_rows() {
    let server = server_responding(ResponseTemplate::new(500)).await;
    let response = Postgrest::new(server.uri())
        .from("users")
        .select("*")
        .send()
        .await
        .expect("request is sent");
    let rows = response.json::<Vec<serde_json::Value>>().await;
    assert!(
        matches!(rows, Err(postgrest::Error::Deserialize(_))),
        "{rows:?}"
    );
}

/// The answer of PostgREST v14 without `db-plan-enabled`, as the
/// `explain()` docs describe it.
#[tokio::test]
async fn explain_without_db_plan_enabled_is_pgrst107() {
    let body = r#"{"code":"PGRST107","details":null,"hint":null,"message":"None of these media types are available: application/vnd.pgrst.plan+json; for=\"application/json\""}"#;
    let server = server_responding(ResponseTemplate::new(406).set_body_string(body)).await;
    let result = Postgrest::new(server.uri())
        .from("users")
        .select("*")
        .explain()
        .execute::<serde_json::Value>()
        .await;
    let error = result.unwrap_err();
    let error = error.api().expect("an API error");
    assert_eq!(
        (error.status.as_u16(), error.code.as_deref()),
        (406, Some("PGRST107"))
    );
}

#[tokio::test]
async fn select_star_sends_a_get() {
    let request = sent(|client| client.from("users").select("*")).await;

    assert_eq!(request.method.as_str(), "GET");
    assert_eq!(request.url.path(), "/users");
    assert_eq!(request.url.query(), Some("select=*"));
    assert_eq!(header(&request, "accept"), Some("application/json"));
    for absent in [
        "content-type",
        "prefer",
        "accept-profile",
        "content-profile",
    ] {
        assert_eq!(header(&request, absent), None, "{absent}");
    }
    assert_eq!(body(&request), "");
}

#[tokio::test]
async fn from_percent_encodes_the_table_name() {
    let request = sent(|client| client.from("my table").select("*")).await;

    assert_eq!(request.url.path(), "/my%20table");
}

#[tokio::test]
async fn schema_sets_accept_profile_on_reads() {
    let request = sent(|client| client.schema("personal").from("users").select("*")).await;

    assert_eq!(header(&request, "accept-profile"), Some("personal"));
    assert_eq!(header(&request, "content-profile"), None);
}

#[tokio::test]
async fn schema_sets_content_profile_on_writes() {
    let request = sent(|client| client.schema("personal").from("users").delete()).await;

    assert_eq!(header(&request, "content-profile"), Some("personal"));
    assert_eq!(header(&request, "accept-profile"), None);
}

#[tokio::test]
async fn insert_header_and_auth_are_sent() {
    let request = sent(|client| {
        client
            .insert_header("apikey", "anon-key")
            .from("users")
            .auth("jwt")
            .select("*")
    })
    .await;

    assert_eq!(header(&request, "apikey"), Some("anon-key"));
    assert_eq!(header(&request, "authorization"), Some("Bearer jwt"));
}

#[tokio::test]
async fn read_modifiers_build_the_query() {
    let request = sent(|client| {
        client
            .from("users")
            .select("id,name")
            .order("id", OrderOptions::default())
            .order("name", OrderOptions::default().descending().nulls_first())
            .referenced_order("posts", "created_at", OrderOptions::default().nulls_last())
            .referenced_limit("posts", 5)
            .referenced_range("comments", 0, 2)
            .range(10, 19)
    })
    .await;

    assert_query(
        &request,
        &[
            ("select", "id,name"),
            ("order", "id.asc,name.desc.nullsfirst"),
            ("posts.order", "created_at.asc.nullslast"),
            ("posts.limit", "5"),
            ("comments.offset", "0"),
            ("comments.limit", "3"),
            ("offset", "10"),
            ("limit", "10"),
        ],
    );
}

#[tokio::test]
async fn limit_sets_the_limit() {
    let request = sent(|client| client.from("users").select("*").limit(3)).await;

    assert_query(&request, &[("select", "*"), ("limit", "3")]);
}

/// Row numbers are `u64` on every target, also above `u32::MAX`, which a
/// `usize` could not hold on wasm32.
#[tokio::test]
async fn row_numbers_are_u64() {
    let big = u64::from(u32::MAX) + 1;
    let request = sent(|client| client.from("users").select("*").range(big, big + 9)).await;

    assert_query(
        &request,
        &[("select", "*"), ("offset", "4294967296"), ("limit", "10")],
    );
}

/// `like` and `ilike` only read their pattern, so a shared `Arc<str>`
/// works; it has no `Into<String>`.
#[tokio::test]
async fn like_takes_any_str_pattern() {
    let pattern: std::sync::Arc<str> = "%son".into();
    let request = sent(|client| {
        client
            .from("users")
            .select("*")
            .like("name", &pattern)
            .ilike("name", pattern)
    })
    .await;

    assert_query(
        &request,
        &[
            ("select", "*"),
            ("name", "like.*son"),
            ("name", "ilike.*son"),
        ],
    );
}

#[tokio::test]
async fn filters_build_the_query() {
    let request = sent(|client| {
        client
            .from("users")
            .select("*")
            .not("status", "eq", "OFFLINE")
            .and("age.gte.18,age.lte.65")
            .or("id.eq.1,id.eq.2")
            .eq("name", "a&b=c")
            .neq("id", "1")
            .gt("id", "2")
            .gte("id", "3")
            .lt("id", "4")
            .lte("id", "5")
            .like("name", "%son")
            .ilike("name", "jo%")
            .is("data", "null")
            .in_("name", ["a", "b,c", "d\"e"])
            .contains("tags", "{a,b}")
            .contained_by("tags", "{a}")
            .range_lt("range", "[1,2)")
            .range_lt("day", "[2024-01-01,2024-02-01)")
            .range_gt("range", "(3,4]")
            .range_gte("range", "[5,6]")
            .range_lte("range", "(7,8)")
            .range_adjacent("range", "[9,10)")
            .overlaps("range", "[1,5)")
            .text_search(
                "text",
                "fat & cat",
                TextSearchOptions::default().config("english"),
            )
            .text_search("text", "fat cat", TextSearchOptions::default().plain())
            .text_search(
                "text",
                "fat cat",
                TextSearchOptions::default().phrase().config("english"),
            )
            .text_search(
                "text",
                "fat or cat",
                TextSearchOptions::default().websearch(),
            )
    })
    .await;

    assert_query(
        &request,
        &[
            ("select", "*"),
            ("status", "not.eq.OFFLINE"),
            ("and", "(age.gte.18,age.lte.65)"),
            ("or", "(id.eq.1,id.eq.2)"),
            ("name", "eq.a&b=c"),
            ("id", "neq.1"),
            ("id", "gt.2"),
            ("id", "gte.3"),
            ("id", "lt.4"),
            ("id", "lte.5"),
            ("name", "like.*son"),
            ("name", "ilike.jo*"),
            ("data", "is.null"),
            ("name", r#"in.(a,"b,c","d\"e")"#),
            ("tags", "cs.{a,b}"),
            ("tags", "cd.{a}"),
            ("range", "sl.[1,2)"),
            ("day", "sl.[2024-01-01,2024-02-01)"),
            ("range", "sr.(3,4]"),
            ("range", "nxl.[5,6]"),
            ("range", "nxr.(7,8)"),
            ("range", "adj.[9,10)"),
            ("range", "ov.[1,5)"),
            ("text", "fts(english).fat & cat"),
            ("text", "plfts.fat cat"),
            ("text", "phfts(english).fat cat"),
            ("text", "wfts.fat or cat"),
        ],
    );
}

/// `contains`, `contained_by` and `overlaps` quote each element of a list,
/// as `in_` does. A string is still a raw literal.
#[tokio::test]
async fn array_filters_quote_the_elements_of_a_list() {
    let tags = vec!["a,b".to_string(), "work}".to_string()];
    let letters = ["x".to_string()];
    let request = sent(|client| {
        client
            .from("t")
            .select("*")
            .contains("tags", ["a,b", "work}", "say \"hi\"", "null", "plain"])
            .contains("tags", &tags)
            .contains("tags", tags.as_slice())
            .contains("tags", &letters)
            .contains("tags", letters)
            .contained_by("tags", vec![1, 2])
            .overlaps("tags", tags.clone())
            .overlaps("tags", Vec::<String>::new())
            .contains("tags", "{a,b}")
            .contains("data", String::from(r#"{"a":1}"#))
            .overlaps("range", std::borrow::Cow::Borrowed("[1,5)"))
            .overlaps("range", std::sync::Arc::<str>::from("[2,3)"))
    })
    .await;
    assert_query(
        &request,
        &[
            ("select", "*"),
            ("tags", r#"cs.{"a,b","work}","say \"hi\"","null",plain}"#),
            ("tags", r#"cs.{"a,b","work}"}"#),
            ("tags", r#"cs.{"a,b","work}"}"#),
            ("tags", "cs.{x}"),
            ("tags", "cs.{x}"),
            ("tags", "cd.{1,2}"),
            ("tags", r#"ov.{"a,b","work}"}"#),
            ("tags", "ov.{}"),
            ("tags", "cs.{a,b}"),
            ("data", r#"cs.{"a":1}"#),
            ("range", "ov.[1,5)"),
            ("range", "ov.[2,3)"),
        ],
    );
}

#[tokio::test]
async fn reserved_characters_in_values_are_percent_encoded() {
    let request = sent(|client| client.from("users").select("*").eq("name", "a&b=c#d+e f")).await;

    assert_eq!(
        request.url.query(),
        Some("select=*&name=eq.a%26b%3Dc%23d%2Be+f")
    );
}

/// A filter value is any `Display` type: a number, a bool or a string.
#[tokio::test]
async fn filter_values_take_any_display_type() {
    let request = sent(|client| {
        client
            .from("t")
            .select("*")
            .eq("a", 42)
            .neq("b", true)
            .gt("c", 1.5)
            .gte("d", -1)
            .lt("e", 7u8)
            .lte("f", String::from("z"))
            .is("g", false)
            .is_distinct("h", 0)
            .in_("i", [1, 2])
            .not_in("j", vec![3])
            .not("k", "eq", 4)
            .filter("l", "eq", 5)
            .match_([("m", 6)])
    })
    .await;

    assert_query(
        &request,
        &[
            ("select", "*"),
            ("a", "eq.42"),
            ("b", "neq.true"),
            ("c", "gt.1.5"),
            ("d", "gte.-1"),
            ("e", "lt.7"),
            ("f", "lte.z"),
            ("g", "is.false"),
            ("h", "isdistinct.0"),
            ("i", "in.(1,2)"),
            ("j", "not.in.(3)"),
            ("k", "not.eq.4"),
            ("l", "eq.5"),
            ("m", "eq.6"),
        ],
    );
}

#[tokio::test]
async fn insert_posts_the_body() {
    let request = sent(|client| client.from("users").insert_raw(r#"{"id":1}"#)).await;

    assert_eq!(request.method.as_str(), "POST");
    assert_eq!(header(&request, "content-type"), Some("application/json"));
    assert_eq!(header(&request, "prefer"), None);
    assert_eq!(body(&request), r#"{"id":1}"#);
}

#[tokio::test]
async fn upsert_merges_duplicates_on_conflict() {
    let request = sent(|client| {
        client
            .from("users")
            .upsert_raw(r#"{"id":1}"#)
            .on_conflict("id")
    })
    .await;

    assert_eq!(request.method.as_str(), "POST");
    assert_eq!(header(&request, "content-type"), Some("application/json"));
    assert_eq!(
        header(&request, "prefer"),
        Some("resolution=merge-duplicates")
    );
    assert_query(&request, &[("on_conflict", "id")]);
    assert_eq!(body(&request), r#"{"id":1}"#);
}

#[tokio::test]
async fn a_later_on_conflict_replaces_the_earlier_one() {
    let request = sent(|client| {
        client
            .from("users")
            .upsert_raw(r#"{"id":1}"#)
            .on_conflict("id")
            .on_conflict("name")
    })
    .await;

    assert_query(&request, &[("on_conflict", "name")]);
}

#[tokio::test]
async fn a_later_select_replaces_the_earlier_one() {
    let request = sent(|client| {
        client
            .from("users")
            .select("id")
            .eq("id", "1")
            .select("name")
    })
    .await;

    assert_query(&request, &[("select", "name"), ("id", "eq.1")]);
}

#[tokio::test]
async fn update_patches_the_body() {
    let request = sent(|client| client.from("users").update_raw(r#"{"a":2}"#).eq("id", "1")).await;

    assert_eq!(request.method.as_str(), "PATCH");
    assert_eq!(header(&request, "content-type"), Some("application/json"));
    assert_eq!(header(&request, "prefer"), None);
    assert_query(&request, &[("id", "eq.1")]);
    assert_eq!(body(&request), r#"{"a":2}"#);
}

#[tokio::test]
async fn delete_sends_a_delete() {
    let request = sent(|client| client.from("users").delete().eq("id", "1")).await;

    assert_eq!(request.method.as_str(), "DELETE");
    assert_eq!(header(&request, "prefer"), None);
    assert_query(&request, &[("id", "eq.1")]);
    assert_eq!(body(&request), "");
}

#[tokio::test]
async fn select_on_a_write_asks_for_the_rows() {
    let after = sent(|client| client.from("users").insert_raw("{}").select("id")).await;
    let before = sent(|client| client.from("users").insert_raw("{}").select("id")).await;
    for request in [after, before] {
        assert_eq!(header(&request, "prefer"), Some("return=representation"));
        assert_query(&request, &[("select", "id")]);
    }
}

#[tokio::test]
async fn returning_overrides_select() {
    let request = sent(|client| {
        client
            .from("users")
            .insert_raw("{}")
            .select("*")
            .returning(Returning::Minimal)
    })
    .await;

    assert_eq!(header(&request, "prefer"), Some("return=minimal"));
}

#[tokio::test]
async fn count_methods_set_prefer_count() {
    let cases: [(&str, Modifier); 3] = [
        ("exact", Builder::exact_count),
        ("planned", Builder::planned_count),
        ("estimated", Builder::estimated_count),
    ];
    for (count, make) in cases {
        let request = sent(|client| make(client.from("users").select("*"))).await;
        assert_eq!(
            header(&request, "prefer"),
            Some(format!("count={count}").as_str())
        );
    }
}

#[tokio::test]
async fn count_joins_the_other_prefer_parts() {
    let request = sent(|client| client.from("users").upsert_raw("{}").exact_count()).await;

    assert_eq!(
        header(&request, "prefer"),
        Some("resolution=merge-duplicates,count=exact")
    );
}

#[tokio::test]
async fn response_format_methods_set_accept() {
    let cases: [(&str, Modifier); 3] = [
        ("application/vnd.pgrst.object+json", Builder::single),
        ("application/geo+json", Builder::geojson),
        ("application/vnd.pgrst.plan+json", Builder::explain),
    ];
    for (accept, make) in cases {
        let request = sent(|client| make(client.from("users").select("*"))).await;
        assert_eq!(header(&request, "accept"), Some(accept));
    }
    let request = sent(|client| client.from("users").select("*").csv()).await;
    assert_eq!(header(&request, "accept"), Some("text/csv"));
}

#[tokio::test]
async fn explain_with_options_sets_accept() {
    let options = ExplainOptions::default()
        .format(PlanFormat::Text)
        .analyze(true)
        .verbose(true)
        .settings(true)
        .buffers(true)
        .wal(true)
        .for_media_type("text/csv");
    let request = sent(|client| {
        client
            .from("users")
            .select("*")
            .explain_with_options(options)
    })
    .await;

    assert_eq!(
        header(&request, "accept"),
        Some(
            r#"application/vnd.pgrst.plan+text; for="text/csv"; options=analyze|verbose|settings|buffers|wal"#
        )
    );
}

#[tokio::test]
async fn rpc_posts_the_params() {
    let request = sent(|client| client.rpc_raw("add", r#"{"a":1,"b":2}"#)).await;

    assert_eq!(request.method.as_str(), "POST");
    assert_eq!(request.url.path(), "/rpc/add");
    assert_eq!(header(&request, "content-type"), Some("application/json"));
    assert_eq!(header(&request, "prefer"), None);
    assert_eq!(body(&request), r#"{"a":1,"b":2}"#);
}

#[tokio::test]
async fn build_returns_the_reqwest_request() {
    let server = server().await;

    Postgrest::new(server.uri())
        .schema("personal")
        .insert_header("apikey", "anon-key")
        .rpc_raw("add", "{}")
        .build()
        .expect("request is built")
        .send()
        .await
        .expect("request is sent");
    let request = received(&server).await;

    assert_eq!(request.method.as_str(), "POST");
    assert_eq!(request.url.path(), "/rpc/add");
    assert_eq!(header(&request, "apikey"), Some("anon-key"));
    assert_eq!(header(&request, "content-profile"), Some("personal"));
    assert_eq!(body(&request), "{}");
}

#[tokio::test]
async fn with_client_sends_through_the_given_client() {
    let mut headers = HeaderMap::new();
    headers.insert("x-client", "custom".parse().unwrap());
    let http = Client::builder().default_headers(headers).build().unwrap();

    let request = sent_with(http, |client| client.from("users").select("*")).await;

    assert_eq!(header(&request, "x-client"), Some("custom"));
    assert_eq!(header(&request, "accept"), Some("application/json"));
}

#[tokio::test]
async fn with_client_timeout_applies() {
    let server =
        server_responding(ResponseTemplate::new(200).set_delay(Duration::from_secs(5))).await;
    let http = Client::builder()
        .timeout(Duration::from_millis(100))
        .build()
        .unwrap();

    let error = Postgrest::with_client(server.uri(), http)
        .from("users")
        .select("*")
        .send()
        .await
        .expect_err("the request times out");

    assert!(
        matches!(&error, postgrest::Error::Request(e) if e.is_timeout()),
        "{error:?}"
    );
}

#[tokio::test]
async fn execute_turns_an_error_status_into_an_api_error() {
    let body = r#"{"code":"23505","message":"duplicate key"}"#;
    let server = server_responding(ResponseTemplate::new(409).set_body_string(body)).await;

    let result = Postgrest::new(server.uri())
        .from("users")
        .insert_raw("{}")
        .execute_raw()
        .await;

    let error = result.unwrap_err();
    let error = error.api().expect("a PostgREST error");
    assert_eq!(error.status, 409);
    assert_eq!(error.code.as_deref(), Some("23505"));
    assert_eq!(error.body, body);
}

#[tokio::test]
async fn send_returns_an_error_status_as_a_response() {
    let server = server_responding(ResponseTemplate::new(409).set_body_string("{}")).await;

    let resp = Postgrest::new(server.uri())
        .from("users")
        .select("*")
        .send()
        .await
        .expect("request is sent");

    assert_eq!(resp.status(), 409);
}

#[derive(Serialize)]
struct NewUser {
    name: &'static str,
}

#[derive(Deserialize, Debug, PartialEq)]
struct User {
    name: String,
}

#[tokio::test]
async fn json_bodies_are_serialized() {
    let user = NewUser { name: "ann" };
    let cases = [
        (
            "POST",
            None,
            sent(|client| client.from("users").insert(&user)).await,
        ),
        (
            "POST",
            Some("resolution=merge-duplicates"),
            sent(|client| client.from("users").upsert(&user)).await,
        ),
        (
            "PATCH",
            None,
            sent(|client| client.from("users").update(&user)).await,
        ),
    ];
    for (method, prefer, request) in cases {
        assert_eq!(request.method.as_str(), method);
        assert_eq!(header(&request, "prefer"), prefer);
        assert_eq!(header(&request, "content-type"), Some("application/json"));
        assert_eq!(body(&request), r#"{"name":"ann"}"#);
    }
}

#[tokio::test]
async fn a_body_that_cannot_be_serialized_is_an_error_before_sending() {
    let server = server().await;
    // JSON object keys must be strings.
    let body = std::collections::BTreeMap::from([((1, 2), 3)]);

    let result = Postgrest::new(server.uri())
        .from("users")
        .insert(&body)
        .execute::<Vec<User>>()
        .await;

    assert!(
        matches!(result, Err(postgrest::Error::Serialize(_))),
        "{result:?}"
    );
    let requests = server.received_requests().await.expect("recording is on");
    assert!(requests.is_empty(), "nothing is sent");
}

#[tokio::test]
async fn a_string_body_is_an_error() {
    for make in [
        |c: Postgrest| c.from("users").insert(r#"[{"id":1}]"#).build(),
        |c: Postgrest| c.from("users").upsert(r#"{"id":1}"#).build(),
        |c: Postgrest| c.from("users").update(&String::from("{}")).build(),
        |c: Postgrest| c.rpc("add", r#"{"a":1}"#).build(),
    ] {
        let result = make(Postgrest::new("http://localhost:1"));
        let Err(postgrest::Error::Serialize(error)) = result else {
            panic!("expected a serialization error, got {result:?}");
        };
        assert!(error.to_string().contains("insert_raw"), "{error}");
    }
}

/// PostgREST takes a body that is not an object or an array as no rows,
/// and answers with a success.
#[tokio::test]
async fn a_scalar_body_is_an_error() {
    for make in [
        |c: Postgrest| c.from("users").insert(&None::<serde_json::Value>).build(),
        |c: Postgrest| c.from("users").upsert(&42).build(),
        |c: Postgrest| c.from("users").update(&true).build(),
        |c: Postgrest| c.rpc("add", &()).build(),
    ] {
        let result = make(Postgrest::new("http://localhost:1"));
        let Err(postgrest::Error::Serialize(error)) = result else {
            panic!("expected a serialization error, got {result:?}");
        };
        assert!(error.to_string().contains("object or an array"), "{error}");
    }
}

#[tokio::test]
async fn execute_reads_an_empty_body_as_null() {
    let server = server_with_body("").await;

    Postgrest::new(server.uri())
        .from("users")
        .delete()
        .execute::<()>()
        .await
        .expect("an empty body is ()");
}

#[tokio::test]
async fn rpc_serializes_the_params() {
    let request = sent(|client| client.rpc("add", &[1, 2])).await;

    assert_eq!(request.method.as_str(), "POST");
    assert_eq!(request.url.path(), "/rpc/add");
    assert_eq!(body(&request), "[1,2]");
}

#[tokio::test]
async fn execute_sends_the_request_and_parses_the_response() {
    let server = server_with_body(r#"[{"name":"ann"}]"#).await;

    let users: Vec<User> = Postgrest::new(server.uri())
        .from("users")
        .select("name")
        .execute()
        .await
        .unwrap();
    let request = received(&server).await;

    assert_eq!(users, [User { name: "ann".into() }]);
    assert_eq!(request.method.as_str(), "GET");
    assert_query(&request, &[("select", "name")]);
}

#[tokio::test]
async fn count_reads_the_total_of_content_range() {
    let cases = [
        (Some("0-24/3573"), Some(3573)),
        (Some("*/0"), Some(0)),
        (Some("0-24/*"), None),
        (None, None),
    ];
    for (content_range, expected) in cases {
        let mut response = ResponseTemplate::new(200);
        if let Some(value) = content_range {
            response = response.insert_header("Content-Range", value);
        }
        let server = server_responding(response).await;
        let resp = Postgrest::new(server.uri())
            .from("users")
            .select("*")
            .send()
            .await
            .expect("request is sent");
        assert_eq!(resp.count(), expected, "{content_range:?}");
    }
}

#[tokio::test]
async fn head_sends_a_head_request() {
    let request = sent(|client| client.from("users").select("*").exact_count().head()).await;
    assert_eq!(request.method.as_str(), "HEAD");
    assert_eq!(header(&request, "prefer"), Some("count=exact"));
}

#[tokio::test]
async fn execute_with_count_returns_the_rows_and_the_total() {
    let response = ResponseTemplate::new(200)
        .insert_header("Content-Range", "0-0/5")
        .set_body_string(r#"[{"id": 1}]"#);
    let server = server_responding(response).await;
    let client = Postgrest::new(server.uri());

    let (rows, total): (Vec<serde_json::Value>, _) = client
        .from("users")
        .select("*")
        .exact_count()
        .execute_with_count()
        .await
        .expect("rows");
    assert_eq!(rows, [serde_json::json!({"id": 1})]);
    assert_eq!(total, Some(5));

    let (row, total): (Option<serde_json::Value>, _) = client
        .from("users")
        .select("*")
        .exact_count()
        .maybe_single()
        .execute_with_count()
        .await
        .expect("one row");
    assert_eq!(row, Some(serde_json::json!({"id": 1})));
    assert_eq!(total, Some(5));
}

/// A function call is a read for `maybe_single`, whatever its method: it
/// keeps the usual `Accept`, and `limit=2` is enough to tell one row from
/// more.
#[tokio::test]
async fn maybe_single_on_a_function_call_keeps_the_json_accept() {
    let request = sent(|client| client.rpc("f", &serde_json::json!({"a": 1})).maybe_single()).await;

    assert_eq!(request.method.as_str(), "POST");
    assert_eq!(header(&request, "accept"), Some("application/json"));
    assert_query(&request, &[("limit", "2")]);
}

#[tokio::test]
async fn filter_and_match_build_the_query() {
    let request = sent(|client| {
        client
            .from("users")
            .select("*")
            .filter("status", "isdistinct", "ONLINE")
            .match_([("username", "supabot"), ("age", "3")])
    })
    .await;

    assert_query(
        &request,
        &[
            ("select", "*"),
            ("status", "isdistinct.ONLINE"),
            ("username", "eq.supabot"),
            ("age", "eq.3"),
        ],
    );
}

#[tokio::test]
async fn rpc_get_sends_the_params_in_the_query() {
    let request = sent(|client| {
        client
            .rpc(
                "users_with_status",
                &serde_json::json!({
                    "name": "a,b",
                    "limit_to": 3,
                    "active": true,
                    "equal": "equal.x",
                }),
            )
            .get()
            .eq("username", "supabot")
    })
    .await;

    assert_eq!(request.method.as_str(), "GET");
    assert!(request.body.is_empty());
    assert_query(
        &request,
        &[
            ("username", "eq.supabot"),
            ("active", "true"),
            ("equal", "equal.x"),
            ("limit_to", "3"),
            ("name", "a,b"),
        ],
    );
}

/// The cases of the rpc spec where an argument cannot travel as a query
/// param: the call is sent as the same POST as without `get()` or `head()`.
#[tokio::test]
async fn rpc_get_falls_back_to_post() {
    use serde_json::json;
    let cases = [
        json!({"select": "a"}),
        json!({"columns": "a"}),
        json!({"on_conflict": "a"}),
        json!({"order": "a"}),
        json!({"limit": 1}),
        json!({"offset": 1}),
        json!({"and": "a"}),
        json!({"or": "a"}),
        json!({"a.b": 1}),
        json!({"a": null}),
        json!({"a": [1, 2]}),
        json!({"a": {"b": 1}}),
        json!({"a": "eq.x"}),
        json!({"a": "not.available"}),
        json!({"a": "in.(1,2)"}),
        json!({"a": "isdistinct.x"}),
        json!({"a": "fts(english).cat"}),
        json!({"a": "like(any).{a*}"}),
    ];
    let reads: [fn(Builder<Rpc>) -> Builder<RpcGet>; 2] = [Builder::get, |b| b.head()];
    for params in cases {
        for read in reads {
            let request = sent(|client| read(client.rpc("f", &params))).await;
            assert_eq!(request.method.as_str(), "POST", "{params}");
            assert_eq!(request.url.query(), None, "{params}");
            assert_eq!(body(&request), params.to_string(), "{params}");
        }
    }
}

#[tokio::test]
async fn rpc_head_with_an_array_param_stays_post() {
    let server = server_with_body(r#"[{"x":1}]"#).await;
    let params = serde_json::json!({"a": [1]});
    let result = Postgrest::new(server.uri())
        .rpc("f", &params)
        .head()
        .execute::<()>()
        .await;
    assert!(result.is_ok(), "{result:?}");
    let request = received(&server).await;
    assert_eq!(request.method.as_str(), "POST");
    assert_eq!(body(&request), params.to_string());
}

#[tokio::test]
async fn head_sends_an_rpc_as_a_head_request() {
    let request = sent(|client| {
        client
            .rpc("get_status", &serde_json::json!({"name_param": "supabot"}))
            .exact_count()
            .head()
    })
    .await;
    assert_eq!(request.method.as_str(), "HEAD");
    assert_query(&request, &[("name_param", "supabot")]);
}
