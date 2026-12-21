//! Lê `/api/ai/state` e `/api/ai/report` do serviço local com a chave do app.

use std::time::Duration;

use reqwest::{Client, Response, StatusCode};
use serde::Deserialize;
use serde_json::Value;

use super::types::ServiceStatus;

const SERVICE_NAME: &str = "focusbrew-tracker";

#[derive(Debug, Clone, Deserialize)]
pub struct RawRequest {
    pub request_id: String,
    pub tool_name: String,
    pub created_at: String,
    pub pending_ms: u64,
    /// The service decides which requests are questions
    #[serde(default)]
    pub question: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RawSession {
    pub session_id: String,
    pub cwd: String,
    pub state: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub ai_elapsed_ms: u64,
    pub pending_requests: Vec<RawRequest>,
    pub last_tool: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawState {
    pub sessions: Vec<RawSession>,
}

pub struct AiClient {
    http: Client,
    base_url: String,
}

fn unreachable(error: reqwest::Error) -> ServiceStatus {
    if error.is_connect() || error.is_timeout() {
        ServiceStatus::Offline
    } else {
        ServiceStatus::PortInUse
    }
}

fn accept(response: Response) -> Result<Response, ServiceStatus> {
    match response.status() {
        StatusCode::UNAUTHORIZED => Err(ServiceStatus::Unauthorized),
        status if status.is_success() => Ok(response),
        // Um serviço antigo, sem as rotas de IA.
        _ => Err(ServiceStatus::Offline),
    }
}

impl AiClient {
    pub fn new(port: u16) -> Self {
        AiClient {
            http: Client::builder()
                .no_proxy()
                .connect_timeout(Duration::from_millis(500))
                .timeout(Duration::from_secs(2))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap_or_default(),
            base_url: format!("http://127.0.0.1:{port}"),
        }
    }

    /// A chave do app só é enviada depois de o serviço se identificar.
    async fn get(&self, path: &str, app_key: Option<&str>, query: &[(&str, &str)]) -> Result<Response, ServiceStatus> {
        let health = self.http.get(format!("{}/api/health", self.base_url)).send().await.map_err(unreachable)?;
        let health: Value = health.json().await.map_err(|_| ServiceStatus::PortInUse)?;
        if health.get("status").and_then(Value::as_str) != Some("ok") {
            return Err(ServiceStatus::PortInUse);
        }
        match health.get("service").and_then(Value::as_str) {
            Some(SERVICE_NAME) => {}
            Some(_) => return Err(ServiceStatus::PortInUse),
            None => return Err(ServiceStatus::Offline),
        }
        let key = app_key.ok_or(ServiceStatus::Unauthorized)?;
        let response = self
            .http
            .get(format!("{}{path}", self.base_url))
            .query(query)
            .bearer_auth(key)
            .send()
            .await
            .map_err(unreachable)?;
        accept(response)
    }

    pub async fn state(&self, app_key: Option<&str>) -> Result<RawState, ServiceStatus> {
        let response = self.get("/api/ai/state", app_key, &[]).await?;
        response.json().await.map_err(|_| ServiceStatus::Offline)
    }

    pub async fn report(&self, app_key: Option<&str>, from: &str, to: &str) -> Result<Value, ServiceStatus> {
        let response = self.get("/api/ai/report", app_key, &[("from", from), ("to", to)]).await?;
        response.json().await.map_err(|_| ServiceStatus::Offline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// Um servidor mínimo: responde o que `answer` mandar e guarda os pedidos.
    fn serve(answer: fn(&str) -> (u16, &'static str)) -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buffer = [0u8; 4096];
                let n = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..n]).to_string();
                let (status, body) = answer(request.lines().next().unwrap_or_default());
                log.lock().unwrap().push(request);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (port, seen)
    }

    const HEALTH: &str = r#"{"status":"ok","service":"focusbrew-tracker"}"#;

    fn get(client: AiClient, key: Option<&str>) -> Result<RawState, ServiceStatus> {
        tauri::async_runtime::block_on(client.state(key))
    }

    #[test]
    fn reads_the_state_with_the_app_key() {
        let (port, seen) = serve(|line| {
            if line.contains("/api/health") {
                (200, HEALTH)
            } else {
                (200, r#"{"sessions":[{"session_id":"a","cwd":"C:\\x","state":"working","started_at":"t","ended_at":null,"ai_elapsed_ms":5,"pending_requests":[],"last_tool":null}],"timestamp":"t"}"#)
            }
        });
        let state = get(AiClient::new(port), Some("app-key")).unwrap();
        assert_eq!(state.sessions[0].ai_elapsed_ms, 5);
        assert!(seen.lock().unwrap()[1].contains("authorization: Bearer app-key"));
    }

    #[test]
    fn a_closed_port_is_offline() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert_eq!(get(AiClient::new(port), Some("k")).unwrap_err(), ServiceStatus::Offline);
    }

    #[test]
    fn another_program_on_the_port_never_receives_the_key() {
        let (port, seen) = serve(|_| (200, r#"{"status":"ok","service":"something-else"}"#));
        assert_eq!(get(AiClient::new(port), Some("secret-app-key")).unwrap_err(), ServiceStatus::PortInUse);
        assert!(seen.lock().unwrap().iter().all(|r| !r.contains("secret-app-key")));
    }

    #[test]
    fn a_refused_key_and_a_missing_key_are_unauthorized() {
        let (port, _) = serve(|line| if line.contains("/api/health") { (200, HEALTH) } else { (401, "{}") });
        assert_eq!(get(AiClient::new(port), Some("old")).unwrap_err(), ServiceStatus::Unauthorized);
        assert_eq!(get(AiClient::new(port), None).unwrap_err(), ServiceStatus::Unauthorized);
    }
}
