//! Signed GitHub webhook handling (HMAC-SHA256, fail-closed, payload cap).

use crate::store::{validate_type, Store, MAX_PAYLOAD_BYTES};
use axum::http::{HeaderMap, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// HMAC-SHA256 (RFC 2104) using SHA-256, returning lowercase hex.
pub fn hmac_sha256_hex(secret: &[u8], message: &[u8]) -> String {
    const BLOCK: usize = 64;
    let mut key = if secret.len() > BLOCK {
        let mut h = Sha256::new();
        h.update(secret);
        h.finalize().to_vec()
    } else {
        secret.to_vec()
    };
    key.resize(BLOCK, 0);
    let mut ipad = Vec::with_capacity(BLOCK + message.len());
    let mut opad = Vec::with_capacity(BLOCK + 32);
    for b in &key {
        ipad.push(b ^ 0x36);
        opad.push(b ^ 0x5c);
    }
    ipad.extend_from_slice(message);
    let mut inner = Sha256::new();
    inner.update(&ipad);
    opad.extend_from_slice(&inner.finalize());
    let mut outer = Sha256::new();
    outer.update(&opad);
    hex(&outer.finalize())
}

/// Verify `X-Hub-Signature-256: sha256=<hex>` in constant time.
pub fn verify_signature(secret: &str, body: &[u8], signature_header: &str) -> bool {
    let Some(provided) = signature_header.strip_prefix("sha256=") else {
        return false;
    };
    let expected = hmac_sha256_hex(secret.as_bytes(), body);
    expected.len() == provided.len() && bool::from(expected.as_bytes().ct_eq(provided.as_bytes()))
}

fn sanitize_event_type(event: &str) -> String {
    let cleaned: String = event
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('-').to_string();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

/// Handle a GitHub webhook delivery: verify the signature, map it to an event, publish it.
pub fn handle_github(
    secret: &str,
    headers: &HeaderMap,
    body: &[u8],
    store: &Store,
) -> Result<Value, (StatusCode, String)> {
    let signature = headers
        .get("x-hub-signature-256")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                "missing X-Hub-Signature-256".to_string(),
            )
        })?;
    if !verify_signature(secret, body, signature) {
        return Err((StatusCode::UNAUTHORIZED, "invalid signature".to_string()));
    }
    let event = headers
        .get("x-github-event")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("unknown");
    let delivery = headers
        .get("x-github-delivery")
        .and_then(|v| v.to_str().ok())
        .map(|d| format!("gh:{d}"));
    let payload: Value = serde_json::from_slice(body)
        .map_err(|_| (StatusCode::BAD_REQUEST, "invalid JSON body".to_string()))?;
    let repo = payload
        .get("repository")
        .and_then(|r| r.get("full_name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let type_ = format!("github.{}", sanitize_event_type(event));
    if validate_type(&type_).is_err() {
        return Err((StatusCode::BAD_REQUEST, "invalid event type".to_string()));
    }
    let stored_payload = if body.len() <= MAX_PAYLOAD_BYTES {
        payload
    } else {
        json!({
            "truncated": true,
            "repository": repo,
            "action": payload.get("action").cloned().unwrap_or(Value::Null)
        })
    };
    store
        .publish(
            &type_,
            repo.as_deref(),
            &stored_payload,
            Some("github"),
            delivery.as_deref(),
        )
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_sha256_matches_rfc4231_vector() {
        // RFC 4231 test case 2: key "Jefe", data "what do ya want for nothing?"
        assert_eq!(
            hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn verify_signature_accepts_valid_and_rejects_tampered() {
        let secret = "test-secret";
        let body = br#"{"ref":"refs/heads/main"}"#;
        let sig = format!("sha256={}", hmac_sha256_hex(secret.as_bytes(), body));
        assert!(verify_signature(secret, body, &sig));
        assert!(!verify_signature(secret, b"tampered", &sig));
        assert!(!verify_signature("wrong-secret", body, &sig));
        assert!(!verify_signature(secret, body, "md5=abc"));
    }

    #[test]
    fn sanitizes_event_types() {
        assert_eq!(sanitize_event_type("pull_request"), "pull_request");
        assert_eq!(sanitize_event_type("Workflow Run"), "workflow-run");
        assert_eq!(sanitize_event_type("???"), "unknown");
    }
}
