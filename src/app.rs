//! HTTP + MCP router for signalhub: /healthz, /openapi.json, /mcp, /v1/events, /v1/topics, /webhooks/github.

use crate::server::SignalhubServer;
use crate::store::Store;
use crate::webhook;
use agent_infra_kit::args;
use agent_infra_kit::http;
use agent_infra_kit::mcp::RequestAuth;
use agent_infra_kit::openapi::build_openapi;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{any, get, post};
use axum::{middleware, Router};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::StreamableHttpService;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;
use tower::Service;
use tower_http::limit::RequestBodyLimitLayer;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<Store>,
    pub token: Arc<String>,
    pub started: Instant,
    pub openapi: Arc<Value>,
    pub webhook_secret: Arc<Option<String>>,
    pub mcp: StreamableHttpService<SignalhubServer, LocalSessionManager>,
}

pub fn build_state(
    store: Arc<Store>,
    token: String,
    webhook_secret: Option<String>,
    public_base_url: &str,
) -> AppState {
    let server_store = store.clone();
    let mcp = StreamableHttpService::new(
        move || Ok(SignalhubServer::new(server_store.clone())),
        Arc::new(LocalSessionManager::default()),
        http::streamable_config(&[]),
    );
    let openapi = build_openapi(
        "signalhub",
        VERSION,
        "Durable event inbox for agents. MCP (Streamable HTTP, JSON-RPC 2.0) at POST /mcp; everything except GET /healthz and POST /webhooks/github requires a bearer token. The x-mcp-tools extension lists the MCP tools and their JSON Schemas.",
        public_base_url,
        &SignalhubServer::tool_defs(),
        api_paths(),
    );
    AppState {
        store,
        token: Arc::new(token),
        started: Instant::now(),
        openapi: Arc::new(openapi),
        webhook_secret: Arc::new(webhook_secret),
        mcp,
    }
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/openapi.json", get(openapi_handler))
        .route("/", get(root))
        .route("/mcp", any(mcp_handler))
        .route("/v1/events", get(list_events).post(publish_event))
        .route("/v1/events/{id}", get(get_event))
        .route("/v1/topics", get(topics_handler))
        .route("/webhooks/github", post(github_webhook))
        .layer(RequestBodyLimitLayer::new(1024 * 1024))
        .layer(middleware::from_fn(http::security_headers))
        .with_state(state)
}

fn api_paths() -> Value {
    json!({
        "/v1/events": {
            "get": {
                "summary": "Read events (query: after_id, type=a,b, subject, limit)",
                "responses": {"200": {"description": "Events + next_cursor"}, "401": {"description": "Unauthorized"}}
            },
            "post": {
                "summary": "Publish an event: {type, subject?, payload?, source?, dedupe_key?}",
                "responses": {"200": {"description": "{id, duplicate}"}, "400": {"description": "Invalid request"}, "401": {"description": "Unauthorized"}}
            }
        },
        "/v1/events/{id}": {
            "get": {"summary": "Get one event", "responses": {"200": {"description": "Event"}, "404": {"description": "Not found"}}}
        },
        "/v1/topics": {
            "get": {"summary": "Event types with counts and time ranges", "responses": {"200": {"description": "Topics"}}}
        },
        "/webhooks/github": {
            "post": {
                "summary": "Signed GitHub webhook receiver (HMAC-SHA256 X-Hub-Signature-256; no bearer; 503 when GITHUB_WEBHOOK_SECRET unset)",
                "responses": {"200": {"description": "{id, duplicate}"}, "401": {"description": "Invalid or missing signature"}, "503": {"description": "Webhook not configured"}}
            }
        }
    })
}

async fn healthz(State(st): State<AppState>) -> Json<Value> {
    Json(http::health_json(VERSION, st.started.elapsed()))
}

async fn openapi_handler(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    Json((*st.openapi).clone()).into_response()
}

async fn root(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    Json(json!({
        "service": "signalhub",
        "version": VERSION,
        "description": "Durable event inbox for agents",
        "docs": "https://github.com/niels-emmer/agent-infra-signalhub/blob/main/API.md",
        "mcp": "/mcp",
        "openapi": "/openapi.json",
        "health": "/healthz"
    }))
    .into_response()
}

async fn mcp_handler(
    State(st): State<AppState>,
    headers: HeaderMap,
    mut req: axum::extract::Request,
) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    req.extensions_mut()
        .insert(RequestAuth("default".to_string()));
    let mut service = st.mcp.clone();
    match service.call(req).await {
        Ok(resp) => resp.into_response(),
        Err(err) => {
            tracing::error!(%err, "mcp service error");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

fn json_or_error(result: anyhow::Result<Value>) -> Response {
    match result {
        Ok(value) => (StatusCode::OK, Json(value)).into_response(),
        Err(err) => {
            tracing::debug!(%err, "request error");
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": err.to_string()})),
            )
                .into_response()
        }
    }
}

fn bad_request(message: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error": message}))).into_response()
}

fn to_anyhow(e: String) -> anyhow::Error {
    anyhow::anyhow!(e)
}

#[derive(Deserialize)]
struct EventsQuery {
    after_id: Option<i64>,
    #[serde(rename = "type")]
    types: Option<String>,
    subject: Option<String>,
    limit: Option<u64>,
}

async fn list_events(
    State(st): State<AppState>,
    Query(q): Query<EventsQuery>,
    headers: HeaderMap,
) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    let types: Option<Vec<String>> = q.types.map(|s| {
        s.split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    });
    json_or_error(st.store.query_since(
        q.after_id.unwrap_or(0),
        types.as_deref(),
        q.subject.as_deref(),
        q.limit,
    ))
}

async fn publish_event(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    let Some(args) = body.as_object() else {
        return bad_request("request body must be a JSON object");
    };
    let result = (|| -> anyhow::Result<Value> {
        let event_type = args::require_str(args, "type").map_err(to_anyhow)?;
        let subject = args::opt_str(args, "subject").map_err(to_anyhow)?;
        let source = args::opt_str(args, "source").map_err(to_anyhow)?;
        let dedupe_key = args::opt_str(args, "dedupe_key").map_err(to_anyhow)?;
        let payload = args.get("payload").cloned().unwrap_or(Value::Null);
        st.store.publish(
            &event_type,
            subject.as_deref(),
            &payload,
            source.as_deref(),
            dedupe_key.as_deref(),
        )
    })();
    json_or_error(result)
}

async fn get_event(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    match st.store.get_event(id) {
        Ok(Some(event)) => (StatusCode::OK, Json(event)).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({"error": "event not found"})),
        )
            .into_response(),
        Err(err) => {
            tracing::error!(%err, "get_event failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error": "internal error"})),
            )
                .into_response()
        }
    }
}

async fn topics_handler(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if !http::authorized(&headers, &st.token) {
        return http::unauthorized();
    }
    json_or_error(st.store.topics())
}

/// Signed GitHub webhook receiver — no bearer; HMAC-SHA256 signature is the auth.
/// Fail-closed: 503 when `GITHUB_WEBHOOK_SECRET` is not configured.
async fn github_webhook(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(secret) = st.webhook_secret.as_ref().as_deref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error": "github webhook not configured"})),
        )
            .into_response();
    };
    match webhook::handle_github(secret, &headers, &body, &st.store) {
        Ok(value) => (StatusCode::OK, Json(value)).into_response(),
        Err((status, message)) => (status, Json(json!({"error": message}))).into_response(),
    }
}
