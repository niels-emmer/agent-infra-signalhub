# signalhub — Agent API

Machine-readable spec: `GET /openapi.json` (bearer token required; includes `x-mcp-tools`).
When your agent should use this service: [AGENT-USAGE.md](AGENT-USAGE.md).

- **Base URL (LAN):** `http://192.0.2.10:8792`
- **MCP endpoint:** `POST http://192.0.2.10:8792/mcp` (MCP Streamable HTTP, stateless, JSON-RPC 2.0, JSON responses)
- **Auth:** `Authorization: Bearer $SIGNALHUB_MCP_TOKEN` on every path except `GET /healthz` and `POST /webhooks/github` (HMAC signature)
- **Liveness:** `GET /healthz` → `{"status":"ok","version":"0.1.0","uptime_s":123}` (no auth)

## Connect

OpenCode (`opencode.json`, `mcp.servers`):

```json
{
  "mcp": {
    "servers": {
      "signalhub": {
        "type": "remote",
        "url": "http://192.0.2.10:8792/mcp",
        "headers": { "Authorization": "Bearer {env:SIGNALHUB_MCP_TOKEN}" },
        "disabled": false
      }
    }
  }
}
```

Token file: `~/.config/opencode/agent-infra.env` (`SIGNALHUB_MCP_TOKEN=...`).

### Raw JSON-RPC examples

```sh
TOKEN="$SIGNALHUB_MCP_TOKEN"
BASE="http://192.0.2.10:8792"
ACCEPT='Accept: application/json, text/event-stream'

curl -fsS "$BASE/mcp" -H "Authorization: Bearer $TOKEN" -H "$ACCEPT" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"agent","version":"1.0"}}}'

curl -fsS "$BASE/mcp" -H "Authorization: Bearer $TOKEN" -H "$ACCEPT" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/list"}'

# publish
curl -fsS "$BASE/mcp" -H "Authorization: Bearer $TOKEN" -H "$ACCEPT" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"publish","arguments":{"type":"agent.note","subject":"demo","payload":{"msg":"hi"}}}}'
```

## Tools

### `help`
No args → `{"help":"..."}`.

### `publish`
`type` (required, `[a-z0-9_.-]{1,100}`), `subject?` (≤200), `payload?` (any JSON, ≤16 384 bytes serialised), `source?` (≤50), `dedupe_key?` (≤100).
Returns `{"id": N, "duplicate": false}`; with a dedupe key already present: `{"id": N, "duplicate": true}`.

### `events_since`
`after_id?` (cursor, default 0), `types?` (array of exact types), `subject?` (exact), `limit?` (default 100, cap 200).
Returns `{"events":[event…], "count":N, "next_cursor":M, "timed_out":false}` (oldest first).
An event: `{id, at, type, subject, source, payload}`.

### `wait_for_events`
`after_id?`, `types?`, `subject?`, `timeout_seconds?` (1–25, default 10). Polls every 500 ms.
Returns the same shape as `events_since` as soon as matching events exist, or `{"events":[], "count":0, "next_cursor":after_id, "timed_out":true}` at the deadline.

### `get_event`
`id` (required). Returns the event or `{"error":"event not found: N"}`.

### `topics`
No args → `{"topics":[{type, count, last_at, first_at}…], "count":N}` (busiest first, top 100).

## REST API (bearer)

```sh
# publish
curl -fsS -X POST "$BASE/v1/events" -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"type":"agent.note","subject":"demo","payload":{"msg":"hi"},"source":"agent"}'

# read with cursor + filters (type is a comma-separated list)
curl -fsS "$BASE/v1/events?after_id=0&type=agent.note,github.push&subject=demo&limit=50" -H "Authorization: Bearer $TOKEN"
curl -fsS "$BASE/v1/events/1" -H "Authorization: Bearer $TOKEN"
curl -fsS "$BASE/v1/topics" -H "Authorization: Bearer $TOKEN"
```

## GitHub webhook (no bearer; HMAC-SHA256)

`POST /webhooks/github` with headers `X-Hub-Signature-256: sha256=<hex>`, `X-GitHub-Event`, `X-GitHub-Delivery`.
- 503 `{"error":"github webhook not configured"}` when `GITHUB_WEBHOOK_SECRET` is unset.
- 401 on missing/invalid signature; 400 on invalid JSON.
- On success: event type `github.<event>`, subject = `repository.full_name`, source `github`, payload = the GitHub JSON (or a small summary if >16 KB), dedupe key `gh:<delivery>`; returns `{"id", "duplicate"}`.

Example local test (signature computed with `openssl`):
```sh
SECRET=...; BODY='{"ref":"refs/heads/main","repository":{"full_name":"niels-emmer/demo"}}'
SIG=$(printf '%s' "$BODY" | openssl dgst -sha256 -hmac "$SECRET" | sed 's/^.* //')
curl -fsS -X POST "$BASE/webhooks/github" -H 'Content-Type: application/json' \
  -H "X-Hub-Signature-256: sha256=$SIG" -H 'X-GitHub-Event: push' -H 'X-GitHub-Delivery: d1' \
  -d "$BODY"
```

## Limits / errors

- Body cap 1 MiB. Payload cap 16 384 bytes. Retention prune: `RETENTION_DAYS` (default 30), hourly.
- Validation errors → `{"error":"…"}` (400 / `isError: true` in MCP). Unknown tool → `isError: true`.
