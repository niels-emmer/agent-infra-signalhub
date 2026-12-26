# Threat model — signalhub

Scope: a LAN-only, bearer-token-protected append-only event log with an MQTT subscriber (LAN mosquitto) and an HMAC-signed GitHub webhook receiver.

## Assets
- The bearer token (publish/read/delete-adjacent control via retention).
- Event payloads (agent notes, GitHub payloads, sensor readings; may contain internal info).
- Availability (event log, retention).
- The optional `GITHUB_WEBHOOK_SECRET`.

## Trust boundaries
- Internet ↔ LAN: not exposed; compose binds `192.168.101.252:8792` only, no NPM. GitHub cannot reach the webhook until exposed later.
- Agents ↔ signalhub: bearer on every path except `/healthz` and `/webhooks/github`.
- GitHub ↔ webhook: HMAC-SHA256 signature over the raw body (constant-time compare); fail-closed 503 without a secret.
- mosquitto ↔ signalhub: message payloads are untrusted (LAN broker allows anonymous) — capped, stored as JSON, never executed.
- Container ↔ host: non-root uid 10001, read_only rootfs, cap_drop ALL, no-new-privileges.

## STRIDE

| Threat | Vector | Mitigation |
| --- | --- | --- |
| Spoofing | Unauthorized publishes to `/mcp`/`/v1` | Bearer required, constant-time compare, fail-closed token, 0600 env files. Webhook: HMAC signature; delivery-id dedupe. |
| Tampering | Forged GitHub delivery or MQTT injection | Signature verification fails closed; MQTT payloads are just events (no execution) and cap-limited. |
| Repudiation | Who published what | Events have `source` and `at`; bearer routes have no per-agent identity (single token) — AR-1. |
| Information disclosure | Event payloads visible to token holders; tokens leaked | Token gated; never logged; payloads capped. GitHub body truncated when >16 KB. |
| Denial of service | Event flooding / huge payloads / unbounded wait | Payload cap 16 384 bytes; body cap 1 MiB; `wait_for_events` timeout ≤25 s; retention prune; mem/pids/cpu limits. No rate limit — AR-2. |
| Elevation | — | No shell/file endpoints; container isolated. |

## Accepted risks
- **AR-1** — single shared bearer token; no per-agent identity on events other than the optional `source` string.
- **AR-2** — no rate limiting; a token holder can publish many events (or MQTT partner can flood). Disk bounded by retention + `mem_limit`; not a strong cap.
- **AR-3** — MQTT is plain, unauthenticated, LAN-only; broker allows anonymous. Message contents are untrusted.
- **AR-4** — `after_id` is a client cursor; no deletion/expiry semantics per consumer.
- **AR-5** — GitHub webhook is unreachable from the internet today; when exposed later, the HMAC secret + 1 MiB body cap are the controls.
- **AR-6** — events store raw payload text (could include sensitive data an agent publishes); treat the DB volume accordingly (no automatic offsite backup for this service).
- **AR-7** — `wait_for_events` holds a request up to 25 s and polls every 500 ms against SQLite (mutex); a few concurrent waits can queue. Fine for LAN agent counts.

## Residual
No per-agent attribution, no rate limiting, no encryption at rest, no backup story beyond the Docker volume.
