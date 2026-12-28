# signalhub

Durable event inbox for AI agents. An **append-only event log with cursors** so OpenCode sessions and NanoClaw agents can publish and read signals (agent notes, MQTT sensor readings, GitHub webhooks, CI results…) without polling blindly or missing events across restarts.

One small Rust service. MCP over Streamable HTTP (`POST /mcp`) + HTTP API, with an MQTT subscriber adapter and an HMAC-signed GitHub webhook receiver. LAN-only, bearer-token protected, no UI.

Part of the [agent-infra](https://github.com/niels-emmer/agent-infra) suite.

Examples use `192.0.2.10` as a placeholder for your server's LAN address.

## Tools (MCP)

| Tool | What it does |
| --- | --- |
| `help` | Onboarding and usage guide. |
| `publish(type, subject?, payload?, source?, dedupe_key?)` | Append an event → `{id, duplicate}`. `dedupe_key` makes republishing idempotent. Payload ≤ 16 KB serialised. |
| `events_since(after_id?, types?, subject?, limit?)` | Events with `id > after_id`, oldest first → `{events, count, next_cursor}`. `types` = exact list; `limit` default 100 (cap 200). |
| `wait_for_events(after_id?, types?, subject?, timeout_seconds?)` | Blocks (≤25 s) until at least one matching event exists → `{events, next_cursor, timed_out}`. |
| `get_event(id)` | One event by id. |
| `topics()` | Counts and time ranges per event type. |

`type` = `[a-z0-9_.-]{1,100}` (e.g. `agent.note`, `ci.failed`, `github.push`, `mqtt.sensors.power.p1meter.actual_consumption`).

## Adapters

- **MQTT subscriber** (`rumqttc`, plain MQTT): subscribes to `MQTT_TOPICS` (default `sensors/power/p1meter/#`) on `MQTT_URL` (default `mqtt://192.0.2.10:1883`). Maps a message to type `mqtt.<topic with / → .>`, subject = topic, payload `{text, value?, topic}`, source `mqtt`.
- **GitHub webhook receiver**: `POST /webhooks/github` — verifies `X-Hub-Signature-256` (HMAC-SHA256), maps to `github.<event>`, subject = repo `full_name`, dedupe on `X-GitHub-Delivery` (`gh:<id>`), source `github`. **Fail-closed**: 503 when `GITHUB_WEBHOOK_SECRET` is unset; 401 on bad signature. (The service is LAN-only; wiring GitHub to it requires a public forward later.)

## HTTP endpoints

| Method & path | Auth | Purpose |
| --- | --- | --- |
| `GET /healthz` | none (the only open path) | `{"status":"ok","version":"0.1.0","uptime_s":N}` |
| `POST /mcp` | Bearer | MCP Streamable HTTP (stateless, JSON-RPC 2.0) |
| `GET /openapi.json`, `GET /` | Bearer | OpenAPI 3.1 + `x-mcp-tools`; service info |
| `GET/POST /v1/events` · `GET /v1/events/{id}` · `GET /v1/topics` | Bearer | REST API |
| `POST /webhooks/github` | HMAC signature | Signed GitHub webhook receiver |

Full contract: [API.md](API.md).

## Stack

Rust 1.91 · axum 0.8 · rmcp 3.17 · rusqlite (bundled SQLite, WAL) · rumqttc 0.24 (plain MQTT, `default-features = false`) · shared [`agent-infra-kit`](https://github.com/niels-emmer/agent-infra/tree/main/kit). One container, one SQLite file.

## Configuration

| Variable | Default | Notes |
| --- | --- | --- |
| `MCP_TOKEN` / `MCP_TOKEN_FILE` | — (required) | Bearer token; `MCP_TOKEN_FILE` wins; fail-closed. |
| `LAN_IP` | `192.0.2.10` | Host LAN address the compose port binding publishes on; override in `.env`. |
| `PORT` | `8792` | Container listen port; compose maps `${PORT:-8792}` on `LAN_IP`. |
| `BIND_HOST` | `0.0.0.0` | Keep `0.0.0.0` in the container; LAN-only is enforced by compose `ports:`. |
| `PUBLIC_BASE_URL` | `http://192.0.2.10:8792` | Advertised in `/openapi.json`. |
| `DB_PATH` | `/data/signalhub.db` | SQLite path (volume `agent-infra-signalhub-data`). |
| `RETENTION_DAYS` | `30` | Hourly prune deletes events older than this. |
| `MQTT_URL` | (compose sets `mqtt://192.0.2.10:1883`) | Empty disables the MQTT adapter. |
| `MQTT_TOPICS` | `sensors/power/p1meter/#` | Comma-separated MQTT topic filters. |
| `GITHUB_WEBHOOK_SECRET` | unset | When unset, `/webhooks/github` returns 503. |

## Install into your agent

See [INSTALL.md](INSTALL.md) and the usage contract in [AGENT-USAGE.md](AGENT-USAGE.md) (when your agent should call signalhub). Or:

```json
{
  "mcp": { "servers": { "signalhub": {
    "type": "remote",
    "url": "http://192.0.2.10:8792/mcp",
    "headers": { "Authorization": "Bearer {env:SIGNALHUB_MCP_TOKEN}" },
    "disabled": false
  } } }
}
```

## CLI

```sh
signalhub serve | healthcheck | version
signalhub publish <TYPE> [--subject …] [--payload '{"k":"v"}'] [--source …] [--dedupe-key …]
signalhub tail [--after-id N] [--types a,b] [--subject …] [--limit N]
signalhub topics
```

HTTP commands use `SIGNALHUB_BASE_URL` (default `http://127.0.0.1:$PORT`) and the token from `MCP_TOKEN`/`MCP_TOKEN_FILE`.

## Testing

`cargo test` — 15 tests: store (4: publish/query/cursor/filters/dedupe/validation/topics/prune), MCP dispatch (4: publish→read→topics, errors, wait timeout+wake, usage-contract trigger phrases), webhook (2: signed delivery + dedupe, invalid/missing signature), unit (5: HMAC RFC4231 vector, signature verify, event sanitize, MQTT mapping, URL parsing). CI: fmt, clippy `-D warnings`, tests, release build, `cargo audit` (one allowed unmaintained warning: `chrono`, transitive via `rmcp`).

## Deploy

Server LAN-only on `192.0.2.10:8792` (`docs/DEPLOYMENT.md`); MQTT to `192.0.2.10:1883`.

## Licence

MIT — see [LICENSE](LICENSE).
