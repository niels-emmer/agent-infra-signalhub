use agent_infra_kit::sqlite::Db;
use anyhow::{anyhow, Result};
use clap::{Parser, Subcommand};
use serde_json::Value;
use signalhub::app::{build_router, build_state};
use signalhub::config::Config;
use signalhub::store::Store;
use std::sync::Arc;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "signalhub",
    version,
    about = "Durable event inbox for agents — append-only event log, MQTT subscriber, signed GitHub webhook receiver"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the HTTP + MCP server (default).
    Serve,
    /// Probe the local health endpoint (container healthcheck).
    Healthcheck,
    /// Print the version.
    Version,
    /// Publish an event via the HTTP API.
    Publish {
        #[arg(value_name = "TYPE")]
        event_type: String,
        #[arg(long)]
        subject: Option<String>,
        #[arg(long)]
        payload: Option<String>,
        #[arg(long)]
        source: Option<String>,
        #[arg(long)]
        dedupe_key: Option<String>,
        #[arg(long)]
        base_url: Option<String>,
    },
    /// Read events after a cursor.
    Tail {
        #[arg(long)]
        after_id: Option<i64>,
        #[arg(long)]
        types: Option<String>,
        #[arg(long)]
        subject: Option<String>,
        #[arg(long)]
        limit: Option<u64>,
        #[arg(long)]
        base_url: Option<String>,
    },
    /// Show event types with counts.
    Topics {
        #[arg(long)]
        base_url: Option<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    agent_infra_kit::cli::init_logging("signalhub=info,tower_http=warn");
    let cli = Cli::parse();
    match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => serve(Config::from_env()?).await,
        Command::Healthcheck => {
            let port = agent_infra_kit::cli::port(8792);
            agent_infra_kit::cli::healthcheck(port)
        }
        Command::Version => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::Publish {
            event_type,
            subject,
            payload,
            source,
            dedupe_key,
            base_url,
        } => {
            let payload_value: Value = match payload {
                Some(raw) => serde_json::from_str(&raw)
                    .map_err(|e| anyhow!("--payload must be valid JSON: {e}"))?,
                None => Value::Null,
            };
            let mut body = serde_json::json!({"type": event_type, "payload": payload_value});
            if let Some(s) = subject {
                body["subject"] = Value::String(s);
            }
            if let Some(s) = source {
                body["source"] = Value::String(s);
            }
            if let Some(d) = dedupe_key {
                body["dedupe_key"] = Value::String(d);
            }
            api_call(
                "POST",
                &format!("{}/v1/events", base(base_url)),
                Some(&body),
            )
        }
        Command::Tail {
            after_id,
            types,
            subject,
            limit,
            base_url,
        } => {
            let mut q = Vec::new();
            if let Some(v) = after_id {
                q.push(format!("after_id={v}"));
            }
            if let Some(t) = types {
                q.push(format!("type={}", percent_encode(&t)));
            }
            if let Some(s) = subject {
                q.push(format!("subject={}", percent_encode(&s)));
            }
            if let Some(l) = limit {
                q.push(format!("limit={l}"));
            }
            let qs = if q.is_empty() {
                String::new()
            } else {
                format!("?{}", q.join("&"))
            };
            api_call("GET", &format!("{}/v1/events{qs}", base(base_url)), None)
        }
        Command::Topics { base_url } => {
            api_call("GET", &format!("{}/v1/topics", base(base_url)), None)
        }
    }
}

fn base(flag: Option<String>) -> String {
    flag.or_else(|| std::env::var("SIGNALHUB_BASE_URL").ok())
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", agent_infra_kit::cli::port(8792)))
}

fn api_call(method: &str, url: &str, body: Option<&Value>) -> Result<()> {
    let token = agent_infra_kit::token::load_token()?;
    let resp = agent_infra_kit::simple_http::request(method, url, Some(&token), body)
        .map_err(|e| anyhow!("request failed: {e}"))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&resp.body).unwrap_or(resp.text.clone())
    );
    if !(200..300).contains(&resp.status) {
        anyhow::bail!("HTTP {}", resp.status);
    }
    Ok(())
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

async fn serve(cfg: Config) -> Result<()> {
    let db = Db::open(&cfg.db_path)?;
    let store = Arc::new(Store::new(db)?);

    // Retention prune (hourly).
    {
        let prune_store = store.clone();
        let retention_days = cfg.retention_days;
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(3600));
            loop {
                ticker.tick().await;
                match prune_store.prune(retention_days) {
                    Ok(deleted) if deleted > 0 => tracing::info!(deleted, "pruned old events"),
                    Ok(_) => {}
                    Err(err) => tracing::warn!(%err, "prune failed"),
                }
            }
        });
    }

    // MQTT subscriber adapter (optional).
    if let Some(url) = cfg.mqtt_url.clone() {
        let mqtt_store = store.clone();
        let topics = cfg.mqtt_topics.clone();
        tokio::spawn(async move {
            signalhub::mqtt::run(mqtt_store, url, topics).await;
        });
    }

    let state = build_state(
        store,
        cfg.token.clone(),
        cfg.github_webhook_secret.clone(),
        &cfg.public_base_url,
    );
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(&cfg.bind).await?;
    tracing::info!(
        bind = %cfg.bind,
        db = %cfg.db_path,
        mqtt = cfg.mqtt_url.is_some(),
        github_webhook = cfg.github_webhook_secret.is_some(),
        "signalhub listening"
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(agent_infra_kit::http::shutdown_signal())
        .await?;
    Ok(())
}
