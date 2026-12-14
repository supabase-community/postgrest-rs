//! `Builder::into_http` sent with another HTTP client (ureq), with no Tokio
//! runtime: the use case of a game engine or another executor (#58).

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use common::{REST_URL, api_error};
use postgrest::{Postgrest, http};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, PartialEq)]
struct User {
    username: String,
}

/// Sends `request` with ureq and reads the whole body. ureq returns 4xx and
/// 5xx responses as errors unless told not to.
fn send(request: http::Request<Vec<u8>>) -> http::Response<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let response = agent.run(request).expect("PostgREST is reachable");
    let (parts, mut body) = response.into_parts();
    http::Response::from_parts(parts, body.read_to_vec().expect("a readable body"))
}

#[test]
fn select_with_another_client() {
    let (request, decoder) = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .eq("username", "supabot")
        .into_http()
        .unwrap();
    let users: Vec<User> = decoder.decode(&send(request)).unwrap();

    assert_eq!(
        users,
        [User {
            username: "supabot".into()
        }]
    );
}

#[test]
fn count_with_another_client() {
    let (request, decoder) = Postgrest::new(REST_URL)
        .from("channels")
        .select("slug")
        .limit(1)
        .exact_count()
        .into_http()
        .unwrap();
    let (rows, total): (Vec<serde_json::Value>, _) =
        decoder.decode_with_count(&send(request)).unwrap();

    assert_eq!(rows.len(), 1);
    assert_eq!(total, Some(2));
}

#[test]
fn insert_with_another_client() {
    #[derive(Serialize)]
    struct NewMessage<'a> {
        message: &'a str,
        channel_id: i64,
        username: &'a str,
    }
    #[derive(Deserialize)]
    struct Message {
        message: String,
    }

    let (request, decoder) = Postgrest::new(REST_URL)
        .from("messages")
        .insert(&NewMessage {
            message: "sent with ureq",
            channel_id: 1,
            username: "kiwicopple",
        })
        .select("*")
        .into_http()
        .unwrap();
    let inserted: Vec<Message> = decoder.decode(&send(request)).unwrap();

    assert_eq!(inserted[0].message, "sent with ureq");
}

#[test]
fn maybe_single_with_another_client() {
    let (request, decoder) = Postgrest::new(REST_URL)
        .from("users")
        .select("username")
        .eq("username", "no such user")
        .maybe_single()
        .into_http()
        .unwrap();
    let user: Option<User> = decoder.decode(&send(request)).unwrap();

    assert_eq!(user, None);
}

#[test]
fn api_error_with_another_client() {
    let (request, decoder) = Postgrest::new(REST_URL)
        .from("no_such_table")
        .select("*")
        .into_http()
        .unwrap();
    let error = api_error(decoder.decode::<serde_json::Value, _>(&send(request)));

    assert_eq!(error.status, 404);
    assert!(error.code.is_some(), "{error:?}");
}
