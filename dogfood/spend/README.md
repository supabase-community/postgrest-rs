# spend: dogfood app for postgrest-rs

```sh
docker compose -p spend -f db/docker-compose.yml up -d   # PostgREST on :3100
cargo run -- add 12.50 --category food --merchant Lidl --tag home
cargo run -- list --month 2026-12 --tag work
cargo run -- import samples/bank-dec.csv --dry-run
cargo run -- --user bob list        # RLS: each user sees only their rows
SPEND_DEBUG=1 SPEND_EXPIRE_FIRST=1 cargo run -- count   # token refresh
cargo run --example probe           # debugging probes (needs TOKEN env)
cargo test                          # end-to-end tests against the stack
docker compose -p spend -f db/docker-compose.yml down -v
```

It uses postgrest-rs from this repository (`path = "../.."`), so CI builds
and tests it against every change to the library.
