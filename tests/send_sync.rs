//! The public types are `Send + Sync`, and the futures are `Send`, so they
//! work with `tokio::spawn`. These are compile-time checks: a change that
//! breaks one (for example an `Rc` in `Builder`) fails to compile.

// On wasm32, reqwest's futures are not `Send`.
#![cfg(not(target_arch = "wasm32"))]

use std::future::Future;

use postgrest::{
    ApiError, Builder, Decoder, Error, ExplainOptions, OrderOptions, PlanFormat, Postgrest,
    QueryBuilder, RequestError, Response, Returning, TextSearchOptions,
    phase::{Csv, Delete, Insert, Rpc, RpcGet, Select, Update, Upsert},
};
use serde::Deserialize;

/// A row type of the application, for the generic futures.
#[derive(Deserialize)]
#[allow(dead_code)]
struct Row {
    id: i64,
}

fn send_sync<T: Send + Sync>() {}

/// Checks that the future `call` returns can go to `tokio::spawn`, with no
/// value to call it.
fn send_future<T, F>(_call: impl FnOnce(T) -> F)
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
}

#[test]
fn public_types_are_send_and_sync() {
    send_sync::<Postgrest>();
    send_sync::<QueryBuilder>();
    send_sync::<Builder<Select>>();
    send_sync::<Builder<Insert>>();
    send_sync::<Builder<Upsert>>();
    send_sync::<Builder<Update>>();
    send_sync::<Builder<Delete>>();
    send_sync::<Builder<Rpc>>();
    send_sync::<Builder<RpcGet>>();
    send_sync::<Builder<Select, Csv>>();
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
    send_future(|b: Builder<Select>| b.execute::<Vec<Row>>());
    send_future(|b: Builder<Select>| b.execute_with_count::<Vec<Row>>());
    send_future(|b: Builder<Select>| b.execute_raw());
    send_future(|b: Builder<Select>| b.send());
}

#[test]
fn response_futures_are_send() {
    send_future(|r: Response| r.text());
    send_future(|r: Response| r.bytes());
    send_future(|r: Response| r.json::<Vec<Row>>());
}
