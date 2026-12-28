# Decision log — signalhub

## 2026-12-28 — agent usage contract (three layers)

- **Problem:** the tools existed but nothing told an agent *when* to reach for signalhub; agents sleep-polled instead of calling `wait_for_events`, and handoffs were not published.
- **Layer 1 — universal, server-side:** MCP `instructions` (sent on `initialize`), tool descriptions and the `help` text carry the when-to-use triggers. Every MCP client sees them with no install step. `tests/dispatch.rs` asserts the trigger phrases so they cannot drift.
- **Layer 2 — always-on, install-time:** `AGENT-USAGE.md` holds the same triggers as a delimited block (`agent-infra:signalhub:start`/`end`); `INSTALL.md`'s Ask-your-agent prompt and manual steps copy it into the host's global instructions (OpenCode `instructions` array, or `AGENTS.md`/`CLAUDE.md`). Delimiters make re-install replace the block instead of duplicating it, and offboarding removes it cleanly.
- **Layer 3 — no cross-service coupling:** signalhub does not reference other agent-infra services or read their config; the combined suite contract lives in the umbrella repo. Each service ships its own block.
- **Rejected:** a single shared instructions file across services (couples releases); relying on tool descriptions alone (only seen when the agent already decided to call a tool).

## 2026-12-26 — initial design

- **Store:** append-only `events` table with autoincrement `id` as cursor; `type`, `subject`, `source`, `payload` JSON, `dedupe_key` UNIQUE. Payload cap 16 KB; type `[a-z0-9_.-]{1,100}`. Rejected: separate tables per type / a Postgres queue.
- **Read model:** `events_since(after_id)` oldest-first with exact `types` list + `subject` filter + limit (default 100, cap 200); `wait_for_events` polls every 500 ms up to 25 s. `next_cursor` = max id seen. Rejected: server-side subscriptions (clients keep cursors).
- **MQTT adapter:** `rumqttc 0.24` with **`default-features = false`** — the default `use-rustls` feature pulled rustls 0.22 + rustls-webpki 0.102 with 7 known RUSTSEC advisories in `cargo audit`; the broker is plain LAN MQTT so TLS is not needed. Plain `mqtt://`; topics `/` → `.` in the event type; subject = raw topic; payload `{text, value?, topic}`; reconnect 5 s.
- **GitHub receiver:** manual HMAC-SHA256 (RFC 2104) built on sha2 0.11 (avoids hmac/digest version friction), constant-time compare via `subtle`; verified against RFC 4231 test vector 2. Fail-closed 503 when `GITHUB_WEBHOOK_SECRET` unset; 401 bad signature; 400 bad JSON. Event type `github.<event>` (sanitized to `[a-z0-9_.-]`), subject = `repository.full_name`, dedupe `gh:<X-GitHub-Delivery>`. Payload stored whole when ≤16 KB, else `{truncated, repository, action}`. LAN-only means GitHub cannot deliver today; the endpoint is tested locally (future: expose via NPM).
- **Retention:** hourly prune of events older than `RETENTION_DAYS` (default 30).
- **MCP surface:** `help`, `publish`, `events_since`, `wait_for_events`, `get_event`, `topics` (6).
- **Local test quirk:** Rust binaries from the Mac shell cannot reach LAN IPs (dual-homed routing) — local MQTT smoke failed for network reasons, not code; MQTT verified on the server. Probe examples removed.
- **Kit:** `agent-infra-kit` `kit-v0.1.2`; container rust 1.91 → debian-bookworm-slim, uid 10001, read_only, cap_drop ALL, LAN-only bind.

## 2026-12-26 — security audit + verification

@security-auditor: **PASSED** — no blocking findings. RCA 2104 HMAC verified, webhook fail-closed (503 unset / 401 bad signature / 400 bad JSON), signature checked before JSON parse, payload cap + body cap, SQL parameterised (dynamic IN placeholders), dedupe race-free under the single DB mutex, no secret logging, container hardening. Advisories (non-blocking): unauthenticated webhook has no rate limit (LAN-only; limit before public forward); wait_for_events holds up to 25 s (AR-7); no publish rate limit (AR-2); plain anonymous MQTT (AR-3); `parse_mqtt_url` logs the raw URL on failure (no credentials today); tag-pinned CI actions; chrono warning.

MQTT adapter verified live on server: signalhub connected as `agent-infra-signalhub`; a synthetic `sensors/power/p1meter/test_probe` message produced event `mqtt.sensors.power.p1meter.test_probe` `{text:"123.5", value:123.5, topic}` source `mqtt`. The P1 meter (192.0.2.101) itself was NOT publishing during verification (ping loss, no broker traffic on `#`) — real readings will flow when the device resumes.
