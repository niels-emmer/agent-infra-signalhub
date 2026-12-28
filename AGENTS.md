# signalhub — working contract

Durable event inbox for agents: append-only event log with cursors, dedupe, filters, topics, retention; MQTT subscriber adapter; signed GitHub webhook receiver. **MCP over Streamable HTTP + HTTP API, LAN-only, bearer-token protected.** No UI.

Suite context: `agent-infra` (https://github.com/niels-emmer/agent-infra); shared crate `agent-infra-kit` pinned in `Cargo.toml`.

## Commands

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release --locked
cargo run -- serve          # needs MCP_TOKEN (>=16 chars); PORT default 8792
```

CLI: `signalhub publish <TYPE> [--subject …] [--payload JSON] [--source …] [--dedupe-key …]` · `tail [--after-id …] [--types a,b] [--subject …] [--limit …]` · `topics` (HTTP client; `SIGNALHUB_BASE_URL`, token from `MCP_TOKEN`/`MCP_TOKEN_FILE`).

## Architecture map

- `src/store.rs` — SQLite `events` table: `publish` (validation, 16 KB payload cap, dedupe_key), `query_since` (filters + cursor), `get_event`, `topics`, `prune`. Type `[a-z0-9_.-]{1,100}`; subject ≤200; source ≤50; dedupe_key ≤100.
- `src/server.rs` — `SignalhubServer` (rmcp `ServerHandler`), 6 tools (`help`, `publish`, `events_since`, `wait_for_events`, `get_event`, `topics`); `wait_for_events` polls every 500 ms, timeout 1–25 s. Also carries the MCP `instructions` and the `HELP` text.
- `AGENT-USAGE.md` — the agent usage contract (when to use signalhub), wrapped in `agent-infra:signalhub:start`/`end` markers so hosts can install it as always-on instructions.
- `src/webhook.rs` — manual HMAC-SHA256 (RFC 2104, sha2), constant-time compare, `handle_github` (verify `X-Hub-Signature-256`, map `github.<event>`, subject = repo full_name, dedupe `gh:<delivery>`, payload stored if ≤16 KB else a small summary).
- `src/mqtt.rs` — `rumqttc` subscriber (plain MQTT, `default-features = false` — NO TLS features, avoiding vulnerable old rustls): reconnect loop, `mqtt_event_type` (`mqtt.` + topic with `/`→`.`), payload `{text, value?, topic}`.
- `src/app.rs` — axum router: `/healthz` (open), `/openapi.json`, `/`, `/mcp` (bearer), `/v1/events` GET+POST, `/v1/events/{id}`, `/v1/topics` (bearer), `/webhooks/github` (POST, HMAC, no bearer; 503 when secret unset). 1 MiB body cap; security headers.
- `src/config.rs` — env config.
- `src/main.rs` — CLI + `serve` (hourly prune task, optional MQTT task).
- Tests: `tests/store.rs` (4), `tests/dispatch.rs` (4), `tests/webhook.rs` (2), unit tests (5: hmac vector, signature, sanitize, mqtt mapping/url parsing).

## Invariants / traps

- **Bearer on everything except `GET /healthz` and `POST /webhooks/github`** (the sign field is its auth). `MCP_TOKEN_FILE` wins; fail-closed; constant-time compare.
- **Webhook fail-closed**: `GITHUB_WEBHOOK_SECRET` unset → 503; missing/invalid signature → 401; bad JSON → 400. Never bypass signature check.
- **HMAC-SHA256 implemented manually with sha2** (`hmac_sha256_hex`) because the project pins sha2 0.11; test vector RFC 4231 case 2 asserts it.
- **rumqttc**: keep `default-features = false` — enabling `use-rustls` pulls rustls 0.22/webpki 102 with 7 known advisories. Plain MQTT only (LAN broker).
- **MQTT type mapping**: `sensors/power/p1meter/actual_consumption` → `mqtt.sensors.power.p1meter.actual_consumption`; topic kept in `subject` and payload.
- Payload ≤ 16 384 bytes serialised; type filter is exact-match types; `limit` default 100 cap 200; `after_id` cursor is the last seen event id.
- `next_cursor` = highest id returned (or `after_id` when empty); `timed_out` present on `wait_for_events` results (false for `events_since`).
- Docker type cap: 1 MiB body cap on webhook route means large GitHub payloads are refused → acceptable (push/PR payloads are small).
- Never log tokens/headers/bodies.
- Start scripts/README/API.md must stay true; update them in the same change that alters a tool, arg or endpoint.
- **Usage contract stays in sync:** the MCP `instructions`, tool descriptions, `HELP` text and `AGENT-USAGE.md` keep the same when-to-use triggers (waiting → `wait_for_events`/`events_since` instead of sleep-polling; handoffs → `publish` `agent.note`; session start → `events_since`/`topics`). `tests/dispatch.rs` asserts the trigger phrases.

## Deploy (summary — full runbook in `docs/DEPLOYMENT.md`)

Server (`ssh server`, 192.0.2.10, user `deploy`, internet available 2026-12-26): rsync repo (no `.env`), `docker build -t agent-infra-signalhub:latest .`, `docker compose up -d --no-build`. Host `.env`: `MCP_TOKEN`, `PORT=8792`, `PUBLIC_BASE_URL`. Compose sets `MQTT_URL=mqtt://192.0.2.10:1883`, `MQTT_TOPICS=sensors/power/p1meter/#`. LAN-only bind `192.0.2.10:8792:8792`.

**Important (Mac testing):** Rust binaries launched from this Mac's shell cannot reach LAN IPs (dual-homed routing quirk; python/curl work). Local MQTT smoke against the LAN broker fails for that reason — verify MQTT on the server deployment. The `probe`/`tcp_probe` examples were removed.

## Pointers

- API contract: `API.md` · Install prompt: `INSTALL.md` · Usage contract: `AGENT-USAGE.md` · Decisions: `docs/decision-log.md`
- Threat model: `docs/threat-models/signalhub.md`
- Suite conventions: https://github.com/niels-emmer/agent-infra/blob/main/docs/CONVENTIONS.md
