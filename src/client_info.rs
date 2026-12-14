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
    use std::env::consts::{ARCH, OS};

    let mut value = format!("postgrest-rs/{}", env!("CARGO_PKG_VERSION"));
    // Writing to a `String` does not fail.
    if let Some(platform) = platform(OS, cfg!(target_env = "p1")) {
        let _ = write!(value, "; platform={platform}");
    }
    if let Some(architecture) = architecture(ARCH, cfg!(target_endian = "little")) {
        let _ = write!(value, "; platform-architecture={architecture}");
    }
    HeaderValue::from_str(&value).expect("the client info is ASCII")
}

/// The platform of the target `os`, with the names of the spec's table, or
/// the name the target reports for another one. `wasi_p1` tells WASI
/// preview 1 apart, which the target reports only as its environment. `None`
/// where the target does not know the platform, as on
/// `wasm32-unknown-unknown`: there the same build can run in a browser or in
/// Node, so `browser` could be wrong.
fn platform(os: &'static str, wasi_p1: bool) -> Option<&'static str> {
    Some(match os {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        "android" => "Android",
        "ios" => "iOS",
        "wasi" if wasi_p1 => "WASIp1",
        "" | "unknown" | "none" => return None,
        other => other,
    })
}

/// The target `arch`, with Go's `GOARCH` names as the spec asks. The byte
/// order picks the name for `mips` and `powerpc64`. `None` for an
/// architecture without a `GOARCH` name.
fn architecture(arch: &str, little_endian: bool) -> Option<&'static str> {
    Some(match (arch, little_endian) {
        ("x86", _) => "386",
        ("x86_64", _) => "amd64",
        ("arm", _) => "arm",
        ("aarch64", _) => "arm64",
        ("loongarch64", _) => "loong64",
        ("mips", false) => "mips",
        ("mips", true) => "mipsle",
        ("mips64", false) => "mips64",
        ("mips64", true) => "mips64le",
        ("powerpc64", false) => "ppc64",
        ("powerpc64", true) => "ppc64le",
        ("riscv64", _) => "riscv64",
        ("s390x", _) => "s390x",
        ("wasm32", _) => "wasm",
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
        for (os, wasi_p1, name) in [
            ("linux", false, Some("Linux")),
            ("macos", false, Some("macOS")),
            ("windows", false, Some("Windows")),
            ("android", false, Some("Android")),
            ("ios", false, Some("iOS")),
            ("wasi", true, Some("WASIp1")),
            ("wasi", false, Some("wasi")),
            ("freebsd", false, Some("freebsd")),
            ("unknown", false, None),
            ("none", false, None),
            ("", false, None),
        ] {
            assert_eq!(platform(os, wasi_p1), name, "{os}");
        }
    }

    #[test]
    fn architecture_uses_the_goarch_names() {
        for (arch, little_endian, name) in [
            ("x86", true, Some("386")),
            ("x86_64", true, Some("amd64")),
            ("arm", true, Some("arm")),
            ("aarch64", true, Some("arm64")),
            ("loongarch64", true, Some("loong64")),
            ("mips", false, Some("mips")),
            ("mips", true, Some("mipsle")),
            ("mips64", false, Some("mips64")),
            ("mips64", true, Some("mips64le")),
            ("powerpc64", false, Some("ppc64")),
            ("powerpc64", true, Some("ppc64le")),
            ("riscv64", true, Some("riscv64")),
            ("s390x", false, Some("s390x")),
            ("wasm32", true, Some("wasm")),
            ("powerpc", false, None),
            ("sparc64", false, None),
        ] {
            assert_eq!(architecture(arch, little_endian), name, "{arch}");
        }
    }
}
