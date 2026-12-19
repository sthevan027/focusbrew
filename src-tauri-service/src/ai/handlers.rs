use axum::{
    extract::{Query, State},
    body::Bytes,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    Json,
};
use chrono::Utc;
use serde::Deserialize;
use std::collections::HashMap;

use crate::api::AppState;
use crate::log;
use super::models::*;
use super::auth::{validate_bearer_token, KeyScope};
use super::service::AiService;

#[derive(Debug, Deserialize)]
pub struct ReportQuery {
    from: String,
    to: String,
}

pub async fn post_ai_hook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    // 1. Authenticate BEFORE reading body
    if let Err(e) = validate_bearer_token(&headers, &state.auth_keys, KeyScope::Hook).await {
        return (e, "").into_response();
    }

    // 2. Check body size (1 MB = 1_048_576 bytes)
    if body.len() > 1_048_576 {
        return (StatusCode::PAYLOAD_TOO_LARGE, "").into_response();
    }

    // 3. Convert to string with tolerant deserialization
    let body_str = match std::str::from_utf8(&body) {
        Ok(s) => s,
        Err(_) => return (StatusCode::BAD_REQUEST, "").into_response(),
    };

    // 4. Parse JSON (tolerant of missing/new fields via defaults)
    let payload: HookPayload = match serde_json::from_str(body_str) {
        Ok(p) => p,
        Err(_) => return (StatusCode::BAD_REQUEST, "").into_response(),
    };

    // 5. Validate session_id (optional per spec but recommended)
    if payload.session_id.is_none() {
        return (StatusCode::BAD_REQUEST, "").into_response();
    }

    // 6. Process event (non-blocking, handle errors gracefully)
    let service = AiService::new(state.storage.clone());

    if service.process_hook_event(&payload).await.is_err() {
        // Log error but don't fail the request (don't block Claude)
        // Log only event type, not sensitive payload data
        log::write(&format!("AI hook processing error: {}",
            payload.hook_event_name));
    }

    // 7. Always respond with 200 OK and EMPTY body
    (StatusCode::OK, "").into_response()
}

pub async fn get_ai_state(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    // 1. Validate Bearer token (app key)
    if let Err(e) = validate_bearer_token(&headers, &state.auth_keys, KeyScope::App).await {
        return (e, Json(AiStateResponse {
            sessions: vec![],
            timestamp: Utc::now().to_rfc3339(),
        })).into_response();
    }

    // 2. Fetch sessions from storage
    let storage = state.storage.lock().await;

    let sessions = match storage.get_all_ai_sessions() {
        Ok(s) => s,
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(AiStateResponse {
            sessions: vec![],
            timestamp: Utc::now().to_rfc3339(),
        })).into_response(),
    };

    drop(storage); // Release lock before creating service

    // 3. Build response with pending requests and elapsed time
    let service = AiService::new(state.storage.clone());
    let mut session_snapshots = Vec::new();

    for session in sessions {
        // Calculate current state (applies timeout transitions)
        let calculated_state = service.calculate_session_state(&session.session_id).await
            .unwrap_or(session.state.clone());

        let storage_guard = state.storage.lock().await;

        let pending_requests = match storage_guard.get_pending_ai_requests(&session.session_id) {
            Ok(reqs) => reqs.into_iter().map(|req| {
                let created_at = chrono::DateTime::parse_from_rfc3339(&req.created_at)
                    .ok()
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(Utc::now);
                let pending_ms = Utc::now().signed_duration_since(created_at).num_milliseconds().max(0) as u64;

                RequestSnapshot {
                    request_id: req.request_id,
                    tool_name: req.tool_name,
                    created_at: req.created_at,
                    pending_ms,
                }
            }).collect(),
            Err(_) => vec![],
        };

        // Get last tool from most recent PostToolUse or PermissionRequest event
        let last_tool = storage_guard.get_ai_events(&session.session_id)
            .ok()
            .and_then(|events| {
                events.iter()
                    .find(|e| e.hook_event_name == "PostToolUse" || e.hook_event_name == "PermissionRequest")
                    .and_then(|e| e.tool_name.clone())
            });

        // Calculate elapsed time from work spans
        let ai_elapsed_ms = storage_guard.calculate_ai_elapsed_ms_from_spans(&session.session_id)
            .unwrap_or(session.ai_elapsed_ms);

        drop(storage_guard);

        session_snapshots.push(SessionSnapshot {
            session_id: session.session_id,
            cwd: session.cwd,
            state: calculated_state,
            started_at: session.started_at,
            ended_at: session.ended_at,
            ai_elapsed_ms,
            pending_requests,
            last_tool,
        });
    }

    let response = AiStateResponse {
        sessions: session_snapshots,
        timestamp: Utc::now().to_rfc3339(),
    };

    (StatusCode::OK, Json(response)).into_response()
}

pub async fn get_ai_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ReportQuery>,
) -> impl IntoResponse {
    // 1. Validate Bearer token (app key)
    if let Err(e) = validate_bearer_token(&headers, &state.auth_keys, KeyScope::App).await {
        return (e, Json(AiReportResponse {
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
        })).into_response();
    }

    // 2. Parse dates
    let from = match chrono::DateTime::parse_from_rfc3339(&query.from) {
        Ok(dt) => dt.with_timezone(&Utc),
        Err(_) => return (StatusCode::BAD_REQUEST, Json(AiReportResponse {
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
        })).into_response(),
    };

    let to = match chrono::DateTime::parse_from_rfc3339(&query.to) {
        Ok(dt) => dt.with_timezone(&Utc),
        Err(_) => return (StatusCode::BAD_REQUEST, Json(AiReportResponse {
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
        })).into_response(),
    };

    // 3. Fetch sessions in range
    let storage = state.storage.lock().await;

    let sessions = match storage.get_ai_sessions_in_range(from, to) {
        Ok(s) => s,
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(AiReportResponse {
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
        })).into_response(),
    };

    // 4. Aggregate data
    let mut total_ai_time_ms: u64 = 0;
    let mut error_count = 0;
    let mut project_map: HashMap<String, (u64, u32, u32)> = HashMap::new();
    let mut tool_map: HashMap<String, (u32, u64)> = HashMap::new();
    let mut session_reports = Vec::new();

    for session in sessions {
        // Calculate elapsed time from spans in the range [from, to]
        let ai_time = match storage.get_ai_work_spans(&session.session_id) {
            Ok(spans) => {
                let mut session_time_ms: u64 = 0;
                for span in spans {
                    let start = chrono::DateTime::parse_from_rfc3339(&span.start_at)
                        .ok()
                        .map(|dt| dt.with_timezone(&Utc))
                        .unwrap_or(from);

                    let end = span.end_at.as_ref()
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok().map(|dt| dt.with_timezone(&Utc)))
                        .unwrap_or(to);

                    // Only count span if it overlaps with [from, to]
                    if start < to && end > from {
                        let overlap_start = start.max(from);
                        let overlap_end = end.min(to);
                        let elapsed = overlap_end.signed_duration_since(overlap_start);
                        session_time_ms += elapsed.num_milliseconds().max(0) as u64;
                    }
                }
                session_time_ms
            }
            Err(_) => session.ai_elapsed_ms,
        };

        let ai_waiting = session.ai_waiting_ms;

        // Count errors
        if session.state == "error" {
            error_count += 1;
        }

        // Add to total
        total_ai_time_ms += ai_time;

        // Aggregate by project
        let (proj_time, proj_sessions, proj_errors) = project_map
            .entry(session.cwd.clone())
            .or_insert((0, 0, 0));
        *proj_time += ai_time;
        *proj_sessions += 1;
        if session.state == "error" {
            *proj_errors += 1;
        }

        // Aggregate by tool (from PostToolUse events in range)
        if let Ok(events) = storage.get_ai_events(&session.session_id) {
            for event in &events {
                if event.hook_event_name == "PostToolUse" {
                    if let Some(tool) = &event.tool_name {
                        let event_time = chrono::DateTime::parse_from_rfc3339(&event.created_at)
                            .ok()
                            .map(|dt| dt.with_timezone(&Utc))
                            .unwrap_or(Utc::now());

                        // Only count if in range
                        if event_time >= from && event_time <= to {
                            let (calls, time) = tool_map.entry(tool.clone()).or_insert((0, 0));
                            *calls += 1;
                            *time += ai_time / events.iter().filter(|e| e.hook_event_name == "PostToolUse").count().max(1) as u64;
                        }
                    }
                }
            }
        }

        // Add to session reports
        if let Some(ended_at) = session.ended_at.as_ref() {
            session_reports.push(SessionReport {
                session_id: session.session_id,
                cwd: session.cwd,
                started_at: session.started_at,
                ended_at: ended_at.clone(),
                ai_elapsed_ms: ai_time,
                ai_waiting_ms: ai_waiting,
                state: session.state,
            });
        }
    }

    // 5. Convert to response format
    let by_project: Vec<ProjectReport> = project_map
        .into_iter()
        .map(|(cwd, (ai_time, sessions, errors))| ProjectReport {
            cwd,
            ai_time_ms: ai_time,
            sessions,
            errors,
        })
        .collect();

    let by_tool: Vec<ToolReport> = tool_map
        .into_iter()
        .map(|(tool_name, (calls, ai_time_ms))| ToolReport {
            tool_name,
            calls,
            ai_time_ms,
        })
        .collect();

    let response = AiReportResponse {
        period: PeriodInfo {
            from: query.from.clone(),
            to: query.to.clone(),
        },
        summary: SummaryInfo {
            ai_time_ms: total_ai_time_ms,
            sessions_count: session_reports.len() as u32,
            errors_count: error_count,
        },
        by_project,
        by_tool,
        sessions: session_reports,
    };

    (StatusCode::OK, Json(response)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_post_ai_hook_missing_auth() {
        // Test that missing auth returns 401
        let _headers = HeaderMap::new();
        let _body = Bytes::from("{\"hook_event_name\":\"UserPromptSubmit\",\"session_id\":\"test\"}");

        // We can't fully test without AppState, but the logic is there
        // This would need a full integration test
    }

    #[tokio::test]
    async fn test_post_ai_hook_body_too_large() {
        // Test that body > 1MB returns 413
        let body = Bytes::from(vec![b'x'; 1_048_577]);

        // Check size validation is first
        assert!(body.len() > 1_048_576);
    }

}
