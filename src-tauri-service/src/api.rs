use crate::models::{clamp_idle_threshold, clamp_retention_days, Config};
use crate::storage::Storage;
use crate::ai::handlers::{post_ai_hook, get_ai_state, get_ai_report, HOOK_BODY_LIMIT};
use crate::ai::auth::{AuthKeys, validate_bearer_token, KeyScope};
use crate::ai::keystore::WindowsCredentialStore;
use axum::{
    extract::{DefaultBodyLimit, Query, State},
    http::StatusCode,
    middleware,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{sync::Arc, time::Instant, collections::HashMap};
use tokio::sync::Mutex;

#[derive(Clone)]
pub struct AppState {
    pub storage: Arc<Mutex<Storage>>,
    pub config: Arc<Mutex<Config>>,
    pub auth_keys: AuthKeys,
    pub started: Instant,
    pub input_hashes: Arc<Mutex<HashMap<String, String>>>,
    pub request_agents: crate::ai::service::RequestAgents,
}

impl AppState {
    pub fn new(storage: Storage, config: Config) -> Self {
        let keystore = Arc::new(WindowsCredentialStore);
        let auth_keys = AuthKeys::new(keystore);

        AppState {
            storage: Arc::new(Mutex::new(storage)),
            config: Arc::new(Mutex::new(config)),
            auth_keys,
            started: Instant::now(),
            input_hashes: Arc::new(Mutex::new(HashMap::new())),
            request_agents: Default::default(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct ActivitiesQuery {
    from: String,
    to: String,
    #[serde(default)]
    app_filter: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ConfigUpdate {
    #[serde(default)]
    pub idle_threshold_minutes: Option<u32>,
    #[serde(default)]
    pub retention_days: Option<u32>,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/activities", get(get_activities))
        .route("/api/config", get(get_config).post(post_config))
        .route("/api/health", get(get_health))
        .route("/api/ai/state", get(get_ai_state))
        .route("/api/ai/report", get(get_ai_report))
        .route("/api/ai/hook", post(post_ai_hook).layer(DefaultBodyLimit::max(HOOK_BODY_LIMIT)))
        .layer(middleware::from_fn_with_state(state.clone(), check_hook_auth_before_body))
        .layer(middleware::from_fn(validate_host_header))
        .with_state(state)
}
// Middleware: Validate Bearer token EARLY for /api/ai/hook to reject bad auth before reading large body.
// This prevents the Axum default body limit from blocking before authentication can fail.
async fn check_hook_auth_before_body(
    State(state): State<AppState>,
    req: axum::http::Request<axum::body::Body>,
    next: axum::middleware::Next,
) -> Result<axum::response::Response, StatusCode> {
    // Only validate early for the hook endpoint
    if req.uri().path() == "/api/ai/hook" && req.method() == axum::http::Method::POST {
        // Check auth headers without reading the body
        if validate_bearer_token(req.headers(), &state.auth_keys, KeyScope::Hook).await.is_err() {
            return Err(StatusCode::UNAUTHORIZED);
        }
    }
    Ok(next.run(req).await)
}

// Middleware: Validate Host header to prevent DNS rebinding attacks.
// This API is only ever called by this process's own reqwest client (Tauri backend),
// never by browser JS, so CORS headers are not needed here.
async fn validate_host_header(
    req: axum::http::Request<axum::body::Body>,
    next: axum::middleware::Next,
) -> Result<axum::response::Response, StatusCode> {
    let host = req
        .headers()
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    // Accept localhost:8765, 127.0.0.1:8765, or no host (local IPC/tests)
    if !host.is_empty()
        && !host.starts_with("localhost")
        && !host.starts_with("127.0.0.1")
    {
        return Err(StatusCode::FORBIDDEN);
    }

    Ok(next.run(req).await)
}


fn parse_ts(raw: &str) -> Result<DateTime<Utc>, StatusCode> {
    DateTime::parse_from_rfc3339(raw)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|_| StatusCode::BAD_REQUEST)
}

async fn get_activities(
    State(state): State<AppState>,
    Query(q): Query<ActivitiesQuery>,
) -> Result<Json<Value>, StatusCode> {
    let from = parse_ts(&q.from)?;
    let to = parse_ts(&q.to)?;

    let storage = state.storage.lock().await;
    let rows = storage
        .query_activities(from, to, q.app_filter.as_deref())
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let idle_seconds = storage
        .query_idle_seconds(from, to)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let data: Vec<Value> = rows
        .into_iter()
        .map(|(app_name, seconds, sessions)| json!({ "app_name": app_name, "seconds": seconds, "sessions": sessions }))
        .collect();

    Ok(Json(json!({ "data": data, "idle_seconds": idle_seconds })))
}

fn config_json(config: &Config) -> Value {
    json!({
        "idle_threshold_minutes": config.idle_threshold_minutes,
        "retention_days": config.retention_days,
        "service_port": config.service_port,
    })
}

async fn get_config(State(state): State<AppState>) -> Json<Value> {
    let config = state.config.lock().await;
    Json(config_json(&config))
}

async fn post_config(
    State(state): State<AppState>,
    Json(update): Json<ConfigUpdate>,
) -> Result<Json<Value>, StatusCode> {
    let mut config = state.config.lock().await;
    if let Some(minutes) = update.idle_threshold_minutes {
        config.idle_threshold_minutes = clamp_idle_threshold(minutes);
    }
    if let Some(days) = update.retention_days {
        config.retention_days = clamp_retention_days(days);
    }

    // Persisted so the threshold and retention survive a service restart.
    let storage = state.storage.lock().await;
    storage
        .set_config("idle_threshold_minutes", &config.idle_threshold_minutes.to_string())
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    storage
        .set_config("retention_days", &config.retention_days.to_string())
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Json(config_json(&config)))
}

async fn get_health(State(_state): State<AppState>) -> Json<Value> {
    Json(json!({
        "status": "ok",
        "uptime_secs": _state.started.elapsed().as_secs(),
        "version": "1.0.0",
        "service": "focusbrew-tracker"
    }))
}
