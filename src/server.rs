//! MCP server implementation for signalhub (rmcp `ServerHandler` + tool dispatch).

use crate::store::Store;
use agent_infra_kit::args::{self, Args};
use agent_infra_kit::mcp::{err_json, ok_json, schema, tool};
use rmcp::model::*;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const HELP: &str = r#"# signalhub — durable event inbox for agents

An append-only event log with cursors, so agents can publish and read signals
(agent notes, MQTT, GitHub webhooks, CI, health probes…) without polling blindly.

## When to use
- Waiting for another agent, CI, a webhook, or a long job instead of sleep-polling:
  `wait_for_events` (≤25 s) or `events_since` (carry `next_cursor`).
- Sending a handoff, blocker, finding or outcome: `publish` a concise `agent.note`
  (subject = repo/task; payload small, no secrets or personal data).
- On session start or when taking over work: `events_since` for relevant
  `agent.*` / `ci.*` / `deploy.*` events; `topics` to see what is flowing.

## Tools
- `publish(type, subject?, payload?, source?, dedupe_key?)` → `{id, duplicate}`.
  `type` = `[a-z0-9_.-]{1,100}` (e.g. `agent.note`, `ci.failed`, `mqtt.sensors.power.p1meter.actual_consumption`).
  `dedupe_key` makes republishing idempotent. Payload ≤ 16 KB serialised.
- `events_since(after_id?, types?, subject?, limit?)` → `{events, count, next_cursor}`.
  `types` is a list of exact types; `subject` an exact match; limit default 100 (cap 200). Oldest first.
- `wait_for_events(after_id?, types?, subject?, timeout_seconds?)` → same shape with
  `timed_out: false` as soon as matching events exist, or `{events:[], timed_out:true}`
  after `timeout_seconds` (1–25, default 10).
- `get_event(id)` → one event, or error `event not found`.
- `topics()` → counts and time range per type.
- `help` → this guide.

## HTTP (same bearer)
- `POST /v1/events` body `{type, subject?, payload?, source?, dedupe_key?}`
- `GET /v1/events?after_id=&type=a,b&subject=&limit=`
- `GET /v1/events/{id}` · `GET /v1/topics`
- `POST /webhooks/github` — HMAC-signed (X-Hub-Signature-256), no bearer; 503 when unconfigured.
- `GET /healthz` (open) · `GET /openapi.json`

## Adapters
- MQTT subscriber (mosquitto): default `sensors/power/p1meter/#` → type `mqtt.<topic with / -> .>`,
  subject = topic, payload `{text, value?, topic}`.
- GitHub webhook receiver: type `github.<event>`, subject = repo full_name, dedupe on delivery id.
"#;

#[derive(Clone)]
pub struct SignalhubServer {
    pub store: Arc<Store>,
}

impl SignalhubServer {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }

    pub fn tool_defs() -> Vec<Tool> {
        vec![
            tool(
                "help",
                "Return the onboarding and usage guide for signalhub.",
                schema(json!({}), &[]),
            ),
            tool(
                "publish",
                "Use to publish handoffs, blockers, findings and outcomes concisely (e.g. type agent.note, subject repo/task; payload ≤16 KB; no secrets or personal data; dedupe_key makes republishing idempotent). Returns {id, duplicate}.",
                schema(
                    json!({
                        "type": {"type": "string", "description": "[a-z0-9_.-]{1,100}, e.g. agent.note, ci.failed"},
                        "subject": {"type": "string", "description": "Who/what it is about (optional, <=200 chars)"},
                        "payload": {"description": "Any JSON value (<=16 KB serialised)"},
                        "source": {"type": "string", "description": "Producer label (optional)"},
                        "dedupe_key": {"type": "string", "description": "Optional dedupe key (<=100 chars)"}
                    }),
                    &["type"],
                ),
            ),
            tool(
                "events_since",
                "Use at session start/takeover or to catch up on agent.*/ci.*/deploy.* events; oldest first, carry next_cursor. Reads events with id > after_id, filtered by exact types and/or subject.",
                schema(
                    json!({
                        "after_id": {"type": "integer", "description": "Cursor: last id seen (default 0)"},
                        "types": {"type": "array", "items": {"type": "string"}, "description": "Exact type filter"},
                        "subject": {"type": "string"},
                        "limit": {"type": "integer", "description": "Default 100, cap 200"}
                    }),
                    &[],
                ),
            ),
            tool(
                "wait_for_events",
                "Use INSTEAD of sleep-polling while waiting for an agent, CI, a webhook or a long job (timeout 1-25 s). Blocks until at least one matching event exists; returns {events, next_cursor, timed_out}.",
                schema(
                    json!({
                        "after_id": {"type": "integer", "description": "Cursor (default 0)"},
                        "types": {"type": "array", "items": {"type": "string"}},
                        "subject": {"type": "string"},
                        "timeout_seconds": {"type": "integer", "description": "1-25 (default 10)"}
                    }),
                    &[],
                ),
            ),
            tool(
                "get_event",
                "Fetch one event by id when events_since returns it.",
                schema(json!({"id": {"type": "integer"}}), &["id"]),
            ),
            tool(
                "topics",
                "Inspect what event types exist and their time ranges (use before filtering by type).",
                schema(json!({}), &[]),
            ),
        ]
    }

    fn arg_err(e: String) -> anyhow::Error {
        anyhow::anyhow!(e)
    }

    fn to_i64(v: u64) -> i64 {
        v.min(i64::MAX as u64) as i64
    }

    pub async fn dispatch(&self, name: &str, args: &Args) -> CallToolResult {
        match self.dispatch_inner(name, args).await {
            Ok(value) => ok_json(value),
            Err(err) => err_json(err.to_string()),
        }
    }

    async fn dispatch_inner(&self, name: &str, args: &Args) -> anyhow::Result<Value> {
        match name {
            "help" => Ok(json!({"help": HELP})),
            "publish" => {
                let event_type = args::require_str(args, "type").map_err(Self::arg_err)?;
                let subject = args::opt_str(args, "subject").map_err(Self::arg_err)?;
                let source = args::opt_str(args, "source").map_err(Self::arg_err)?;
                let dedupe_key = args::opt_str(args, "dedupe_key").map_err(Self::arg_err)?;
                let payload = args.get("payload").cloned().unwrap_or(Value::Null);
                self.store.publish(
                    &event_type,
                    subject.as_deref(),
                    &payload,
                    source.as_deref(),
                    dedupe_key.as_deref(),
                )
            }
            "events_since" => {
                let after_id = args::opt_u64(args, "after_id")
                    .map_err(Self::arg_err)?
                    .map(Self::to_i64)
                    .unwrap_or(0);
                let types = args::opt_string_list(args, "types").map_err(Self::arg_err)?;
                let subject = args::opt_str(args, "subject").map_err(Self::arg_err)?;
                let limit = args::opt_u64(args, "limit").map_err(Self::arg_err)?;
                self.store
                    .query_since(after_id, types.as_deref(), subject.as_deref(), limit)
            }
            "wait_for_events" => {
                let after_id = args::opt_u64(args, "after_id")
                    .map_err(Self::arg_err)?
                    .map(Self::to_i64)
                    .unwrap_or(0);
                let types = args::opt_string_list(args, "types").map_err(Self::arg_err)?;
                let subject = args::opt_str(args, "subject").map_err(Self::arg_err)?;
                let timeout_seconds = args::opt_u64(args, "timeout_seconds")
                    .map_err(Self::arg_err)?
                    .unwrap_or(10)
                    .clamp(1, 25);
                let deadline = Instant::now() + Duration::from_secs(timeout_seconds);
                loop {
                    let result = self.store.query_since(
                        after_id,
                        types.as_deref(),
                        subject.as_deref(),
                        None,
                    )?;
                    let count = result.get("count").and_then(Value::as_u64).unwrap_or(0);
                    if count > 0 {
                        return Ok(result);
                    }
                    if Instant::now() >= deadline {
                        return Ok(json!({
                            "events": [],
                            "count": 0,
                            "next_cursor": after_id,
                            "timed_out": true
                        }));
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
            "get_event" => {
                let id = args::require_u64(args, "id").map_err(Self::arg_err)?;
                let id = Self::to_i64(id);
                match self.store.get_event(id)? {
                    Some(event) => Ok(event),
                    None => Err(anyhow::anyhow!("event not found: {id}")),
                }
            }
            "topics" => self.store.topics(),
            other => Err(anyhow::anyhow!("unknown tool: {other}")),
        }
    }
}

impl ServerHandler for SignalhubServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("signalhub", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Durable event inbox for agents. Call `help` first. Use INSTEAD of sleep-polling when waiting for another agent, CI, a webhook, or a long job: wait_for_events/events_since. Publish concise messages for handoffs, blockers, findings and outcomes (type agent.note); use get_event/topics to inspect.",
            )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(Self::tool_defs()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = request.arguments.unwrap_or_default();
        let result = self.dispatch(&request.name, &args).await;
        Ok(result.into())
    }
}
