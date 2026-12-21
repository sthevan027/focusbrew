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
use crate::storage::Storage;
use super::models::*;
use super::auth::{validate_bearer_token, KeyScope};
use super::service::AiService;

/// Tool outputs can be large (files, images), and a refused event would leave its request open.
/// `tool_response` is not kept, and the key is checked before any byte is read.
pub const HOOK_BODY_LIMIT: usize = 32 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct ReportQuery {
    from: String,
    to: String,
}

pub async fn post_ai_hook(
    State(state): State<AppState>,
    _headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    // Note: Bearer token is already validated by middleware (check_hook_auth_before_body)
    // so we skip duplicate validation here. The size limit is set on the route.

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
    let service = AiService::new(state.storage.clone(), state.input_hashes.clone())
        .with_request_agents(state.request_agents.clone());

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
    let service = AiService::new(state.storage.clone(), state.input_hashes.clone());
    let mut session_snapshots = Vec::new();

    for session in sessions {
        // Calculate current state (applies timeout transitions)
        let calculated_state = service.calculate_session_state(&session.session_id).await
            .unwrap_or(session.state.clone());

        // Sessions that ended or went silent more than 24 hours ago leave the list
        if matches!(calculated_state.as_str(), "stopped" | "done" | "no_signal") {
            if let Ok(last_event) = chrono::DateTime::parse_from_rfc3339(&session.last_event_at) {
                let last_event_utc = last_event.with_timezone(&Utc);
                let now = Utc::now();
                let elapsed = now.signed_duration_since(last_event_utc);
                if elapsed.num_hours() > 24 {
                    continue; // Skip this session, it's too old
                }
            }
        }

        let storage_guard = state.storage.lock().await;

        let pending_requests = match storage_guard.get_pending_ai_requests(&session.session_id) {
            Ok(reqs) => reqs.into_iter().filter(|req| req.confirmed_at.is_some()).map(|req| {
                let created_at = chrono::DateTime::parse_from_rfc3339(&req.created_at)
                    .ok()
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(Utc::now);
                let pending_ms = Utc::now().signed_duration_since(created_at).num_milliseconds().max(0) as u64;

                RequestSnapshot {
                    question: super::service::is_question(&req.tool_name),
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

        // Calculate elapsed time (working time, excluding waiting_you)
        // Use current time and 1 week in past as period to get full session history
        let now = Utc::now();
        let one_week_ago = now - chrono::Duration::days(7);
        let work_intervals = storage_guard.get_work_intervals_after_waiting(&session.session_id, one_week_ago, now)
            .unwrap_or_default();
        let ai_elapsed_ms = Storage::sum_intervals_ms(&work_intervals);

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
    let mut error_count = 0;
    let mut project_map: HashMap<String, (u64, u32, u32)> = HashMap::new();
    let mut tool_map: HashMap<String, (u32, u64)> = HashMap::new();
    let mut session_reports = Vec::new();
    let mut all_intervals: Vec<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> = Vec::new();

    for session in sessions {
        // Calculate working time using intervals (which subtract waiting time)
        let work_intervals = storage.get_work_intervals_after_waiting(&session.session_id, from, to)
            .unwrap_or_default();
        let ai_time = Storage::sum_intervals_ms(&work_intervals);

        // Collect intervals for union later
        all_intervals.extend(work_intervals.clone());

        let ai_waiting = storage.calculate_ai_waiting_ms_in_range(&session.session_id, from, to)
            .unwrap_or_default();

        // Count errors from StopFailure events in the range
        if let Ok(events) = storage.get_ai_events(&session.session_id) {
            for event in events {
                if event.hook_event_name == "StopFailure" {
                    if let Ok(event_time) = chrono::DateTime::parse_from_rfc3339(&event.created_at)
                        .map(|dt| dt.with_timezone(&Utc)) {
                        if event_time >= from && event_time <= to {
                            error_count += 1;
                        }
                    }
                }
            }
        }

        // Count errors for this session (from StopFailure events in range)
        let mut session_error_count = 0u32;
        if let Ok(events) = storage.get_ai_events(&session.session_id) {
            for event in events {
                if event.hook_event_name == "StopFailure" {
                    if let Ok(event_time) = chrono::DateTime::parse_from_rfc3339(&event.created_at)
                        .map(|dt| dt.with_timezone(&Utc)) {
                        if event_time >= from && event_time <= to {
                            session_error_count += 1;
                        }
                    }
                }
            }
        }

        // Aggregate by project
        let (proj_time, proj_sessions, proj_errors) = project_map
            .entry(session.cwd.clone())
            .or_insert((0, 0, 0));
        *proj_time += ai_time;
        *proj_sessions += 1;
        *proj_errors += session_error_count;

        // Aggregate by tool (from PostToolUse events in range)
        if let Ok(events) = storage.get_ai_events(&session.session_id) {
            // Get PostToolUse events sorted by created_at
            let mut tool_events: Vec<_> = events.iter()
                .filter(|e| e.hook_event_name == "PostToolUse")
                .collect();
            tool_events.sort_by_key(|e| &e.created_at);

            for (idx, event) in tool_events.iter().enumerate() {
                if let Some(tool) = &event.tool_name {
                    let event_time = chrono::DateTime::parse_from_rfc3339(&event.created_at)
                        .ok()
                        .map(|dt| dt.with_timezone(&Utc))
                        .unwrap_or(Utc::now());

                    // Only count if in range
                    if event_time >= from && event_time <= to {
                        // Find the next event time, or use now if last
                        let mut next_time = if idx + 1 < tool_events.len() {
                            chrono::DateTime::parse_from_rfc3339(&tool_events[idx + 1].created_at)
                                .ok()
                                .map(|dt| dt.with_timezone(&Utc))
                                .unwrap_or(Utc::now())
                        } else {
                            // Last tool: time until session end or now
                            session.ended_at.as_ref()
                                .and_then(|e| chrono::DateTime::parse_from_rfc3339(e).ok().map(|dt| dt.with_timezone(&Utc)))
                                .unwrap_or(Utc::now())
                        };

                        // Cap interval at 30 min
                        let mut duration = next_time.signed_duration_since(event_time);
                        if duration > chrono::Duration::minutes(30) {
                            duration = chrono::Duration::minutes(30);
                            next_time = event_time + duration;
                        }

                        // Use work_intervals to calculate actual work time (excluding waiting)
                        // Find overlap of [event_time, next_time] with work_intervals
                        let mut tool_ms = 0u64;
                        for (interval_start, interval_end) in &work_intervals {
                            // Check if this interval overlaps with [event_time, next_time]
                            if interval_start < &next_time && interval_end > &event_time {
                                let overlap_start = event_time.max(*interval_start);
                                let overlap_end = next_time.min(*interval_end);
                                let overlap_duration = overlap_end.signed_duration_since(overlap_start);
                                tool_ms += overlap_duration.num_milliseconds().max(0) as u64;
                            }
                        }

                        if tool_ms > 0 {
                            let (calls, time) = tool_map.entry(tool.clone()).or_insert((0, 0));
                            *calls += 1;
                            *time += tool_ms;
                        }
                    }
                }
            }
        }

        // Add to session reports (include both ended and running sessions)
        session_reports.push(SessionReport {
            session_id: session.session_id,
            cwd: session.cwd,
            started_at: session.started_at,
            ended_at: session.ended_at.unwrap_or_default(),
            ai_elapsed_ms: ai_time,
            ai_waiting_ms: ai_waiting,
            state: session.state,
        });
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

    // Calculate final time with union of all intervals (handles parallel sessions)
    let merged_intervals = Storage::merge_intervals(all_intervals);
    let final_ai_time_ms = Storage::sum_intervals_ms(&merged_intervals);

    let response = AiReportResponse {
        period: PeriodInfo {
            from: query.from.clone(),
            to: query.to.clone(),
        },
        summary: SummaryInfo {
            ai_time_ms: final_ai_time_ms,
            sessions_count: session_reports.len() as u32,
            errors_count: error_count,
        },
        by_project,
        by_tool,
        sessions: session_reports,
    };

    (StatusCode::OK, Json(response)).into_response()
}