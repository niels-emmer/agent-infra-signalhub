//! MQTT subscriber adapter: mosquitto topics -> signalhub events.

use crate::store::Store;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

/// Build the event type for an MQTT topic: `mqtt.` + topic with `/` → `.`.
pub fn mqtt_event_type(topic: &str) -> String {
    let mut out = String::from("mqtt.");
    for c in topic.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-') {
            out.push(c);
        } else if c == '/' {
            out.push('.');
        } else if c.is_ascii_uppercase() {
            out.push(c.to_ascii_lowercase());
        } else {
            out.push('-');
        }
    }
    out
}

/// Map an MQTT message to (type, payload): raw text plus a numeric `value` when parseable.
pub fn mqtt_payload(topic: &str, bytes: &[u8]) -> (String, Value) {
    let text = String::from_utf8_lossy(bytes).to_string();
    let trimmed = text.trim();
    let value = trimmed.parse::<f64>().ok().filter(|v| v.is_finite());
    let payload = json!({"text": text, "value": value, "topic": topic});
    (mqtt_event_type(topic), payload)
}

/// Parse `mqtt://host:port` (default port 1883).
pub fn parse_mqtt_url(url: &str) -> Option<(String, u16)> {
    let rest = url.strip_prefix("mqtt://")?;
    if rest.is_empty() {
        return None;
    }
    match rest.rsplit_once(':') {
        Some((host, port)) => Some((host.to_string(), port.parse().ok()?)),
        None => Some((rest.to_string(), 1883)),
    }
}

/// Subscribe and publish events forever (reconnects on error). Spawned by `serve`.
pub async fn run(store: Arc<Store>, url: String, filters: Vec<String>) {
    use rumqttc::{AsyncClient, Event, Incoming, MqttOptions, QoS};
    let Some((host, port)) = parse_mqtt_url(&url) else {
        tracing::warn!(%url, "invalid MQTT_URL; MQTT adapter disabled");
        return;
    };
    loop {
        let mut options = MqttOptions::new("agent-infra-signalhub", host.clone(), port);
        options.set_keep_alive(Duration::from_secs(30));
        let (client, mut eventloop) = AsyncClient::new(options, 100);
        for filter in &filters {
            if let Err(err) = client.subscribe(filter, QoS::AtMostOnce).await {
                tracing::warn!(%err, %filter, "mqtt subscribe failed");
            }
        }
        tracing::info!(%host, port, filters = ?filters, "mqtt connected loop");
        loop {
            match eventloop.poll().await {
                Ok(Event::Incoming(Incoming::Publish(publish))) => {
                    let (event_type, payload) = mqtt_payload(&publish.topic, &publish.payload);
                    match store.publish(
                        &event_type,
                        Some(&publish.topic),
                        &payload,
                        Some("mqtt"),
                        None,
                    ) {
                        Ok(_) => {}
                        Err(err) => tracing::warn!(%err, %event_type, "mqtt publish failed"),
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(%err, "mqtt connection error; reconnecting in 5s");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_topic_and_payload() {
        assert_eq!(
            mqtt_event_type("sensors/power/p1meter/actual_consumption"),
            "mqtt.sensors.power.p1meter.actual_consumption"
        );
        let (t, payload) = mqtt_payload("sensors/power/p1meter/actual_consumption", b"389\n");
        assert_eq!(t, "mqtt.sensors.power.p1meter.actual_consumption");
        assert_eq!(payload["value"], 389.0);
        assert_eq!(payload["text"], "389\n");
        let (_, payload) = mqtt_payload("a/b", b"not-a-number");
        assert!(payload["value"].is_null());
    }

    #[test]
    fn parses_mqtt_urls() {
        assert_eq!(
            parse_mqtt_url("mqtt://192.168.101.252:1883"),
            Some(("192.168.101.252".to_string(), 1883))
        );
        assert_eq!(
            parse_mqtt_url("mqtt://broker.local"),
            Some(("broker.local".to_string(), 1883))
        );
        assert_eq!(parse_mqtt_url("http://x"), None);
    }
}
