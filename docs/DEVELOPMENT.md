# Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release --locked
```

Local server (MQTT adapter optional; webhook testing with a local secret):

```sh
cp .env.example .env
sed -i '' 's/^MCP_TOKEN=.*/MCP_TOKEN='"$(openssl rand -hex 32)"'/' .env
set -a; . ./.env; set +a
MQTT_URL= GITHUB_WEBHOOK_SECRET=local-secret cargo run -- serve     # 127.0.0.1:8792
```

Caveat: Rust binaries launched from this Mac's shell cannot reach LAN IPs (dual-homed routing quirk; python/curl work). So local MQTT against the LAN broker fails here — verify MQTT on the homeserver deployment. Webhook + MCP + REST smoke tests work against 127.0.0.1.

Tests: `tests/store.rs` (publish/query/cursor/filters/dedupe/validation/topics/prune),
`tests/dispatch.rs` (MCP publish→read→topics, errors, wait timeout + wake), `tests/webhook.rs`
(signed delivery + dedupe, invalid/missing signature/body), unit tests (HMAC RFC4231 vector,
signature verify, sanitize event, MQTT mapping, URL parse).

Add a tool in `tool_defs()` + `dispatch_inner()`, update API.md/README.

Conventions: suite `docs/CONVENTIONS.md`. No secrets in repo or tests.
