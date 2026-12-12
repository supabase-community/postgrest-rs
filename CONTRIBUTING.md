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
docker compose -f tests/db/docker-compose.yml down -v
POSTGREST_VERSION=v10.1.2 docker compose -f tests/db/docker-compose.yml up -d
```

The schema and the test data are in `tests/db/*.sql`.

## Before you open a PR

CI runs these. They should pass locally too:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
cargo check --all-targets --no-default-features
```

CI also runs [cargo-deny](https://github.com/EmbarkStudios/cargo-deny),
[cargo-semver-checks](https://github.com/obi1kenobi/cargo-semver-checks) and the
tests on the minimum supported Rust version (`rust-version` in `Cargo.toml`).

Every public item needs a doc comment (`#![warn(missing_docs)]`). A new or
changed builder method needs a test in `tests/wire.rs` that checks the request
it sends.

## Commit messages

We use [Conventional Commits](https://www.conventionalcommits.org/). The
release tooling ([release-plz](https://release-plz.dev)) reads them to pick the
next version and to write `CHANGELOG.md`:

- `feat: ...` a new feature (minor release). Raising the MSRV is a `feat`.
- `fix: ...` a bug fix (patch release).
- `docs:`, `test:`, `ci:`, `refactor:`, `chore:` no release on their own, and
  they do not appear in the changelog.
- A breaking change gets a `!` (`feat!: ...`) or a `BREAKING CHANGE:` footer.

## Branches

Open PRs against the default branch. It moves from `master` to `main`, see
the README.

## License

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as in the [README](README.md#license), without any additional
terms or conditions.
