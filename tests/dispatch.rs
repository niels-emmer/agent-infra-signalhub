//! MCP dispatch integration tests for signalhub.

use agent_infra_kit::sqlite::Db;
use rmcp::model::CallToolResult;
use serde_json::{json, Map, Value};
use signalhub::server::SignalhubServer;
use signalhub::store::Store;
use std::collections::BTreeSet;
use std::sync::Arc;

fn server() -> (SignalhubServer, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Db::open(dir.path().join("signalhub.db")).expect("open db");
    let store = Arc::new(Store::new(db).expect("store"));
    (SignalhubServer::new(store), dir)
}

fn as_args(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn structured(result: CallToolResult) -> Value {
    result
        .structured_content
        .unwrap_or_else(|| json!({"error": "no structured content"}))
}

#[test]
fn tool_defs_cover_the_public_surface() {
    let names: BTreeSet<String> = SignalhubServer::tool_defs()
        .iter()
        .map(|t| t.name.to_string())
        .collect();
    let expected: BTreeSet<String> = [
        "help",
        "publish",
        "events_since",
        "wait_for_events",
        "get_event",
        "topics",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(names, expected);
}

#[test]
fn usage_contract_triggers_are_advertised() {
    use rmcp::ServerHandler;

    let (server, _dir) = server();
    let instructions = server
        .get_info()
        .instructions
        .expect("server instructions set");
    assert!(instructions.contains("INSTEAD of sleep-polling"));
    assert!(instructions.contains("handoffs"));
    assert!(instructions.contains("agent.note"));

    let defs = SignalhubServer::tool_defs();
    let desc = |name: &str| -> String {
        defs.iter()
            .find(|t| t.name == name)
            .and_then(|t| t.description.as_deref())
            .unwrap_or("")
            .to_string()
    };
    let publish = desc("publish");
    assert!(publish.contains("handoffs"));
    assert!(publish.contains("no secrets"));
    assert!(publish.contains("dedupe_key"));
    let wait = desc("wait_for_events");
    assert!(wait.contains("INSTEAD of sleep-polling"));
    assert!(wait.contains("1-25"));
    let since = desc("events_since");
    assert!(since.contains("next_cursor"));
    assert!(since.contains("agent.*/ci.*/deploy.*"));
    assert!(desc("topics").contains("before filtering by type"));

    assert!(signalhub::server::HELP.contains("## When to use"));
    assert!(signalhub::server::HELP.contains("wait_for_events"));
}

#[tokio::test]
async fn dispatch_publish_read_topics() {
    let (server, _dir) = server();
    let help = structured(server.dispatch("help", &as_args(json!({}))).await);
    assert!(help["help"].as_str().unwrap_or("").contains("signalhub"));

    let published = structured(
        server
            .dispatch(
                "publish",
                &as_args(json!({"type": "agent.note", "subject": "demo", "payload": {"msg": "hi"}, "dedupe_key": "d1"})),
            )
            .await,
    );
    assert_eq!(published["duplicate"], false);
    let id = published["id"].as_i64().unwrap();

    let dup = structured(
        server
            .dispatch(
                "publish",
                &as_args(json!({"type": "agent.note", "subject": "demo", "payload": {"msg": "hi"}, "dedupe_key": "d1"})),
            )
            .await,
    );
    assert_eq!(dup["duplicate"], true);
    assert_eq!(dup["id"].as_i64().unwrap(), id);

    let listed = structured(
        server
            .dispatch("events_since", &as_args(json!({"after_id": 0})))
            .await,
    );
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["events"][0]["payload"]["msg"], "hi");

    let got = structured(
        server
            .dispatch("get_event", &as_args(json!({"id": id})))
            .await,
    );
    assert_eq!(got["id"], id);

    let topics = structured(server.dispatch("topics", &as_args(json!({}))).await);
    assert_eq!(topics["topics"][0]["type"], "agent.note");

    let missing = server
        .dispatch("get_event", &as_args(json!({"id": 123456})))
        .await;
    assert_eq!(missing.is_error, Some(true));

    let bad = structured(
        server
            .dispatch("publish", &as_args(json!({"type": "Bad Type"})))
            .await,
    );
    assert!(bad["error"].as_str().unwrap_or("").contains("type"));
    let unknown = server.dispatch("nope", &as_args(json!({}))).await;
    assert_eq!(unknown.is_error, Some(true));
}

#[tokio::test]
async fn wait_for_events_times_out_and_wakes() {
    let (server, _dir) = server();

    // Empty log: wait times out.
    let timeout = structured(
        server
            .dispatch(
                "wait_for_events",
                &as_args(json!({"after_id": 0, "timeout_seconds": 1})),
            )
            .await,
    );
    assert_eq!(timeout["timed_out"], true);
    assert_eq!(timeout["count"], 0);

    // A pending waiter wakes when an event arrives.
    let srv2 = server.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let _ = srv2
            .dispatch(
                "publish",
                &as_args(json!({"type": "agent.note", "payload": {"wake": true}})),
            )
            .await;
    });
    let woke = structured(
        server
            .dispatch(
                "wait_for_events",
                &as_args(json!({"after_id": 0, "timeout_seconds": 3})),
            )
            .await,
    );
    assert_eq!(woke["timed_out"], false);
    assert_eq!(woke["count"], 1);
    assert_eq!(woke["events"][0]["payload"]["wake"], true);
}
