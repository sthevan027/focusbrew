use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::Client;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::time::Duration;

use super::models::{ActivitiesResponse, ConfigResponse, ConfigUpdate};

/// Pure function: classify the health response to determine service status.
/// Returns one of: "online", "offline", "port_in_use"
pub fn classify_service_status(response_result: Result<&Value, bool>) -> &'static str {
    match response_result {
        Ok(health_json) => {
            // Check if it's a valid tracker health response
            if health_json.get("status").and_then(|s| s.as_str()) == Some("ok") {
                // Also check the service field if present (new tracker)
                // If service field exists and is not "focusbrew-tracker", treat as port_in_use
                // If service field doesn't exist, it's an old tracker (still valid)
                match health_json.get("service").and_then(|s| s.as_str()) {
                    Some("focusbrew-tracker") | None => "online",
                    Some(_) => "port_in_use", // service field exists but is wrong value
                    _ => "port_in_use",
                }
            } else {
                "port_in_use" // JSON response but not status: ok
            }
        }
        Err(false) => "offline",         // Timeout or connection refused
        Err(true) => "port_in_use",      // Something responded (probably another service)
    }
}

/// Fixed-width UTC millis; passed through reqwest's query encoder, so `+` offsets survive.
fn ts(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn offline(e: reqwest::Error) -> String {
    format!("Activity Tracking service offline: {e}")
}

async fn decode<T: DeserializeOwned>(response: reqwest::Response) -> Result<T, String> {
    response
        .error_for_status()
        .map_err(|e| format!("Activity Tracking service error: {e}"))?
        .json::<T>()
        .await
        .map_err(|e| format!("Invalid response from Activity Tracking service: {e}"))
}

pub struct ActivityClient {
    client: Client,
    base_url: String,
}

impl ActivityClient {
    pub fn new(port: u16) -> Self {
        ActivityClient {
            // Separate timeouts: fast connection check + overall response timeout.
            // On Windows, a closed port takes ~2s to get RST; connect_timeout ensures
            // we detect "offline" (connection refused/timeout) before overall request timeout.
            // This prevents showing "port in use" when tracker is simply off.
            client: Client::builder()
                .connect_timeout(Duration::from_millis(1500))
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap_or_else(|_| Client::new()),
            base_url: format!("http://127.0.0.1:{port}"),
        }
    }

    pub async fn get_activities(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<ActivitiesResponse, String> {
        let response = self
            .client
            .get(format!("{}/api/activities", self.base_url))
            .query(&[("from", ts(from)), ("to", ts(to))])
            .send()
            .await
            .map_err(offline)?;
        decode(response).await
    }

    pub async fn get_config(&self) -> Result<ConfigResponse, String> {
        let response = self
            .client
            .get(format!("{}/api/config", self.base_url))
            .send()
            .await
            .map_err(offline)?;
        decode(response).await
    }

    pub async fn set_config(&self, update: ConfigUpdate) -> Result<ConfigResponse, String> {
        let response = self
            .client
            .post(format!("{}/api/config", self.base_url))
            .json(&update)
            .send()
            .await
            .map_err(offline)?;
        decode(response).await
    }

    pub async fn health(&self) -> bool {
        self.client
            .get(format!("{}/api/health", self.base_url))
            .send()
            .await
            .map(|r| r.status().is_success())
            .unwrap_or(false)
    }

    /// Service version reported by /api/health, if the service supports it.
    /// None means the service is offline or predates this field — callers should
    /// treat that as "unknown", not as a failure (older services are still functional).
    pub async fn get_version(&self) -> Option<String> {
        self.client
            .get(format!("{}/api/health", self.base_url))
            .send()
            .await
            .ok()?
            .json::<Value>()
            .await
            .ok()?
            .get("version")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    }

    /// Classify the service status: "online", "offline", or "port_in_use"
    pub async fn get_service_status(&self) -> &'static str {
        match self
            .client
            .get(format!("{}/api/health", self.base_url))
            .send()
            .await
        {
            Ok(response) => {
                // Try to parse as JSON
                match response.json::<Value>().await {
                    Ok(json) => classify_service_status(Ok(&json)),
                    Err(_) => {
                        // Response body was not JSON => something else is on the port
                        classify_service_status(Err(true))
                    }
                }
            }
            Err(e) => {
                // Connection errors (refused, timeout during handshake) = offline (service not running)
                // Other errors (incomplete response, timeout after accept) = port_in_use (something's there)
                // Note: is_connect() covers connection refused; is_timeout() alone covers timeout after
                // successful connect, which we want to report as port_in_use.
                if e.is_connect() {
                    classify_service_status(Err(false)) // offline
                } else {
                    classify_service_status(Err(true))  // port_in_use
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed_port() -> u16 {
        // Bind to get a free port, then release it: nothing listens there now.
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    #[tokio::test]
    async fn offline_service_returns_error_instead_of_panicking() {
        let client = ActivityClient::new(closed_port());
        let now = Utc::now();
        let err = client.get_activities(now, now).await.unwrap_err();
        assert!(err.contains("offline"), "got: {err}");
    }

    #[tokio::test]
    async fn offline_service_reports_not_healthy() {
        assert!(!ActivityClient::new(closed_port()).health().await);
    }

    #[test]
    fn classify_online_with_service_field() {
        let json = serde_json::json!({
            "status": "ok",
            "version": "1.0.0",
            "service": "focusbrew-tracker"
        });
        assert_eq!(classify_service_status(Ok(&json)), "online");
    }

    #[test]
    fn classify_online_without_service_field() {
        let json = serde_json::json!({
            "status": "ok",
            "version": "1.0.0"
        });
        assert_eq!(classify_service_status(Ok(&json)), "online");
    }

    #[test]
    fn classify_port_in_use_different_service() {
        let json = serde_json::json!({
            "status": "ok",
            "version": "1.0.0",
            "service": "other-service"
        });
        assert_eq!(classify_service_status(Ok(&json)), "port_in_use");
    }

    #[test]
    fn classify_port_in_use_wrong_status() {
        let json = serde_json::json!({
            "status": "error",
            "service": "focusbrew-tracker"
        });
        assert_eq!(classify_service_status(Ok(&json)), "port_in_use");
    }

    #[test]
    fn classify_port_in_use_something_responded() {
        // Err(true) = something responded (not focusbrew-tracker)
        assert_eq!(classify_service_status(Err(true)), "port_in_use");
    }

    #[test]
    fn classify_offline_connection_failed() {
        // Err(false) = timeout or connection refused
        assert_eq!(classify_service_status(Err(false)), "offline");
    }

    #[tokio::test]
    async fn port_in_use_server_accepts_but_hangs() {
        // Server that accepts connection but doesn't respond (timeout after connect)
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        // Spawn thread to accept connections but never respond
        std::thread::spawn(move || {
            let mut streams = Vec::new();
            for stream in listener.incoming() {
                if let Ok(s) = stream {
                    streams.push(s);
                    // Keep streams alive to block client timeout
                }
            }
        });

        // Client should detect this as port_in_use (timeout after connecting)
        let client = ActivityClient::new(port);
        let status = client.get_service_status().await;
        assert_eq!(status, "port_in_use", "timeout after connect should be port_in_use");
    }

    #[tokio::test]
    async fn port_in_use_server_responds_non_json() {
        // Server that responds with non-JSON
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if let Ok(mut s) = stream {
                    let _ = std::io::Write::write_all(&mut s, b"HTTP/1.1 200 OK\r\n\r\nNot JSON");
                }
            }
        });

        let client = ActivityClient::new(port);
        let status = client.get_service_status().await;
        assert_eq!(status, "port_in_use", "non-JSON response should be port_in_use");
    }

    #[tokio::test]
    async fn closed_port_is_offline() {
        // Port closed: connect_timeout catches this before overall request timeout,
        // guaranteeing is_connect() error → offline classification.
        // This prevents showing "port_in_use" when tracker is simply offline.
        let closed_port = closed_port();
        let client = ActivityClient::new(closed_port);
        let status = client.get_service_status().await;
        assert_eq!(status, "offline", "closed port should always be offline, got: {status}");
    }
}
