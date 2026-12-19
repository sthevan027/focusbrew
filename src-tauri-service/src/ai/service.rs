use std::sync::Arc;
use std::collections::HashMap;
use super::models::*;
use crate::storage::Storage;
use chrono::Utc;
use tokio::sync::Mutex;
use super::utils::generate_uuid;

pub struct AiService {
    storage: Arc<Mutex<Storage>>,
    input_hashes: Arc<Mutex<HashMap<String, String>>>,
}

impl AiService {
    pub fn new(storage: Arc<Mutex<Storage>>, input_hashes: Arc<Mutex<HashMap<String, String>>>) -> Self {
        AiService {
            storage,
            input_hashes,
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

                // Close any previously open span (new prompt interrupts the previous one)
                if let Ok(spans) = storage.get_ai_work_spans(session_id) {
                    if let Some(span) = spans.iter().find(|s| s.end_at.is_none()) {
                        let _ = storage.end_ai_work_span(&span.span_id);
                    }
                }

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
                // Remove hashes from memory for all requests being cleared
                if let Ok(requests) = storage.get_pending_ai_requests(session_id) {
                    let mut hashes = self.input_hashes.lock().await;
                    for req in requests {
                        hashes.remove(&req.request_id);
                    }
                }
                storage.clean_all_ai_requests(session_id)?;
            }

            "PostToolUse" => {
                // Keep state as working, record tool name
                let tool_name = payload.tool_name.as_deref();

                // If this is the first event for this session, create a span
                if let Ok(spans) = storage.get_ai_work_spans(session_id) {
                    if spans.is_empty() {
                        let span_id = generate_uuid();
                        storage.create_ai_work_span(&span_id, session_id)?;
                    }
                }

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
                        let hashes = self.input_hashes.lock().await;

                        if let Ok(requests) = storage.get_pending_ai_requests(session_id) {
                            for req in requests {
                                if req.tool_name == tool && hashes.get(&req.request_id).map(|h| h.as_str()) == Some(&input_hash) {
                                    let request_id = req.request_id.clone();
                                    drop(hashes);
                                    storage.clean_ai_request(&request_id)?;
                                    // Remove hash from memory
                                    let mut hashes = self.input_hashes.lock().await;
                                    hashes.remove(&request_id);
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            "PostToolUseFailure" => {
                // If this is the first event for this session, create a span
                if let Ok(spans) = storage.get_ai_work_spans(session_id) {
                    if spans.is_empty() {
                        let span_id = generate_uuid();
                        storage.create_ai_work_span(&span_id, session_id)?;
                    }
                }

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
                        let hashes = self.input_hashes.lock().await;

                        if let Ok(requests) = storage.get_pending_ai_requests(session_id) {
                            for req in requests {
                                if req.tool_name == tool && hashes.get(&req.request_id).map(|h| h.as_str()) == Some(&input_hash) {
                                    let request_id = req.request_id.clone();
                                    drop(hashes);
                                    storage.clean_ai_request(&request_id)?;
                                    // Remove hash from memory
                                    let mut hashes = self.input_hashes.lock().await;
                                    hashes.remove(&request_id);
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            "PermissionRequest" => {
                // If this is the first event for this session, create a span
                if let Ok(spans) = storage.get_ai_work_spans(session_id) {
                    if spans.is_empty() {
                        let span_id = generate_uuid();
                        storage.create_ai_work_span(&span_id, session_id)?;
                    }
                }

                // Create pending request, state will become waiting_you after 1 second
                let request_id = generate_uuid();
                let tool_name = payload.tool_name.as_deref().unwrap_or("unknown");

                // Store input hash in memory (never in database for privacy)
                if let Ok(tool_input_json) = payload.tool_input.as_ref()
                    .ok_or("Missing tool_input")
                    .map(|v| v.to_string()) {
                    let input_hash = super::utils::hash_request(&tool_input_json);
                    let mut hashes = self.input_hashes.lock().await;
                    hashes.insert(request_id.clone(), input_hash);
                }

                storage.create_ai_request(&request_id, session_id, tool_name)?;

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

                // Clean pending requests and remove hashes from memory
                if let Ok(requests) = storage.get_pending_ai_requests(session_id) {
                    let mut hashes = self.input_hashes.lock().await;
                    for req in requests {
                        hashes.remove(&req.request_id);
                    }
                }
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

                // Clean pending requests and remove hashes from memory
                if let Ok(requests) = storage.get_pending_ai_requests(session_id) {
                    let mut hashes = self.input_hashes.lock().await;
                    for req in requests {
                        hashes.remove(&req.request_id);
                    }
                }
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

                // Clean all pending requests and remove hashes from memory
                if let Ok(requests) = storage.get_pending_ai_requests(session_id) {
                    let mut hashes = self.input_hashes.lock().await;
                    for req in requests {
                        hashes.remove(&req.request_id);
                    }
                }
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
        let pending_requests = storage.get_pending_ai_requests(session_id)
            .ok()
            .unwrap_or_default();
        let has_pending = !pending_requests.is_empty();

        // Find oldest pending request (created_at)
        let oldest_request_time = if has_pending {
            pending_requests.iter().min_by_key(|r| &r.created_at)
                .and_then(|r| chrono::DateTime::parse_from_rfc3339(&r.created_at)
                    .ok()
                    .map(|dt| dt.with_timezone(&Utc)))
        } else {
            None
        };

        if let Some(last_event_time) = last_event {
            let elapsed = now.signed_duration_since(last_event_time);

            // Check waiting_you first (has priority over no_signal)
            if has_pending {
                if let Some(oldest_time) = oldest_request_time {
                    let time_since_request = now.signed_duration_since(oldest_time);
                    if time_since_request.num_milliseconds() >= 1000 {
                        return Ok("waiting_you".to_string());
                    }
                }
            }

            // no_signal check (only if not waiting_you and not in a pending state)
            if !has_pending && elapsed.num_minutes() >= 30 && current_state == "working" {
                return Ok("no_signal".to_string());
            }

            match current_state.as_str() {
                "working" => {
                    // Keep working if no pending and no_signal threshold not met
                }
                "waiting_you" => {
                    // Stay in waiting_you as long as there are pending requests
                    if !has_pending {
                        // No more pending, go back to working
                        return Ok("working".to_string());
                    }
                }
                "done" | "error" => {
                    // Transition to stopped after 10 minutes (computed only, don't write to DB)
                    if elapsed.num_minutes() >= 10 {
                        return Ok("stopped".to_string());
                    }
                }
                _ => {}
            }
        }

        Ok(current_state.clone())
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
        let hashes = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let _service = AiService::new(storage, hashes);
    }

    #[tokio::test]
    async fn test_process_user_prompt_submit() {
        let storage = Arc::new(Mutex::new(
            Storage::open_memory().expect("Failed to create in-memory storage")
        ));
        let hashes = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let service = AiService::new(storage.clone(), hashes);

        let payload = HookPayload {
            hook_event_name: "UserPromptSubmit".to_string(),
            session_id: Some("test-session".to_string()),
            cwd: Some("/test/path".to_string()),
            tool_name: None,
            tool_input: None,
        };

        let result = service.process_hook_event(&payload).await;
        assert!(result.is_ok());

        // Verify session was created
        let storage_guard = storage.lock().await;
        let session = storage_guard.get_ai_session("test-session");
        assert!(session.is_ok());
    }
}
