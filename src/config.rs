//! Environment configuration for signalhub.

use anyhow::Result;

pub const DEFAULT_PORT: u16 = 8792;
pub const DEFAULT_PUBLIC_BASE_URL: &str = "http://192.168.101.252:8792";
pub const DEFAULT_DB_PATH: &str = "/data/signalhub.db";
pub const DEFAULT_MQTT_TOPICS: &str = "sensors/power/p1meter/#";

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub bind: String,
    pub public_base_url: String,
    pub db_path: String,
    pub token: String,
    pub mqtt_url: Option<String>,
    pub mqtt_topics: Vec<String>,
    pub github_webhook_secret: Option<String>,
    pub retention_days: u64,
}

fn opt_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let port = agent_infra_kit::cli::port(DEFAULT_PORT);
        let bind = format!("{}:{}", agent_infra_kit::cli::bind_host(), port);
        let public_base_url = agent_infra_kit::cli::public_base_url(DEFAULT_PUBLIC_BASE_URL);
        let db_path = opt_env("DB_PATH").unwrap_or_else(|| DEFAULT_DB_PATH.to_string());
        let token = agent_infra_kit::token::load_token()?;
        let mqtt_url = opt_env("MQTT_URL");
        let mqtt_topics_raw =
            opt_env("MQTT_TOPICS").unwrap_or_else(|| DEFAULT_MQTT_TOPICS.to_string());
        let mqtt_topics = mqtt_topics_raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        Ok(Self {
            port,
            bind,
            public_base_url,
            db_path,
            token,
            mqtt_url,
            mqtt_topics,
            github_webhook_secret: opt_env("GITHUB_WEBHOOK_SECRET"),
            retention_days: agent_infra_kit::cli::env_or("RETENTION_DAYS", 30u64),
        })
    }
}
