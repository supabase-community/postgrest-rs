//! The access token callback of `Postgrest::access_token`, as the
//! database.configuration.access_token spec defines it:
//! https://github.com/supabase/sdk/blob/main/packages/capability-matrix/specs/database/configuration/access_token.md

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use std::{
    convert::Infallible,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use common::{
    REST_URL, RLS_TESTER_JWT, api_error, header, invalid_token, received, server_responding,
};
use postgrest::{Error, Postgrest};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers};

/// A client whose callback returns `t1`, `t2`, … and counts its calls.
fn counting_client(url: &str) -> (Postgrest, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let client = Postgrest::new(url)
        .insert_header("apikey", "anon-key")
        .access_token(move || {
            let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
            async move { Ok::<_, Infallible>(format!("t{n}")) }
        });
    (client, calls)
}

async fn server_answering(status: u16) -> MockServer {
    server_responding(ResponseTemplate::new(status).set_body_string("[]")).await
}

async fn server_rejecting_tokens() -> MockServer {
    server_responding(invalid_token()).await
}

fn authorization(request: &Request) -> Option<&str> {
    header(request, "authorization")
}

#[tokio::test]
async fn the_token_goes_with_each_request_beside_the_api_key() {
    let server = server_answering(200).await;
    let (client, calls) = counting_client(&server.uri());

    client
        .from("users")
        .select("*")
        .execute::<Value>()
        .await
        .unwrap();
    client
        .from("users")
        .select("*")
        .execute::<Value>()
        .await
        .unwrap();

    let requests = received(&server).await;
    assert_eq!(authorization(&requests[0]), Some("Bearer t1"));
    assert_eq!(authorization(&requests[1]), Some("Bearer t2"));
    assert_eq!(requests[0].headers["apikey"], "anon-key");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// The callback replaces an `Authorization` header of the client, such as
/// the anon key.
#[tokio::test]
async fn the_token_replaces_the_client_authorization_header() {
    let server = server_answering(200).await;
    let (client, _) = counting_client(&server.uri());

    client
        .insert_header("Authorization", "Bearer anon-key")
        .from("users")
        .select("*")
        .execute::<Value>()
        .await
        .unwrap();

    assert_eq!(
        authorization(&received(&server).await[0]),
        Some("Bearer t1")
    );
}

/// A token for one request, with `auth`, takes precedence: the callback is
/// not called.
#[tokio::test]
async fn auth_on_a_request_takes_precedence() {
    let server = server_answering(200).await;
    let (client, calls) = counting_client(&server.uri());

    client
        .from("users")
        .auth("request-token")
        .select("*")
        .execute::<Value>()
        .await
        .unwrap();

    assert_eq!(
        authorization(&received(&server).await[0]),
        Some("Bearer request-token")
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// A token for the whole client, with `Postgrest::auth`, goes beside the
/// API key.
#[tokio::test]
async fn auth_on_the_client_goes_with_each_request() {
    let server = server_answering(200).await;
    let client = Postgrest::new(server.uri())
        .insert_header("apikey", "anon-key")
        .auth("user-token");

    client
        .from("users")
        .select("*")
        .execute::<Value>()
        .await
        .unwrap();

    let request = &received(&server).await[0];
    assert_eq!(authorization(request), Some("Bearer user-token"));
    assert_eq!(request.headers["apikey"], "anon-key");
    // Without a callback, `build` and `into_http` can send the token.
    let (request, _) = client.from("users").select("*").into_http().unwrap();
    assert_eq!(request.headers()["authorization"], "Bearer user-token");
}

/// The later of `Postgrest::auth` and `Postgrest::access_token` wins, and
/// `Builder::auth` on one request wins over both.
#[tokio::test]
async fn the_later_client_token_wins() {
    let server = server_answering(200).await;
    let (with_callback, calls) = counting_client(&server.uri());

    with_callback
        .clone()
        .auth("value-token")
        .from("users")
        .select("*")
        .execute::<Value>()
        .await
        .unwrap();
    let later_callback = Postgrest::new(server.uri())
        .auth("value-token")
        .access_token(|| async { Ok::<_, Infallible>("callback-token") });
    later_callback
        .from("users")
        .select("*")
        .execute::<Value>()
        .await
        .unwrap();
    for client in [
        later_callback,
        Postgrest::new(server.uri()).auth("value-token"),
    ] {
        client
            .from("users")
            .auth("request-token")
            .select("*")
            .execute::<Value>()
            .await
            .unwrap();
    }

    let requests = received(&server).await;
    assert_eq!(authorization(&requests[0]), Some("Bearer value-token"));
    assert_eq!(authorization(&requests[1]), Some("Bearer callback-token"));
    assert_eq!(authorization(&requests[2]), Some("Bearer request-token"));
    assert_eq!(authorization(&requests[3]), Some("Bearer request-token"));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// An invalid client token fails each request, which is not sent, and
/// `Builder::auth` with a valid token replaces it.
#[tokio::test]
async fn an_invalid_client_token_fails_the_request() {
    let server = server_answering(200).await;
    let client = Postgrest::new(server.uri()).auth("bad\ntoken");

    let result = client.from("users").select("*").execute::<Value>().await;
    assert!(
        matches!(&result, Err(Error::Request(e)) if e.is_builder()),
        "{result:?}"
    );
    assert!(received(&server).await.is_empty());

    client
        .from("users")
        .auth("good-token")
        .select("*")
        .execute::<Value>()
        .await
        .unwrap();
    assert_eq!(
        authorization(&received(&server).await[0]),
        Some("Bearer good-token")
    );
}

/// A failure of the callback fails the request, which is not sent.
#[tokio::test]
async fn a_failing_callback_fails_the_request() {
    let server = server_answering(200).await;
    let client =
        Postgrest::new(server.uri()).access_token(|| async { Err::<String, _>("no session") });

    let result = client.from("users").select("*").execute::<Value>().await;

    let Err(Error::AccessToken(error)) = result else {
        panic!("expected an access token error, got {result:?}");
    };
    assert_eq!(error.to_string(), "no session");
    assert!(received(&server).await.is_empty());
}

/// After a `401`, the request is sent again once, with a new token.
#[tokio::test]
async fn a_401_renews_the_token_once() {
    let server = MockServer::start().await;
    Mock::given(matchers::header("authorization", "Bearer t1"))
        .respond_with(invalid_token())
        .mount(&server)
        .await;
    Mock::given(matchers::header("authorization", "Bearer t2"))
        .respond_with(ResponseTemplate::new(201).set_body_string(r#"[{"id":1}]"#))
        .mount(&server)
        .await;
    let (client, calls) = counting_client(&server.uri());

    let rows: Vec<Value> = client
        .from("users")
        .insert(&json!({"id": 1}))
        .select("id")
        .execute()
        .await
        .unwrap();

    assert_eq!(rows, [json!({"id": 1})]);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let requests = received(&server).await;
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].body, br#"{"id":1}"#, "the body is sent again");
}

/// A second `401` is the result: the renewal does not loop.
#[tokio::test]
async fn a_second_401_is_the_result() {
    let server = server_rejecting_tokens().await;
    let (client, calls) = counting_client(&server.uri());

    let error = api_error(client.from("users").select("*").execute::<Value>().await);

    assert_eq!(error.status, 401);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(received(&server).await.len(), 2);
}

/// A `401` that does not reject the token, such as one a function raises
/// with `PT401`, is the result: the request is not sent again.
#[tokio::test]
async fn a_401_for_another_reason_is_not_renewed() {
    let server =
        server_responding(ResponseTemplate::new(401).insert_header("www-authenticate", "Bearer"))
            .await;
    let (client, calls) = counting_client(&server.uri());

    let error = api_error(client.rpc("notify", &json!({})).execute::<Value>().await);

    assert_eq!(error.status, 401);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(received(&server).await.len(), 1);
}

/// `send` returns the response as it is, after the renewal too.
#[tokio::test]
async fn send_renews_the_token_too() {
    let server = server_rejecting_tokens().await;
    let (client, calls) = counting_client(&server.uri());

    let resp = client.from("users").select("*").send().await.unwrap();

    assert_eq!(resp.status(), 401);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// `build` and `into_http` cannot call an async callback. Without `auth`,
/// the request would not carry the user's token, so they return an error.
#[tokio::test]
async fn build_and_into_http_need_auth_with_a_callback() {
    let (client, calls) = counting_client("http://localhost:1");

    assert!(matches!(
        client.from("users").select("*").build(),
        Err(Error::AccessToken(_))
    ));
    assert!(matches!(
        client.from("users").select("*").into_http(),
        Err(Error::AccessToken(_))
    ));
    let (request, _) = client
        .from("users")
        .auth("token")
        .select("*")
        .into_http()
        .unwrap();
    assert_eq!(request.headers()["authorization"], "Bearer token");
    assert!(
        client
            .from("users")
            .auth("token")
            .select("*")
            .build()
            .is_ok()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

/// Against PostgREST: the request runs as the role of the token.
#[tokio::test]
async fn postgrest_runs_the_request_as_the_token_role() {
    let client =
        Postgrest::new(REST_URL).access_token(|| async { Ok::<_, Infallible>(RLS_TESTER_JWT) });

    // `rls_tester` may read `rls_notes`, but not `users`.
    let notes: postgrest::Result<Vec<Value>> = client.from("rls_notes").select("*").execute().await;
    assert!(notes.is_ok(), "{notes:?}");
    let users = api_error(
        client
            .from("users")
            .select("*")
            .execute::<Vec<Value>>()
            .await,
    );
    assert_eq!(users.code.as_deref(), Some("42501"), "{users:?}");
}

/// Against PostgREST: a client with `auth` runs as the role of the token.
#[tokio::test]
async fn postgrest_runs_a_client_with_auth_as_the_token_role() {
    let client = Postgrest::new(REST_URL).auth(RLS_TESTER_JWT);

    let notes: postgrest::Result<Vec<Value>> = client.from("rls_notes").select("*").execute().await;
    assert!(notes.is_ok(), "{notes:?}");
    let users = api_error(
        client
            .from("users")
            .select("*")
            .execute::<Vec<Value>>()
            .await,
    );
    assert_eq!(users.code.as_deref(), Some("42501"), "{users:?}");
}

/// Against PostgREST: a token it rejects with `401` is renewed once.
#[tokio::test]
async fn postgrest_401_renews_the_token() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let client = Postgrest::new(REST_URL).access_token(move || {
        let first = counter.fetch_add(1, Ordering::SeqCst) == 0;
        async move {
            Ok::<_, Infallible>(if first {
                "not-a-jwt".to_owned()
            } else {
                RLS_TESTER_JWT.to_owned()
            })
        }
    });

    let notes: Vec<Value> = client
        .from("rls_notes")
        .select("*")
        .execute()
        .await
        .unwrap();

    assert!(notes.iter().all(|note| note.get("note").is_some()));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
