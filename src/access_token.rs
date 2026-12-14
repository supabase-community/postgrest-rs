//! The access token callback of
//! [`Postgrest::access_token`](crate::Postgrest::access_token).

use std::{fmt, future::Future, pin::Pin, sync::Arc};

use crate::Error;

/// The error of an access token callback.
pub(crate) type BoxError = Box<dyn std::error::Error + Send + Sync>;

// On wasm32, reqwest's futures are not `Send`, so a callback that sends a
// request with reqwest is not either: the callback need not be `Send` there.
#[cfg(not(target_arch = "wasm32"))]
type TokenFuture = Pin<Box<dyn Future<Output = Result<String, BoxError>> + Send>>;
#[cfg(target_arch = "wasm32")]
type TokenFuture = Pin<Box<dyn Future<Output = Result<String, BoxError>>>>;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) type TokenFn = dyn Fn() -> TokenFuture + Send + Sync;
#[cfg(target_arch = "wasm32")]
pub(crate) type TokenFn = dyn Fn() -> TokenFuture;

/// A callback that returns the access token for one request.
#[derive(Clone)]
pub(crate) struct AccessToken(Arc<TokenFn>);

impl AccessToken {
    pub(crate) fn new(callback: Arc<TokenFn>) -> Self {
        AccessToken(callback)
    }

    /// Calls the callback. Its error fails the request.
    pub(crate) async fn get(&self) -> crate::Result<String> {
        (self.0)().await.map_err(Error::AccessToken)
    }
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccessToken(..)")
    }
}
