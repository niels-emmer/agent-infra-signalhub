//! Event-store tests against a real SQLite database.

use agent_infra_kit::sqlite::Db;
use rusqlite::params;
use serde_json::json;
use signalhub::store::Store;

fn new_store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Db::open(dir.path().join("signalhub.db")).expect("open db");
    (Store::new(db).expect("store"), dir)
}

#[test]
fn publish_query_cursor_filters_and_limit() {
    let (store, _dir) = new_store();
    let a = store
        .publish(
            "agent.note",
            Some("alpha"),
            &json!({"msg":"one"}),
            Some("test"),
            None,
        )
        .unwrap();
    let b = store
        .publish(
            "ci.failed",
            Some("repo-x"),
            &json!({"run":1}),
            Some("ci"),
            None,
        )
        .unwrap();
    let c = store
        .publish(
            "agent.note",
            Some("beta"),
            &json!({"msg":"two"}),
            Some("test"),
            None,
        )
        .unwrap();
    assert_eq!(a["duplicate"], false);
    let id_a = a["id"].as_i64().unwrap();
    let id_c = c["id"].as_i64().unwrap();
    assert!(id_c > b["id"].as_i64().unwrap());

    let all = store.query_since(0, None, None, None).unwrap();
    assert_eq!(all["count"], 3);
    assert_eq!(all["next_cursor"], id_c);
    assert_eq!(all["events"][0]["payload"]["msg"], "one");
    assert_eq!(all["events"][0]["source"], "test");

    let after = store.query_since(id_a, None, None, None).unwrap();
    assert_eq!(after["count"], 2);
    assert_eq!(after["events"][0]["type"], "ci.failed");

    let by_type = store
        .query_since(0, Some(&["agent.note".to_string()]), None, None)
        .unwrap();
    assert_eq!(by_type["count"], 2);
    let by_subject = store.query_since(0, None, Some("repo-x"), None).unwrap();
    assert_eq!(by_subject["count"], 1);
    let limited = store.query_since(0, None, None, Some(1)).unwrap();
    assert_eq!(limited["count"], 1);
    assert_eq!(limited["next_cursor"], id_a);
}

#[test]
fn dedupe_key_makes_publish_idempotent() {
    let (store, _dir) = new_store();
    let first = store
        .publish("ci.done", None, &json!({}), None, Some("k1"))
        .unwrap();
    let second = store
        .publish("ci.done", None, &json!({}), None, Some("k1"))
        .unwrap();
    assert_eq!(first["duplicate"], false);
    assert_eq!(second["duplicate"], true);
    assert_eq!(first["id"], second["id"]);
    let all = store.query_since(0, None, None, None).unwrap();
    assert_eq!(all["count"], 1);
}

#[test]
fn validates_type_subject_payload_and_dedupe() {
    let (store, _dir) = new_store();
    assert!(store
        .publish("Bad Type", None, &json!({}), None, None)
        .is_err());
    assert!(store.publish("", None, &json!({}), None, None).is_err());
    assert!(store
        .publish("ok.type", Some(&"x".repeat(201)), &json!({}), None, None)
        .is_err());
    assert!(store
        .publish(
            "ok.type",
            None,
            &json!({"big":"x".repeat(20_000)}),
            None,
            None
        )
        .is_err());
    assert!(store
        .publish("ok.type", None, &json!({}), None, Some(&"k".repeat(101)))
        .is_err());
    assert!(store
        .publish("ok.type", None, &json!({"ok":true}), None, None)
        .is_ok());
}

#[test]
fn get_event_topics_and_prune() {
    let (store, _dir) = new_store();
    let a = store
        .publish("agent.note", None, &json!({"a":1}), None, None)
        .unwrap();
    store
        .publish("agent.note", None, &json!({"a":2}), None, None)
        .unwrap();
    store
        .publish("ci.failed", None, &json!({}), None, None)
        .unwrap();
    let id = a["id"].as_i64().unwrap();
    let one = store.get_event(id).unwrap().unwrap();
    assert_eq!(one["payload"]["a"], 1);
    assert!(store.get_event(999_999).unwrap().is_none());

    let topics = store.topics().unwrap();
    assert_eq!(topics["count"], 2);
    assert_eq!(topics["topics"][0]["type"], "agent.note");
    assert_eq!(topics["topics"][0]["count"], 2);

    // Prune: age all events into the past.
    store
        .db()
        .with(|conn| {
            conn.execute("UPDATE events SET at = ?1", params![1i64])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(store.prune(30).unwrap(), 3);
    assert_eq!(store.query_since(0, None, None, None).unwrap()["count"], 0);
}
