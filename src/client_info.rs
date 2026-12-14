//! The `X-Client-Info` header that identifies this SDK, as the Supabase
//! [client_info spec] defines it.
//!
//! [client_info spec]: https://github.com/supabase/sdk/blob/main/packages/capability-matrix/specs/client/observability/client_info.md

use reqwest::header::HeaderValue;

/// The header value: `postgrest-rs/<version>`, then the platform and its
/// architecture when they are known. A parameter that is not known is left
/// out, as the spec asks. `runtime` is left out too: the spec does not list
/// `rust` yet.
pub(crate) fn value() -> HeaderValue {
    let mut value = format!("postgrest-rs/{}", env!("CARGO_PKG_VERSION"));
    for (key, param) in [
        ("platform", platform()),
        ("platform-architecture", architecture()),
    ] {
        if let Some(param) = param {
            value.push_str("; ");
            value.push_str(key);
            value.push('=');
            value.push_str(param);
        }
    }
    HeaderValue::from_str(&value).expect("the client info is ASCII")
}

/// The platform, with the names of the spec's table, or the name the target
/// reports for another one. `None` where the target does not know it, as
/// on `wasm32-unknown-unknown`.
fn platform() -> Option<&'static str> {
    Some(match std::env::consts::OS {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        "android" => "Android",
        "ios" => "iOS",
        "" | "unknown" | "none" => return None,
        other => other,
    })
}

/// The architecture, with Go's `GOARCH` names as the spec asks. `None` for
/// one whose `GOARCH` name depends on what the target does not say, such as
/// the byte order of `mips`.
fn architecture() -> Option<&'static str> {
    Some(match std::env::consts::ARCH {
        "x86" => "386",
        "x86_64" => "amd64",
        "arm" => "arm",
        "aarch64" => "arm64",
        "loongarch64" => "loong64",
        "riscv64" => "riscv64",
        "s390x" => "s390x",
        "wasm32" => "wasm",
        _ => return None,
    })
}
