//! Automatic retry of `GET` and `HEAD` (database.configuration.auto_retry):
//! https://github.com/supabase/sdk/blob/main/packages/capability-matrix/specs/database/configuration/auto_retry.md

// These tests use Tokio or a native HTTP client; tests/wasm.rs covers wasm32.
#![cfg(not(target_arch = "wasm32"))]

mod common;

use std::time::{Duration, Instant};

use common::{REST_URL, api_error, header, received};
use postgrest::{Error, Postgrest};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers};

/// A `503` with `Retry-After: 1`, so the wait is one second, not random.
fn unavailable() -> ResponseTemplate {
    ResponseTemplate::new(503).insert_header("retry-after", "1")
}

/// A server that answers `first` to the first `times` requests, then `200`.
async fn server_failing(times: u64, first: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(matchers::any())
        .respond_with(first)
        .up_to_n_times(times)
        .mount(&server)
        .await;
    Mock::given(matchers::any())
        .respond_with(ResponseTemplate::new(200).set_body_string("[]"))
        .mount(&server)
        .await;
    server
}

fn retry_counts(requests: &[Request]) -> Vec<Option<&str>> {
    requests
        .iter()
        .map(|r| header(r, "x-retry-count"))
        .collect()
}

#[tokio::test]
async fn a_503_is_retried_with_x_retry_count() {
    let server = server_failing(1, unavailable()).await;

    let rows: Vec<Value> = Postgrest::new(server.uri())
        .from("users")
        .select("*")
        .execute()
        .await
        .unwrap();

    assert!(rows.is_empty());
    assert_eq!(retry_counts(&received(&server).await), [None, Some("1")]);
}

/// A `520` (a proxy's unknown error) is retried too, and a function call
/// sent as `GET` retries like a read.
#[tokio::test]
async fn a_520_is_retried_for_a_get_call() {
    let server = server_failing(
        1,
        ResponseTemplate::new(520).insert_header("retry-after", "1"),
    )
    .await;

    Postgrest::new(server.uri())
        .rpc("f", &json!({"a": 1}))
        .get()
        .execute::<Value>()
        .await
        .unwrap();

    assert_eq!(received(&server).await.len(), 2);
}

/// At most 4 attempts; the last response is the result.
#[tokio::test]
async fn the_fourth_attempt_is_the_last() {
    let server = server_failing(10, unavailable()).await;

    let error = api_error(
        Postgrest::new(server.uri())
            .from("users")
            .select("*")
            .execute::<Value>()
            .await,
    );

    assert_eq!(error.status, 503);
    assert_eq!(
        retry_counts(&received(&server).await),
        [None, Some("1"), Some("2"), Some("3")]
    );
    assert!(error.to_string().ends_with("(after 4 attempts)"), "{error}");
}

/// The error says how many attempts ran: here a `503`, then the `500` that
/// ends the retries.
#[tokio::test]
async fn the_error_counts_the_attempts() {
    let server = server_failing(1, unavailable()).await;
    // The retry, which has `X-Retry-Count`, gets the 500.
    Mock::given(matchers::header_exists("x-retry-count"))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .mount(&server)
        .await;
    let error = Postgrest::new(server.uri())
        .from("users")
        .select("*")
        .execute::<Value>()
        .await
        .unwrap_err();
    assert!(error.to_string().ends_with("(after 2 attempts)"), "{error}");
}

/// One attempt: the error says nothing about attempts.
#[tokio::test]
async fn an_error_without_retries_has_no_count() {
    let server = server_failing(10, unavailable()).await;
    let error = Postgrest::new(server.uri())
        .from("users")
        .select("*")
        .retry(false)
        .execute::<Value>()
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("attempt"), "{error}");
}

/// A server that answers a `503`, then a `200` whose body stops short of
/// its `Content-Length`. Each response closes its connection.
fn server_cutting_the_retried_body() -> String {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let responses = [
            "HTTP/1.1 503 Service Unavailable\r\nretry-after: 1\r\n\
             content-length: 0\r\nconnection: close\r\n\r\n",
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
             content-length: 100\r\nconnection: close\r\n\r\n[",
        ];
        // One accept per response, so the thread ends after the last one.
        for response in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]);
            stream.write_all(response.as_bytes()).unwrap();
        }
    });
    url
}

/// The body of the retried response fails to read: the error still counts
/// the attempts.
#[tokio::test]
async fn a_body_read_error_counts_the_attempts() {
    let error = Postgrest::new(server_cutting_the_retried_body())
        .from("users")
        .select("*")
        .execute::<Value>()
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Request(_)), "{error:?}");
    assert!(error.to_string().ends_with("(after 2 attempts)"), "{error}");
}

/// The same, for the readers of a raw response.
#[tokio::test]
async fn a_raw_body_read_error_counts_the_attempts() {
    let client = Postgrest::new(server_cutting_the_retried_body());
    let response = client
        .from("users")
        .select("*")
        .execute_raw()
        .await
        .unwrap();
    let error = response.text().await.unwrap_err();
    assert!(error.to_string().ends_with("(after 2 attempts)"), "{error}");
}

/// A write could take effect twice, so it is never sent again; neither is a
/// function call sent as `POST`.
#[tokio::test]
async fn a_post_is_not_retried() {
    let server = server_failing(1, unavailable()).await;
    let client = Postgrest::new(server.uri());

    let insert = client
        .from("users")
        .insert(&json!({"id": 1}))
        .execute::<()>()
        .await;
    assert_eq!(api_error(insert).status, 503);
    assert_eq!(received(&server).await.len(), 1);
    let server = server_failing(1, unavailable()).await;
    let call = Postgrest::new(server.uri())
        .rpc("f", &json!({}))
        .execute::<Value>()
        .await;
    assert_eq!(api_error(call).status, 503);
    assert_eq!(received(&server).await.len(), 1);
}

/// Every other status, `500` included, is the database's answer.
#[tokio::test]
async fn a_500_is_not_retried() {
    let server = server_failing(1, ResponseTemplate::new(500)).await;

    let error = api_error(
        Postgrest::new(server.uri())
            .from("users")
            .select("*")
            .execute::<Value>()
            .await,
    );

    assert_eq!(error.status, 500);
    assert_eq!(received(&server).await.len(), 1);
}

/// A server that asks for more than 30 seconds will still fail by then.
#[tokio::test]
async fn a_retry_after_over_30_seconds_is_the_result() {
    let server = server_failing(
        1,
        ResponseTemplate::new(503).insert_header("retry-after", "31"),
    )
    .await;

    let error = api_error(
        Postgrest::new(server.uri())
            .from("users")
            .select("*")
            .execute::<Value>()
            .await,
    );

    assert_eq!(error.status, 503);
    assert_eq!(received(&server).await.len(), 1);
}

/// A client whose own timeout, of one attempt, is `timeout`. The timeout of
/// `Postgrest::timeout` is one deadline for the whole request instead.
fn timing_out_each_attempt(url: &str, timeout: Duration) -> Postgrest {
    let client = postgrest::reqwest::Client::builder()
        .timeout(timeout)
        .redirect(postgrest::reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    Postgrest::with_client(url, client)
}

/// The timeout of one attempt is a network failure, which is retried.
#[tokio::test]
async fn a_timed_out_attempt_is_retried() {
    let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(2));
    let server = server_failing(1, slow).await;

    let rows: Vec<Value> = timing_out_each_attempt(&server.uri(), Duration::from_millis(200))
        .from("users")
        .select("*")
        .execute()
        .await
        .unwrap();

    assert!(rows.is_empty());
    assert_eq!(retry_counts(&received(&server).await), [None, Some("1")]);
}

/// A dropped connection is a network failure: each of the 4 attempts
/// reaches the server, and the last error is the result.
#[tokio::test]
async fn a_dropped_connection_is_retried() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let accepted = std::thread::spawn(move || {
        // Each connection is closed before any response.
        listener.incoming().take(4).count()
    });

    let result = Postgrest::new(url)
        .from("users")
        .select("*")
        .execute::<Value>()
        .await;

    assert!(matches!(result, Err(Error::Request(_))), "{result:?}");
    assert_eq!(accepted.join().unwrap(), 4);
    let error = result.unwrap_err();
    assert!(error.to_string().ends_with("(after 4 attempts)"), "{error}");
}

/// `retry(false)` on the client turns retries off, and `retry` on a request
/// replaces the client's switch in either direction.
#[tokio::test]
async fn retry_switches_per_client_and_per_request() {
    let server = server_failing(1, unavailable()).await;
    let off = Postgrest::new(server.uri()).retry(false);
    assert_eq!(
        api_error(off.from("users").select("*").execute::<Value>().await).status,
        503
    );
    assert_eq!(received(&server).await.len(), 1);

    let server = server_failing(1, unavailable()).await;
    let off = Postgrest::new(server.uri()).retry(false);
    off.from("users")
        .retry(true)
        .select("*")
        .execute::<Value>()
        .await
        .unwrap();
    assert_eq!(received(&server).await.len(), 2);

    let server = server_failing(1, unavailable()).await;
    let on = Postgrest::new(server.uri());
    let error = api_error(
        on.from("users")
            .retry(false)
            .select("*")
            .execute::<Value>()
            .await,
    );
    assert_eq!(error.status, 503);
    assert_eq!(received(&server).await.len(), 1);
}

/// `send` retries as `execute` does: the caller never sees a response that
/// a later attempt replaced.
#[tokio::test]
async fn send_retries_too() {
    let server = server_failing(1, unavailable()).await;

    let resp = Postgrest::new(server.uri())
        .from("users")
        .select("*")
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), 200);
}

/// Against PostgREST: each attempt of a slow `GET` call times out on the
/// client's own timeout, and the request makes 4 of them before it fails.
#[tokio::test]
async fn postgrest_slow_get_call_is_tried_4_times() {
    let client = timing_out_each_attempt(REST_URL, Duration::from_millis(200));
    let call = || client.rpc("sleep", &json!({"seconds": 1})).get();

    let start = Instant::now();
    let result = call().execute::<Value>().await;
    assert!(
        matches!(&result, Err(Error::Request(e)) if e.is_timeout()),
        "{result:?}"
    );
    assert!(
        start.elapsed() >= Duration::from_millis(800),
        "{:?}",
        start.elapsed()
    );

    let start = Instant::now();
    let once = call().retry(false).execute::<Value>().await;
    assert!(matches!(once, Err(Error::Request(_))), "{once:?}");
    assert!(
        start.elapsed() < Duration::from_millis(800),
        "{:?}",
        start.elapsed()
    );
}
