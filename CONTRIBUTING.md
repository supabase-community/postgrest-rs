# Contributing to postgrest-rs

Thanks for helping! Bug reports, docs fixes and features are all welcome. For a
larger change, please open an issue first so we can agree on the approach.

## Running the tests

The unit tests, the doctests and the wire-level tests (`tests/wire.rs`, which
use a mock server) need nothing else:

```sh
cargo test --all-features --lib --test wire
cargo test --all-features --doc
```

The integration tests in `tests/` talk to a real PostgREST and Postgres. Start
them with Docker, then run every test:

```sh
docker compose -f tests/db/docker-compose.yml up -d
cargo test --all-features
```

CI runs the integration tests on several PostgREST versions (see the
`postgrest` matrix in `.github/workflows/ci.yml`). To try another one locally:

```sh
POSTGREST_VERSION=v10.1.2 docker compose -f tests/db/docker-compose.yml up -d rest
```

The schema and the test data are in `tests/db/*.sql`.

## Before you open a PR

These come from the `lint` job in `.github/workflows/ci.yml`, the source of
truth. They should pass locally too:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
cargo check --all-targets --no-default-features
```

CI also runs [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) and
[cargo-semver-checks](https://github.com/obi1kenobi/cargo-semver-checks). On the
minimum supported Rust version (`rust-version` in `Cargo.toml`), the `msrv` job
checks every target and runs the unit tests and doctests. It resolves
dependencies with `CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback` and pins
the dev-dependencies that do not build there; see the job for the commands.

Public arguments follow one rule: a string that the builder stores as it is
(a URL, a schema, `select` columns, a raw body) is `impl Into<String>`, and a
string that it only reads or formats (a column, a pattern, a range or array
literal) is `impl AsRef<str>`. A value that a filter compares with (`eq`,
`in_` and the like) is `impl Display`, so numbers and bools work too. The
array filters (`contains`, `contained_by`, `overlaps`) take a `FilterLiteral`:
a raw literal string, or a list whose elements the builder quotes. A number of
rows is a `u64`, the type of the counts.

Every public item needs a doc comment (`#![warn(missing_docs)]`). A new or
changed builder method needs a test in `tests/wire.rs` that checks the request
it sends.

## Commit messages

We use [Conventional Commits](https://www.conventionalcommits.org/). The
release tooling ([release-plz](https://release-plz.dev)) reads them to pick the
next version, and groups them in the changelog as set in `release-plz.toml`:

- `feat: ...` a new feature (minor release). Raising the MSRV is a `feat`, see
  the [MSRV policy](README.md#minimum-supported-rust-version).
- `fix: ...` a bug fix (patch release).
- A breaking change gets a `!` (`feat!: ...`) or a `BREAKING CHANGE:` footer.
  A move to a new major version of `reqwest`, `http`, `serde` or `serde_json`
  is breaking too: their types are part of this crate's API. cargo-semver-checks
  does not see that change, so the `semver` CI job fails a PR that makes it
  unless a commit and the PR title are marked breaking
  (`.github/scripts/check_breaking_deps.py`). The title matters for a squash
  merge.
- `test:`, `ci:`, `refactor:` and `chore:` commits do not show up in the
  changelog.

## Branches

Open PRs against `main`, the default branch. `master` is a read-only mirror
of `main`; see the README.

## License

Contributions are dual licensed as described in the [README](README.md#license).
