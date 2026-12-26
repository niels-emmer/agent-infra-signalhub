# Architecture

```
agents ──POST /mcp | /v1/events (bearer)──▶ axum app (src/app.rs)
                                              ├─ /healthz (open)
                                              ├─ /openapi.json · / · /mcp · /v1/events · /v1/events/{id} · /v1/topics
                                              └─ POST /webhooks/github (HMAC-SHA256, no bearer; 503 if secret unset)
                                                                    │
                                                   SignalhubServer::dispatch (src/server.rs)
                                                                    │
                                                   Store (src/store.rs) → SQLite /data/signalhub.db
                                                                    ▲
   mosquitto ── MQTT subscribe (src/mqtt.rs) ─────────────────────┘   (hourly prune task)
```

- **Store**: `events(id, at, type, subject, source, payload JSON, dedupe_key UNIQUE)`. Publish validates type/subject/source/dedupe and caps the serialised payload at 16 KB; a known `dedupe_key` returns the existing id with `duplicate: true`.
- **Cursors**: events are read strictly `id > after_id`, oldest first; `next_cursor` is the highest id returned (or `after_id`). `wait_for_events` polls `query_since` every 500 ms until timeout (1–25 s).
- **MQTT**: `rumqttc` (plain MQTT — TLS features disabled to avoid old rustls advisories) subscribes on `MQTT_URL`/`MQTT_TOPICS`; topic `/` → `.` in the type, `subject` keeps the raw topic; reconnects after 5 s on error.
- **GitHub webhook**: manual HMAC-SHA256 (`webhook::hmac_sha256_hex`, sha2 0.11), constant-time compare via `subtle`; payload stored whole if ≤16 KB else a `{truncated, repository, action}` summary; dedupe on delivery id.
- **Prune**: hourly delete of events older than `RETENTION_DAYS`.
- **OpenAPI**: `tool_defs()` feeds both `tools/list` and `x-mcp-tools`.
