use std::sync::Arc;
use super::models::*;
use crate::storage::Storage;
use chrono::Utc;
use tokio::sync::Mutex;
use super::utils::generate_uuid;

pub struct AiService {
    storage: Arc<Mutex<Storage>>,
}

impl AiService {
    pub fn new(storage: Arc<Mutex<Storage>>) -> Self {
        AiService {
            storage,
        }
    }

    /// Process incoming hook event
    pub async fn process_hook_event(
        &self,
        payload: &HookPayload,
    ) -> Result<(), String> {
        let session_id = payload.session_id.as_ref().ok_or("Missing session_id")?;
        let cwd = payload.cwd.as_ref().ok_or("Missing cwd")?;
        let event_name = &payload.hook_event_name;

        let storage = self.storage.lock().await;
        let event_id = generate_uuid();
        let now = Utc::now();

        // Ensure session exists for all known events (except UserPromptSubmit which creates it)
        if event_name != "UserPromptSubmit"
            && storage.get_ai_session(session_id).is_err() {
            storage.upsert_ai_session(session_id, cwd, "working")?;
        }

        match event_name.as_str() {
            "UserPromptSubmit" => {
                // Create or update session with "working" state, zero out ended_at
                storage.upsert_ai_session(session_id, cwd, "working")?;
                storage.reset_session_ended_at(session_id)?;

                // Open a new work span
                let span_id = generate_uuid();
                storage.create_ai_work_span(&span_id, session_id)?;

                // Record event (privacy: don't record prompt)
                storage.create_ai_event(
                    &event_id,
                    session_id,
                    "UserPromptSubmit",
                    None,
                    None,
                )?;

                // Clear any previous pending requests (new prompt = fresh start)
                storage.clean_all_ai_requests(session_id)?;
            }

            "PostToolUse" => {
                // Keep state as working, record tool name
                let tool_name = payload.tool_name.as_deref();

                storage.create_ai_event(
                    &event_id,
                    session_id,
                    "PostToolUse",
                    tool_name,
                    None,
                )?;

                // Update last_tool and state
                if tool_name.is_some() {
                    storage.upsert_ai_session(session_id, cwd, "working")?;
                }

                // If there's a matching pending request with same input hash, clean it
                if let Some(tool) = tool_name {
                    if let Ok(tool_input_json) = payload.tool_input.as_ref()
                        .ok_or("Missing tool_input")
                        .map(|v| v.to_string()) {
                        let input_hash = super::utils::hash_request(&tool_input_json);

                        if let Ok(requests) = storage.get_pending_ai_requests(session_id) {
                            for req in requests {
                                if req.tool_name == tool && req.input_hash.as_deref() == Some(&input_hash) {
                                    storage.clean_ai_request(&req.request_id)?;
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            "PostToolUseFailure" => {
                // Keep state as working, record error type (generic only, no tool_input text)
                let error_type = Some("error");

                storage.create_ai_event(
                    &event_id,
                    session_id,
                    "PostToolUseFailure",
                    None,
                    error_type,
                )?;

                // Also try to clean matching pending request
                if let Some(tool) = payload.tool_name.as_deref() {
                    if let Ok(tool_input_json) = payload.tool_input.as_ref()
                        .ok_or("Missing tool_input")
                        .map(|v| v.to_string()) {
                        let input_hash = super::utils::hash_request(&tool_input_json);

                        if let Ok(requests) = storage.get_pending_ai_requests(session_id) {
                            for req in requests {
                                if req.tool_name == tool && req.input_hash.as_deref() == Some(&input_hash) {
                                    storage.clean_ai_request(&req.request_id)?;
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            "PermissionRequest" => {
                // Create pending request, state will become waiting_you after 1 second
                let request_id = generate_uuid();
                let tool_name = payload.tool_name.as_deref().unwrap_or("unknown");

                // Calculate input hash for matching
                let input_hash = payload.tool_input.as_ref()
                    .map(|v| v.to_string())
                    .map(|s| super::utils::hash_request(&s));

                storage.create_ai_request_with_hash(&request_id, session_id, tool_name, input_hash.as_deref())?;

                storage.create_ai_event(
                    &event_id,
                    session_id,
                    "PermissionRequest",
                    Some(tool_name),
                    None,
                )?;

                // Note: state transition to waiting_you happens after 1s delay (handled elsewhere)
            }

            "Stop" => {
                // End session with "done" state
                storage.update_ai_session_state(session_id, "done", Some(now))?;

                // Close any open work span
                if let Ok(spans) = storage.get_ai_work_spans(session_id) {
                    if let Some(span) = spans.iter().find(|s| s.end_at.is_none()) {
                        let _ = storage.end_ai_work_span(&span.span_id);
                    }
                }

                storage.create_ai_event(
                    &event_id,
                    session_id,
                    "Stop",
                    None,
                    None,
                )?;

                // Clean pending requests
                storage.clean_all_ai_requests(session_id)?;
            }

            "StopFailure" => {
                // End session with "error" state
                storage.update_ai_session_state(session_id, "error", Some(now))?;

                // Close any open work span
                if let Ok(spans) = storage.get_ai_work_spans(session_id) {
                    if let Some(span) = spans.iter().find(|s| s.end_at.is_none()) {
                        let _ = storage.end_ai_work_span(&span.span_id);
                    }
                }

                storage.create_ai_event(
                    &event_id,
                    session_id,
                    "StopFailure",
                    None,
                    None,
                )?;

                // Clean pending requests
                storage.clean_all_ai_requests(session_id)?;
            }

            "SessionEnd" => {
                // Final state: stopped
                storage.update_ai_session_state(session_id, "stopped", Some(now))?;

                // Close any open work span
                if let Ok(spans) = storage.get_ai_work_spans(session_id) {
                    if let Some(span) = spans.iter().find(|s| s.end_at.is_none()) {
                        let _ = storage.end_ai_work_span(&span.span_id);
                    }
                }

                storage.create_ai_event(
                    &event_id,
                    session_id,
                    "SessionEnd",
                    None,
                    None,
                )?;

                // Clean all pending requests
                storage.clean_all_ai_requests(session_id)?;
            }

            "Notification" => {
                // Just log, don't change state
                storage.create_ai_event(
                    &event_id,
                    session_id,
                    "Notification",
                    None,
                    None,
                )?;
            }

            _ => {
                return Err(format!("Unknown event type: {}", event_name));
            }
        }

        Ok(())
    }

    /// Calculate current state for a session considering timeouts
    pub async fn calculate_session_state(&self, session_id: &str) -> Result<String, String> {
        let storage = self.storage.lock().await;
        let session = storage.get_ai_session(session_id)?;

        let current_state = &session.state;
        let now = Utc::now();
        let last_event = chrono::DateTime::parse_from_rfc3339(&session.last_event_at)
            .ok()
            .map(|dt| dt.with_timezone(&Utc));

        // Check for pending requests to determine waiting_you
        let has_pending = storage.get_pending_ai_requests(session_id)
            .ok()
            .map(|reqs| !reqs.is_empty())
            .unwrap_or(false);

        if let Some(last_event_time) = last_event {
            let elapsed = now.signed_duration_since(last_event_time);

            // no_signal has highest priority (after 30 minutes)
            if elapsed.num_minutes() >= 30
                && (current_state == "working" || current_state == "waiting_you") {
                return Ok("no_signal".to_string());
            }

            match current_state.as_str() {
                "working" => {
                    // Transition to waiting_you if pending request exists and >1s elapsed
                    if has_pending && elapsed.num_seconds() > 1 {
                        return Ok("waiting_you".to_string());
                    }
                }
                "waiting_you" => {
                    // Stay in waiting_you if still has pending requests
                    if !has_pending {
                        // No more pending, go back to working
                        return Ok("working".to_string());
                    }
                }
                "done" | "error" => {
                    // Transition to stopped after 10 minutes
                    if elapsed.num_minutes() >= 10 {
                        storage.update_ai_session_state(
                            session_id,
                            "stopped",
                            session.ended_at.as_ref().and_then(|s|
                                chrono::DateTime::parse_from_rfc3339(s).ok().map(|dt| dt.with_timezone(&Utc))
                            ),
                        )?;
                        return Ok("stopped".to_string());
                    }
                }
                _ => {}
            }
        }

        Ok(current_state.clone())
    }

    /// Calculate elapsed working time (excluding waiting_you)
    pub async fn calculate_ai_elapsed_ms(&self, session_id: &str) -> Result<u64, String> {
        let storage = self.storage.lock().await;
        let session = storage.get_ai_session(session_id)?;

        // If stored value exists, return it
        if session.ai_elapsed_ms > 0 {
            return Ok(session.ai_elapsed_ms);
        }

        // Calculate from start to end (or now)
        let start = chrono::DateTime::parse_from_rfc3339(&session.started_at)
            .ok()
            .map(|dt| dt.with_timezone(&Utc))
            .ok_or("Invalid started_at")?;

        let end = session.ended_at.as_ref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok().map(|dt| dt.with_timezone(&Utc)))
            .unwrap_or_else(Utc::now);

        let elapsed = end.signed_duration_since(start);
        let ms = elapsed.num_milliseconds().max(0) as u64;

        Ok(ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_service_creation() {
        let storage = Arc::new(Mutex::new(
            Storage::open_memory().expect("Failed to create in-memory storage")
        ));
        let _service = AiService::new(storage);
    }

    #[tokio::test]
    async fn test_process_user_prompt_submit() {
        let storage = Arc::new(Mutex::new(
            Storage::open_memory().expect("Failed to create in-memory storage")
        ));
        let service = AiService::new(storage.clone());

        let payload = HookPayload {
            hook_event_name: "UserPromptSubmit".to_string(),
            session_id: Some("test-session".to_string()),
            cwd: Some("/test/path".to_string()),
            transcript_path: None,
            prompt: None,
            tool_name: None,
            tool_input: None,
            last_assistant_message: None,
        };

        let result = service.process_hook_event(&payload).await;
        assert!(result.is_ok());

        // Verify session was created
        let storage_guard = storage.lock().await;
        let session = storage_guard.get_ai_session("test-session");
        assert!(session.is_ok());
    }
}
