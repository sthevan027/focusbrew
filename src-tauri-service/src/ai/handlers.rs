use axum::{
    extract::{Query, State},
    body::Bytes,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    Json,
};
use chrono::{Utc, DateTime};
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
    // 1. Authenticate FIRST, before checking anything else including body size
    if let Err(e) = validate_bearer_token(&headers, &state.auth_keys, KeyScope::Hook).await {
        return (e, "").into_response();
    }

    // 2. Check body size (1 MB = 1_048_576 bytes) AFTER auth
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
    let service = AiService::new(state.storage.clone(), state.input_hashes.clone());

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

        // Skip sessions in "stopped" state for more than 24 hours
        if calculated_state == "stopped" || calculated_state == "done" {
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

        // Calculate elapsed time (working time, excluding waiting_you)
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
    let mut interval_coverage: Vec<(DateTime<Utc>, DateTime<Utc>)> = Vec::new(); // For union calculation
    let mut total_ai_time_ms: u64 = 0; // Keep for per-project calculation
    let mut error_count = 0;
    let mut project_map: HashMap<String, (u64, u32, u32)> = HashMap::new();
    let mut tool_map: HashMap<String, (u32, u64)> = HashMap::new();
    let mut session_reports = Vec::new();

    for session in sessions {
        // Calculate working time from spans in the range [from, to], excluding waiting periods
        let (ai_time, ai_waiting) = match storage.get_ai_work_spans(&session.session_id) {
            Ok(spans) => {
                let mut session_time_ms: u64 = 0;
                for span in spans {
                    let start = chrono::DateTime::parse_from_rfc3339(&span.start_at)
                        .ok()
                        .map(|dt| dt.with_timezone(&Utc))
                        .unwrap_or(from);

                    let mut end = span.end_at.as_ref()
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok().map(|dt| dt.with_timezone(&Utc)))
                        .unwrap_or(to);

                    // If span is open (no end_at) and would exceed 30 min, truncate at 30 min (no_signal threshold)
                    // But only if it doesn't have a closed_at
                    if span.end_at.is_none() {
                        let now = Utc::now();
                        let elapsed_since_start = now.signed_duration_since(start);
                        let max_working_duration = chrono::Duration::minutes(30);

                        // Use min(elapsed, 30min, to) to avoid exceeding report boundaries
                        let _max_duration = max_working_duration.min(to.signed_duration_since(start));

                        if elapsed_since_start > max_working_duration {
                            end = start + max_working_duration;
                        } else if now > to {
                            end = to;
                        } else {
                            end = now;
                        }
                    }

                    // Only count span if it overlaps with [from, to]
                    if start < to && end > from {
                        let overlap_start = start.max(from);
                        let overlap_end = end.min(to);
                        let elapsed = overlap_end.signed_duration_since(overlap_start);
                        session_time_ms += elapsed.num_milliseconds().max(0) as u64;

                        // Add to interval coverage for union calculation
                        interval_coverage.push((overlap_start, overlap_end));
                    }
                }

                // Subtract waiting time within the range
                let waiting_ms = storage.calculate_ai_waiting_ms(&session.session_id)
                    .unwrap_or_default();
                // Waiting time should be clamped to [from, to]
                // For now, we include all of it (future refinement would clip by time range)

                let adjusted_time = session_time_ms.saturating_sub(waiting_ms);
                (adjusted_time, waiting_ms)
            }
            Err(_) => (session.ai_elapsed_ms, session.ai_waiting_ms),
        };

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
                        // Find the next tool event time, or use session end (or now if no end)
                        let next_time = if idx + 1 < tool_events.len() {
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

                        // Calculate time for this tool (from event until next event)
                        let tool_duration = next_time.signed_duration_since(event_time);
                        let tool_ms = tool_duration.num_milliseconds().max(0) as u64;

                        let (calls, time) = tool_map.entry(tool.clone()).or_insert((0, 0));
                        *calls += 1;
                        *time += tool_ms;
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

    // Calculate union of intervals for total time (handles parallel sessions)
    let final_ai_time_ms = if interval_coverage.len() <= 1 {
        // Single interval or empty: use total_ai_time_ms as-is
        total_ai_time_ms
    } else {
        // Multiple intervals: compute union to handle parallel sessions
        interval_coverage.sort_by_key(|i| i.0);
        let mut merged: Vec<(DateTime<Utc>, DateTime<Utc>)> = Vec::new();

        for (start, end) in interval_coverage {
            if let Some(last) = merged.last_mut() {
                if start <= last.1 {
                    // Overlaps or adjacent, merge
                    last.1 = last.1.max(end);
                } else {
                    // No overlap, add new interval
                    merged.push((start, end));
                }
            } else {
                merged.push((start, end));
            }
        }

        // Sum durations of merged intervals
        let mut total_ms: u64 = 0;
        for (start, end) in merged {
            let duration = end.signed_duration_since(start);
            total_ms += duration.num_milliseconds().max(0) as u64;
        }
        total_ms
    };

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