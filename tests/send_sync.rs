//! The public types are `Send + Sync`, and the futures are `Send`, so they
//! work with `tokio::spawn`. These are compile-time checks: a change that
//! breaks one (for example an `Rc` in `Builder`) fails to compile.

// On wasm32, reqwest's futures are not `Send`.
#![cfg(not(target_arch = "wasm32"))]

use std::future::Future;

use postgrest::{
    ApiError, Builder, Decoder, Error, ExplainOptions, OrderOptions, PlanFormat, Postgrest,
    RequestError, Response, Returning, TextSearchOptions,
};
use serde_json::Value;

fn send_sync<T: Send + Sync>() {}

/// Checks that the future `call` returns is `Send`, with no value to call it.
fn send_future<T, F>(_call: impl FnOnce(T) -> F)
where
    F: Future + Send,
{
}

#[test]
fn public_types_are_send_and_sync() {
    send_sync::<Postgrest>();
    send_sync::<Builder>();
    send_sync::<Response>();
    send_sync::<Decoder>();
    send_sync::<Error>();
    send_sync::<ApiError>();
    send_sync::<RequestError>();
    send_sync::<Returning>();
    send_sync::<OrderOptions>();
    send_sync::<PlanFormat>();
    send_sync::<ExplainOptions>();
    send_sync::<TextSearchOptions>();
}

#[test]
fn builder_futures_are_send() {
    send_future(|b: Builder| b.execute::<Value>());
    send_future(|b: Builder| b.execute_with_count::<Value>());
    send_future(|b: Builder| b.execute_raw());
    send_future(|b: Builder| b.send());
}

#[test]
fn response_futures_are_send() {
    send_future(|r: Response| r.text());
    send_future(|r: Response| r.bytes());
    send_future(|r: Response| r.json::<Value>());
}
