//! The `X-Client-Info` header that identifies this SDK, as the Supabase
//! [client_info spec] defines it.
//!
//! [client_info spec]: https://github.com/supabase/sdk/blob/main/packages/capability-matrix/specs/client/observability/client_info.md

use std::fmt::Write;

use reqwest::header::HeaderValue;

/// The header value: `postgrest-rs/<version>`, then the platform and its
/// architecture when they are known. A parameter that is not known is left
/// out, as the spec asks. `runtime` is left out too: the spec does not list
/// `rust` yet.
pub(crate) fn value() -> HeaderValue {
    let mut value = format!("postgrest-rs/{}", env!("CARGO_PKG_VERSION"));
    // Writing to a `String` does not fail.
    if let Some(platform) = platform() {
        let _ = write!(value, "; platform={platform}");
    }
    if let Some(architecture) = architecture() {
        let _ = write!(value, "; platform-architecture={architecture}");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_starts_with_the_product() {
        let value = value();
        let value = value.to_str().unwrap();
        let product = format!("postgrest-rs/{}", env!("CARGO_PKG_VERSION"));
        assert!(
            value == product || value.starts_with(&(product + "; ")),
            "{value}"
        );
    }

    #[test]
    fn platform_uses_the_spec_names() {
        if cfg!(target_os = "linux") {
            assert_eq!(platform(), Some("Linux"));
        } else if cfg!(target_os = "macos") {
            assert_eq!(platform(), Some("macOS"));
        } else if cfg!(target_os = "windows") {
            assert_eq!(platform(), Some("Windows"));
        } else if cfg!(target_os = "unknown") {
            assert_eq!(platform(), None);
        }
    }

    #[test]
    fn architecture_uses_the_goarch_names() {
        if cfg!(target_arch = "x86_64") {
            assert_eq!(architecture(), Some("amd64"));
        } else if cfg!(target_arch = "aarch64") {
            assert_eq!(architecture(), Some("arm64"));
        } else if cfg!(target_arch = "wasm32") {
            assert_eq!(architecture(), Some("wasm"));
        }
    }
}
