//! GitHub webhook handling tests (HMAC signature, mapping, dedupe).

use agent_infra_kit::sqlite::Db;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use signalhub::store::Store;
use signalhub::webhook::{handle_github, hmac_sha256_hex};
use std::sync::Arc;

fn store() -> (Arc<Store>, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Db::open(dir.path().join("signalhub.db")).expect("open db");
    (Arc::new(Store::new(db).expect("store")), dir)
}

fn headers(secret: &str, body: &[u8]) -> HeaderMap {
    let mut h = HeaderMap::new();
    let sig = format!("sha256={}", hmac_sha256_hex(secret.as_bytes(), body));
    h.insert(
        HeaderName::from_static("x-hub-signature-256"),
        HeaderValue::from_str(&sig).unwrap(),
    );
    h.insert(
        HeaderName::from_static("x-github-event"),
        HeaderValue::from_static("push"),
    );
    h.insert(
        HeaderName::from_static("x-github-delivery"),
        HeaderValue::from_static("delivery-1"),
    );
    h
}

#[test]
fn valid_webhook_publishes_mapped_event_and_dedupes() {
    let (store, _dir) = store();
    let secret = "test-secret";
    let body = br#"{"ref":"refs/heads/main","repository":{"full_name":"niels-emmer/demo"}}"#;
    let h = headers(secret, body);
    let first = handle_github(secret, &h, body, &store).expect("valid delivery");
    assert_eq!(first["duplicate"], false);
    let id = first["id"].as_i64().unwrap();

    let event = store.get_event(id).unwrap().unwrap();
    assert_eq!(event["type"], "github.push");
    assert_eq!(event["subject"], "niels-emmer/demo");
    assert_eq!(event["source"], "github");
    assert_eq!(event["payload"]["ref"], "refs/heads/main");

    // Replaying the same delivery id is deduplicated.
    let replay = handle_github(secret, &h, body, &store).expect("replay");
    assert_eq!(replay["duplicate"], true);
    assert_eq!(replay["id"].as_i64().unwrap(), id);

    let all = store.query_since(0, None, None, None).unwrap();
    assert_eq!(all["count"], 1);
}

#[test]
fn invalid_signature_and_missing_header_rejected() {
    let (store, _dir) = store();
    let secret = "test-secret";
    let body = br#"{"repository":{"full_name":"a/b"}}"#;

    // Tampered body: signature no longer matches.
    let h = headers(secret, body);
    let err = handle_github(secret, &h, b"tampered", &store).unwrap_err();
    assert_eq!(err.0, StatusCode::UNAUTHORIZED);

    // Wrong secret.
    let err = handle_github("other-secret", &h, body, &store).unwrap_err();
    assert_eq!(err.0, StatusCode::UNAUTHORIZED);

    // Missing signature header.
    let mut empty = HeaderMap::new();
    empty.insert(
        HeaderName::from_static("x-github-event"),
        HeaderValue::from_static("push"),
    );
    let err = handle_github(secret, &empty, body, &store).unwrap_err();
    assert_eq!(err.0, StatusCode::UNAUTHORIZED);

    // Valid signature but invalid JSON body.
    let hs = headers(secret, b"not-json");
    let err = handle_github(secret, &hs, b"not-json", &store).unwrap_err();
    assert_eq!(err.0, StatusCode::BAD_REQUEST);
}
