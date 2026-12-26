//! Append-only event store (SQLite): events, dedupe, filters, cursors, topics, prune.

use agent_infra_kit::sqlite::Db;
use anyhow::{bail, Result};
use rusqlite::params_from_iter;
use rusqlite::types::Value as SqlValue;
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SCHEMA: &[&str] = &["CREATE TABLE IF NOT EXISTS events (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        at INTEGER NOT NULL,
        type TEXT NOT NULL,
        subject TEXT,
        source TEXT,
        payload TEXT NOT NULL,
        dedupe_key TEXT UNIQUE
    );
    CREATE INDEX IF NOT EXISTS idx_events_type ON events(type);
    CREATE INDEX IF NOT EXISTS idx_events_subject ON events(subject);
    CREATE INDEX IF NOT EXISTS idx_events_at ON events(at);"];

pub const MAX_PAYLOAD_BYTES: usize = 16 * 1024;
pub const MAX_TYPE_LEN: usize = 100;
pub const MAX_SUBJECT_LEN: usize = 200;
pub const MAX_SOURCE_LEN: usize = 50;
pub const MAX_DEDUPE_LEN: usize = 100;
pub const DEFAULT_LIMIT: u64 = 100;
pub const MAX_LIMIT: u64 = 200;
pub const DEFAULT_RETENTION_DAYS: u64 = 30;

pub fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn valid_type_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-')
}

pub fn validate_type(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > MAX_TYPE_LEN || !value.chars().all(valid_type_char) {
        bail!("type must be 1-{MAX_TYPE_LEN} characters of [a-z0-9_.-]");
    }
    Ok(())
}

fn validate_optional_text(field: &str, value: Option<&str>, max_len: usize) -> Result<()> {
    if let Some(v) = value {
        if v.len() > max_len {
            bail!("{field} must be at most {max_len} characters");
        }
        if v.chars().any(char::is_control) {
            bail!("{field} must not contain control characters");
        }
    }
    Ok(())
}

fn row_to_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let payload_json: String = row.get(5)?;
    let payload: Value = serde_json::from_str(&payload_json).unwrap_or(Value::Null);
    Ok(json!({
        "id": row.get::<_, i64>(0)?,
        "at": row.get::<_, i64>(1)?,
        "type": row.get::<_, String>(2)?,
        "subject": row.get::<_, Option<String>>(3)?,
        "source": row.get::<_, Option<String>>(4)?,
        "payload": payload
    }))
}

#[derive(Clone)]
pub struct Store {
    db: Db,
}

impl Store {
    pub fn new(db: Db) -> Result<Self> {
        db.migrate(SCHEMA)?;
        Ok(Self { db })
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    /// Append an event. With a `dedupe_key` already seen, returns `{id, duplicate: true}`.
    pub fn publish(
        &self,
        event_type: &str,
        subject: Option<&str>,
        payload: &Value,
        source: Option<&str>,
        dedupe_key: Option<&str>,
    ) -> Result<Value> {
        validate_type(event_type)?;
        validate_optional_text("subject", subject, MAX_SUBJECT_LEN)?;
        validate_optional_text("source", source, MAX_SOURCE_LEN)?;
        validate_optional_text("dedupe_key", dedupe_key, MAX_DEDUPE_LEN)?;
        let payload_json = serde_json::to_string(payload)?;
        if payload_json.len() > MAX_PAYLOAD_BYTES {
            bail!("payload too large (max {MAX_PAYLOAD_BYTES} bytes serialised)");
        }
        let now = now_epoch();
        self.db.with(|conn| {
            if let Some(key) = dedupe_key {
                let existing: Option<i64> = conn
                    .query_row(
                        "SELECT id FROM events WHERE dedupe_key = ?1",
                        [key],
                        |r| r.get(0),
                    )
                    .ok();
                if let Some(id) = existing {
                    return Ok(json!({"id": id, "duplicate": true}));
                }
            }
            conn.execute(
                "INSERT INTO events (at, type, subject, source, payload, dedupe_key) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![now, event_type, subject, source, payload_json, dedupe_key],
            )?;
            let id = conn.last_insert_rowid();
            Ok(json!({"id": id, "duplicate": false}))
        })
    }

    /// Events with `id > after_id`, oldest first, filtered by optional types/subject.
    pub fn query_since(
        &self,
        after_id: i64,
        types: Option<&[String]>,
        subject: Option<&str>,
        limit: Option<u64>,
    ) -> Result<Value> {
        let limit = limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT) as i64;
        let mut conditions = vec!["id > ?".to_string()];
        let mut bind: Vec<SqlValue> = vec![SqlValue::Integer(after_id)];
        if let Some(subject) = subject {
            conditions.push("subject = ?".to_string());
            bind.push(SqlValue::Text(subject.to_string()));
        }
        if let Some(types) = types {
            if !types.is_empty() {
                let placeholders = vec!["?"; types.len()].join(",");
                conditions.push(format!("type IN ({placeholders})"));
                for t in types {
                    bind.push(SqlValue::Text(t.clone()));
                }
            }
        }
        let sql = format!(
            "SELECT id, at, type, subject, source, payload FROM events WHERE {} ORDER BY id ASC LIMIT ?",
            conditions.join(" AND ")
        );
        bind.push(SqlValue::Integer(limit));
        self.db.with(|conn| {
            let mut stmt = conn.prepare(&sql)?;
            let iter = stmt.query_map(params_from_iter(bind.iter()), row_to_event)?;
            let mut events = Vec::new();
            let mut next_cursor = after_id;
            for row in iter {
                let event = row?;
                if let Some(id) = event.get("id").and_then(Value::as_i64) {
                    next_cursor = next_cursor.max(id);
                }
                events.push(event);
            }
            let count = events.len();
            Ok(json!({
                "events": events,
                "count": count,
                "next_cursor": next_cursor,
                "timed_out": false
            }))
        })
    }

    /// One event by id (None if absent).
    pub fn get_event(&self, id: i64) -> Result<Option<Value>> {
        self.db.with(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, at, type, subject, source, payload FROM events WHERE id = ?1",
                    [id],
                    row_to_event,
                )
                .ok();
            Ok(row)
        })
    }

    /// Counts and time range per event type, busiest first.
    pub fn topics(&self) -> Result<Value> {
        self.db.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT type, count(*), max(at), min(at) FROM events GROUP BY type ORDER BY count(*) DESC, type LIMIT 100",
            )?;
            let iter = stmt.query_map([], |row| {
                Ok(json!({
                    "type": row.get::<_, String>(0)?,
                    "count": row.get::<_, i64>(1)?,
                    "last_at": row.get::<_, Option<i64>>(2)?,
                    "first_at": row.get::<_, Option<i64>>(3)?
                }))
            })?;
            let mut topics = Vec::new();
            for row in iter {
                topics.push(row?);
            }
            let count = topics.len();
            Ok(json!({"topics": topics, "count": count}))
        })
    }

    /// Delete events older than `retention_days`. Returns rows deleted.
    pub fn prune(&self, retention_days: u64) -> Result<usize> {
        let cutoff = now_epoch() - (retention_days as i64) * 86_400;
        self.db.with(|conn| {
            let deleted = conn.execute("DELETE FROM events WHERE at < ?1", [cutoff])?;
            Ok(deleted)
        })
    }
}
