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

        match event_name.as_str() {
            "UserPromptSubmit" => {
                // Create or update session with "working" state
                storage.upsert_ai_session(session_id, cwd, "working")?;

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

                // Update last_tool
                if tool_name.is_some() {
                    storage.upsert_ai_session(session_id, cwd, "working")?;
                }

                // If there's a matching pending request, clean it
                if let Some(tool) = tool_name {
                    if let Ok(requests) = storage.get_pending_ai_requests(session_id) {
                        for req in requests {
                            if req.tool_name == tool {
                                storage.clean_ai_request(&req.request_id)?;
                                break;
                            }
                        }
                    }
                }
            }

            "PostToolUseFailure" => {
                // Keep state as working, record error type
                let error_type = payload.tool_input.as_ref()
                    .and_then(|v| v.get("error_type"))
                    .and_then(|v| v.as_str());

                storage.create_ai_event(
                    &event_id,
                    session_id,
                    "PostToolUseFailure",
                    None,
                    error_type,
                )?;
            }

            "PermissionRequest" => {
                // Create pending request, state will become waiting_you after 1 second
                let request_id = generate_uuid();
                let tool_name = payload.tool_name.as_deref().unwrap_or("unknown");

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

        if let Some(last_event_time) = last_event {
            let elapsed = now.signed_duration_since(last_event_time);

            match current_state.as_str() {
                "working" | "waiting_you" => {
                    // No signal after 30 minutes
                    if elapsed.num_minutes() >= 30 {
                        return Ok("no_signal".to_string());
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
            prompt_id: None,
            permission_mode: None,
            effort: None,
            model: None,
            context_window: None,
            tool_name: None,
            tool_input: None,
            permission_suggestions: None,
            stop_hook_active: None,
            background_tasks: None,
            session_crons: None,
            reason: None,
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
