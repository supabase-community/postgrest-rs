//! Wire-level tests: each public builder method, checked on the HTTP request
//! that reaches a mock server (method, path, query, headers and body).
//!
//! The integration tests in `client.rs` need a running PostgREST; these do not.

use postgrest::{Builder, ExplainOptions, PlanFormat, Postgrest};
use reqwest::{header::HeaderMap, Client};
use wiremock::{matchers::any, Mock, MockServer, Request, ResponseTemplate};

/// Starts a mock server that answers every request with `200 []`.
async fn server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_body_string("[]"))
        .mount(&server)
        .await;
    server
}

/// Returns the one request the server received.
async fn received(server: &MockServer) -> Request {
    let mut requests = server.received_requests().await.expect("recording is on");
    assert_eq!(requests.len(), 1, "requests received");
    requests.pop().unwrap()
}

/// Sends the request that `make` builds from a client for the mock server,
/// and returns it as the server received it.
async fn sent(make: impl FnOnce(Postgrest) -> Builder) -> Request {
    let server = server().await;
    make(Postgrest::new(server.uri()))
        .execute()
        .await
        .expect("request is sent");
    received(&server).await
}

/// The decoded query pairs, in order.
fn query(request: &Request) -> Vec<(String, String)> {
    request.url.query_pairs().into_owned().collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request
        .headers
        .get(name)
        .map(|value| value.to_str().expect("ASCII header"))
}

fn body(request: &Request) -> &str {
    std::str::from_utf8(&request.body).expect("UTF-8 body")
}

#[tokio::test]
async fn from_sends_a_plain_get() {
    let request = sent(|client| client.from("users")).await;

    assert_eq!(request.method.as_str(), "GET");
    assert_eq!(request.url.path(), "/users");
    assert_eq!(request.url.query(), None);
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
    let request = sent(|client| client.from("my table")).await;

    assert_eq!(request.url.path(), "/my%20table");
}

#[tokio::test]
async fn schema_sets_accept_profile_on_reads() {
    let request = sent(|client| client.schema("personal").from("users")).await;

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
            .order("id")
            .order_with_options("name", None::<&str>, false, true)
            .order_with_options("created_at", Some("posts"), true, false)
            .foreign_table_limit(5, "posts")
            .range(10, 19)
    })
    .await;

    assert_eq!(
        query(&request),
        pairs(&[
            ("select", "id,name"),
            ("order", "id,name.desc.nullsfirst"),
            ("posts.order", "created_at.asc.nullslast"),
            ("posts.limit", "5"),
            ("offset", "10"),
            ("limit", "10"),
        ])
    );
}

#[tokio::test]
async fn limit_sets_the_limit() {
    let request = sent(|client| client.from("users").limit(3)).await;

    assert_eq!(query(&request), pairs(&[("limit", "3")]));
}

#[tokio::test]
async fn filters_build_the_query() {
    let request = sent(|client| {
        client
            .from("users")
            .not("eq", "status", "OFFLINE")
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
            .cs("tags", "{a,b}")
            .cd("tags", "{a}")
            .sl("range", (1, 2))
            .sr("range", (3, 4))
            .nxl("range", (5, 6))
            .nxr("range", (7, 8))
            .adj("range", (9, 10))
            .ov("range", "[1,5)")
            .fts("text", "fat & cat", Some("english"))
            .plfts("text", "fat cat", None)
            .phfts("text", "fat cat", Some("english"))
            .wfts("text", "fat or cat", None)
    })
    .await;

    assert_eq!(
        query(&request),
        pairs(&[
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
            ("range", "sl.(1,2)"),
            ("range", "sr.(3,4)"),
            ("range", "nxl.(5,6)"),
            ("range", "nxr.(7,8)"),
            ("range", "adj.(9,10)"),
            ("range", "ov.[1,5)"),
            ("text", "fts(english).fat & cat"),
            ("text", "plfts.fat cat"),
            ("text", "phfts(english).fat cat"),
            ("text", "wfts.fat or cat"),
        ])
    );
}

#[tokio::test]
async fn reserved_characters_in_values_are_percent_encoded() {
    let request = sent(|client| client.from("users").eq("name", "a&b=c#d+e f")).await;

    assert_eq!(request.url.query(), Some("name=eq.a%26b%3Dc%23d%2Be+f"));
}

#[tokio::test]
async fn insert_posts_the_body() {
    let request = sent(|client| client.from("users").insert(r#"{"id":1}"#)).await;

    assert_eq!(request.method.as_str(), "POST");
    assert_eq!(header(&request, "content-type"), Some("application/json"));
    assert_eq!(header(&request, "prefer"), Some("return=representation"));
    assert_eq!(body(&request), r#"{"id":1}"#);
}

#[tokio::test]
async fn upsert_merges_duplicates_on_conflict() {
    let request = sent(|client| client.from("users").upsert(r#"{"id":1}"#).on_conflict("id")).await;

    assert_eq!(request.method.as_str(), "POST");
    assert_eq!(header(&request, "content-type"), Some("application/json"));
    assert_eq!(
        header(&request, "prefer"),
        Some("return=representation,resolution=merge-duplicates")
    );
    assert_eq!(query(&request), pairs(&[("on_conflict", "id")]));
    assert_eq!(body(&request), r#"{"id":1}"#);
}

#[tokio::test]
async fn update_patches_the_body() {
    let request = sent(|client| client.from("users").eq("id", "1").update(r#"{"a":2}"#)).await;

    assert_eq!(request.method.as_str(), "PATCH");
    assert_eq!(header(&request, "content-type"), Some("application/json"));
    assert_eq!(header(&request, "prefer"), Some("return=representation"));
    assert_eq!(query(&request), pairs(&[("id", "eq.1")]));
    assert_eq!(body(&request), r#"{"a":2}"#);
}

#[tokio::test]
async fn delete_sends_a_delete() {
    let request = sent(|client| client.from("users").eq("id", "1").delete()).await;

    assert_eq!(request.method.as_str(), "DELETE");
    assert_eq!(header(&request, "prefer"), Some("return=representation"));
    assert_eq!(query(&request), pairs(&[("id", "eq.1")]));
    assert_eq!(body(&request), "");
}

#[tokio::test]
async fn count_methods_set_prefer_count() {
    for (count, make) in [
        ("exact", Builder::exact_count as fn(Builder) -> Builder),
        ("planned", Builder::planned_count),
        ("estimated", Builder::estimated_count),
    ] {
        let request = sent(|client| make(client.from("users"))).await;
        assert_eq!(
            header(&request, "prefer"),
            Some(format!("count={count}").as_str())
        );
    }
}

#[tokio::test]
async fn count_joins_the_other_prefer_parts() {
    let request = sent(|client| client.from("users").insert("{}").exact_count()).await;

    assert_eq!(
        header(&request, "prefer"),
        Some("return=representation,count=exact")
    );
}

#[tokio::test]
async fn response_format_methods_set_accept() {
    for (accept, make) in [
        (
            "application/vnd.pgrst.object+json",
            Builder::single as fn(Builder) -> Builder,
        ),
        ("text/csv", Builder::csv),
        ("application/geo+json", Builder::geojson),
        ("application/vnd.pgrst.plan+json", Builder::explain),
    ] {
        let request = sent(|client| make(client.from("users"))).await;
        assert_eq!(header(&request, "accept"), Some(accept));
    }
}

#[tokio::test]
async fn explain_with_options_sets_accept() {
    let options = ExplainOptions {
        format: PlanFormat::Text,
        analyze: true,
        verbose: true,
        settings: true,
        buffers: true,
        wal: true,
        for_media_type: Some("text/csv".to_string()),
    };
    let request = sent(|client| client.from("users").explain_with_options(options)).await;

    assert_eq!(
        header(&request, "accept"),
        Some(
            r#"application/vnd.pgrst.plan+text; for="text/csv"; options=analyze|verbose|settings|buffers|wal"#
        )
    );
}

#[tokio::test]
async fn rpc_posts_the_params() {
    let request = sent(|client| client.rpc("add", r#"{"a":1,"b":2}"#)).await;

    assert_eq!(request.method.as_str(), "POST");
    assert_eq!(request.url.path(), "/rpc/add");
    assert_eq!(header(&request, "content-type"), Some("application/json"));
    assert_eq!(header(&request, "prefer"), None);
    assert_eq!(body(&request), r#"{"a":1,"b":2}"#);
}

#[tokio::test]
async fn builder_new_with_rpc_and_build() {
    let server = server().await;
    let mut headers = HeaderMap::new();
    headers.insert("apikey", "anon-key".parse().unwrap());
    let url = format!("{}/rpc/add/", server.uri());

    Builder::new(url, Some("personal".to_string()), headers, Client::new())
        .rpc("{}")
        .build()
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

#[cfg(feature = "serde")]
mod typed {
    use super::*;
    use ::serde::{Deserialize, Serialize};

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
        for (method, make) in [
            (
                "POST",
                Builder::insert_json::<NewUser> as fn(_, &_) -> Result<_, _>,
            ),
            ("POST", Builder::upsert_json::<NewUser>),
            ("PATCH", Builder::update_json::<NewUser>),
        ] {
            let request = sent(|client| make(client.from("users"), &user).unwrap()).await;
            assert_eq!(request.method.as_str(), method);
            assert_eq!(header(&request, "content-type"), Some("application/json"));
            assert_eq!(body(&request), r#"{"name":"ann"}"#);
        }
    }

    #[tokio::test]
    async fn rpc_json_serializes_the_params() {
        let request = sent(|client| client.rpc_json("add", &[1, 2]).unwrap()).await;

        assert_eq!(request.method.as_str(), "POST");
        assert_eq!(request.url.path(), "/rpc/add");
        assert_eq!(body(&request), "[1,2]");
    }

    #[tokio::test]
    async fn execute_json_sends_the_request_and_parses_the_response() {
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(200).set_body_string(r#"[{"name":"ann"}]"#))
            .mount(&server)
            .await;

        let users: Vec<User> = Postgrest::new(server.uri())
            .from("users")
            .select("name")
            .execute_json()
            .await
            .unwrap();
        let request = received(&server).await;

        assert_eq!(users, [User { name: "ann".into() }]);
        assert_eq!(request.method.as_str(), "GET");
        assert_eq!(query(&request), pairs(&[("select", "name")]));
    }
}
