//! The clock, random numbers and timer of the retries and the deadline.

// The targets where reqwest uses the JavaScript `fetch` (as in
// `RequestError::is_connect`) use JavaScript's clock, random numbers and
// timer; the others run on Tokio, as reqwest's native client does.
#[cfg(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none")))]
pub(crate) use js::{Instant, now, random, sleep};
#[cfg(not(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none"))))]
pub(crate) use native::{Instant, now, random, sleep};

#[cfg(not(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none"))))]
mod native {
    use std::{
        hash::{BuildHasher, Hasher},
        time::{Duration, SystemTime},
    };
    /// Tokio's clock, which also runs reqwest's timeouts and `sleep`.
    pub(crate) use tokio::time::Instant;

    pub(crate) fn now() -> SystemTime {
        SystemTime::now()
    }

    /// A random number from 0 to 1. A new `RandomState` has random keys, so
    /// clients that lost the same connection wait for different times.
    pub(crate) fn random() -> f64 {
        let bits = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        (bits >> 11) as f64 / (1u64 << 53) as f64
    }

    pub(crate) async fn sleep(wait: Duration) {
        tokio::time::sleep(wait).await;
    }
}

#[cfg(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none")))]
mod js {
    use std::time::{Duration, SystemTime};

    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_name = setTimeout)]
        fn set_timeout(callback: &js_sys::Function, milliseconds: i32) -> JsValue;

        #[wasm_bindgen(js_namespace = performance, js_name = now)]
        fn performance_now() -> f64;
    }

    /// A monotonic clock (`performance.now()`), in the subset of
    /// `std::time::Instant` that `Deadline` uses: `Instant` panics here.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Instant(Duration);

    impl Instant {
        pub(crate) fn now() -> Self {
            Self(Duration::from_secs_f64(performance_now() / 1000.0))
        }

        pub(crate) fn checked_add(self, duration: Duration) -> Option<Self> {
            self.0.checked_add(duration).map(Self)
        }

        pub(crate) fn saturating_duration_since(self, earlier: Self) -> Duration {
            self.0.saturating_sub(earlier.0)
        }
    }

    /// `SystemTime::now` panics here.
    pub(crate) fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_millis(js_sys::Date::now() as u64)
    }

    pub(crate) fn random() -> f64 {
        js_sys::Math::random()
    }

    pub(crate) async fn sleep(wait: Duration) {
        // A wait is at most 30 seconds, so the milliseconds fit an `i32`.
        let milliseconds = wait.as_millis() as i32;
        let promise = js_sys::Promise::new(&mut |resolve, _| {
            set_timeout(&resolve, milliseconds);
        });
        let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
    }
}
