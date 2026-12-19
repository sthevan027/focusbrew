use axum::{
    extract::{Query, State},
    body::Bytes,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    Json,
};
use chrono::Utc;
use serde::Deserialize;

use crate::api::AppState;
use super::models::*;

#[derive(Debug, Deserialize)]
pub struct ReportQuery {
    from: String,
    to: String,
}

pub async fn post_ai_hook(
    State(_state): State<AppState>,
    _headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    // Check body size (1 MB = 1_048_576 bytes)
    if body.len() > 1_048_576 {
        return (StatusCode::PAYLOAD_TOO_LARGE, "").into_response();
    }

    // Convert to string
    let body_str = match std::str::from_utf8(&body) {
        Ok(s) => s,
        Err(_) => return (StatusCode::BAD_REQUEST, "").into_response(),
    };

    // Parse JSON
    let payload: HookPayload = match serde_json::from_str(body_str) {
        Ok(p) => p,
        Err(_) => return (StatusCode::BAD_REQUEST, "").into_response(),
    };

    // Validate session_id
    if payload.session_id.is_none() {
        return (StatusCode::BAD_REQUEST, "").into_response();
    }

    // Validate Bearer token
    // TODO: Get keys from AppState
    // if let Err(e) = validate_bearer_token(&headers, &keys, KeyScope::Hook).await {
    //     return (e, "").into_response();
    // }

    // Process event and return empty response
    // TODO: Implement event processing

    (StatusCode::OK, "").into_response()
}

pub async fn get_ai_state(
    State(_state): State<AppState>,
    _headers: HeaderMap,
) -> impl IntoResponse {
    // Validate Bearer token (app key)
    // TODO: Get keys from AppState
    // if let Err(e) = validate_bearer_token(&headers, &keys, KeyScope::App).await {
    //     return (e, Json(serde_json::json!({}))).into_response();
    // }

    // Fetch sessions from storage
    // TODO: Implement state fetching

    let response = AiStateResponse {
        sessions: vec![],
        timestamp: Utc::now().to_rfc3339(),
    };

    (StatusCode::OK, Json(response)).into_response()
}

pub async fn get_ai_report(
    State(_state): State<AppState>,
    _headers: HeaderMap,
    Query(query): Query<ReportQuery>,
) -> impl IntoResponse {
    // Validate Bearer token (app key)
    // TODO: Get keys from AppState
    // if let Err(e) = validate_bearer_token(&headers, &keys, KeyScope::App).await {
    //     return (e, Json(serde_json::json!({}))).into_response();
    // }

    // Parse dates
    let _from = match chrono::DateTime::parse_from_rfc3339(&query.from) {
        Ok(dt) => dt,
        Err(_) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({}))).into_response(),
    };

    let _to = match chrono::DateTime::parse_from_rfc3339(&query.to) {
        Ok(dt) => dt,
        Err(_) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({}))).into_response(),
    };

    // Fetch report from storage
    // TODO: Implement report generation

    let response = AiReportResponse {
        period: PeriodInfo {
            from: query.from.clone(),
            to: query.to.clone(),
        },
        summary: SummaryInfo {
            ai_time_ms: 0,
            sessions_count: 0,
            errors_count: 0,
        },
        by_project: vec![],
        by_tool: vec![],
        sessions: vec![],
    };

    (StatusCode::OK, Json(response)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_placeholder() {
        // TODO: Implement tests
    }
}
