use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;
use crate::storage::Storage;
use super::models::*;

pub struct AiService {
    storage: Storage,
    // Hash of tool_name + tool_input for PermissionRequest matching
    pending_request_hashes: HashMap<String, String>,
}

impl AiService {
    pub fn new(storage: Storage) -> Self {
        AiService {
            storage,
            pending_request_hashes: HashMap::new(),
        }
    }

    pub async fn process_hook_event(
        &mut self,
        payload: &HookPayload,
    ) -> Result<(), String> {
        let session_id = payload.session_id.as_ref().ok_or("missing session_id")?;
        let cwd = payload.cwd.as_ref().ok_or("missing cwd")?;
        let event_name = payload.hook_event_name.as_str();

        let now = Utc::now().to_rfc3339();

        // Get or create session
        let mut session = self
            .storage
            .get_ai_session(session_id)
            .unwrap_or_else(|| AiSession {
                session_id: session_id.clone(),
                cwd: cwd.clone(),
                state: "working".to_string(),
                started_at: now.clone(),
                ended_at: None,
                last_event_at: now.clone(),
                created_at: now.clone(),
                updated_at: now.clone(),
            });

        // Record event
        self.storage.create_ai_event(
            uuid(),
            session_id,
            event_name,
            payload.tool_name.as_deref(),
            None,
        )?;

        // Process state transitions
        match event_name {
            "UserPromptSubmit" => {
                session.state = "working".to_string();
                self.start_work_span(&session_id, &now)?;
            }
            "PostToolUse" => {
                session.state = "working".to_string();
                session.last_tool = payload.tool_name.clone();
                // Clean matching pending request
                self.clean_pending_request(session_id, payload.tool_name.as_deref());
            }
            "PostToolUseFailure" => {
                session.state = "working".to_string();
                self.clean_pending_request(session_id, payload.tool_name.as_deref());
            }
            "PermissionRequest" => {
                // Create pending request
                let request_id = uuid();
                self.storage.create_ai_request(
                    &request_id,
                    session_id,
                    payload.tool_name.as_deref().unwrap_or("unknown"),
                )?;

                // Store hash for later matching
                let hash = self.hash_request(&payload.tool_name, &payload.tool_input);
                self.pending_request_hashes
                    .insert(session_id.to_string(), hash);

                // Don't change state here; it will transition to waiting_you after 1s
                // when queried with get_ai_state
            }
            "Stop" => {
                session.state = "done".to_string();
                session.ended_at = Some(now.clone());
                self.end_work_span(&session_id, &now)?;
                self.clean_all_pending_requests(session_id);
            }
            "StopFailure" => {
                session.state = "error".to_string();
                session.ended_at = Some(now.clone());
                self.end_work_span(&session_id, &now)?;
                self.clean_all_pending_requests(session_id);
            }
            "SessionEnd" => {
                session.state = "stopped".to_string();
                session.ended_at = Some(now.clone());
                self.end_work_span(&session_id, &now)?;
                self.clean_all_pending_requests(session_id);
            }
            "Notification" => {
                // Ignore for now
            }
            _ => {}
        }

        // Update last_event_at
        session.last_event_at = now;
        session.updated_at = now;

        // Save session
        self.storage.save_ai_session(&session)?;

        Ok(())
    }

    pub fn calculate_session_state(&self, session: &AiSession) -> String {
        // Check if session has pending requests older than 1s
        let now = Utc::now();
        let last_event = DateTime::parse_from_rfc3339(&session.last_event_at)
            .unwrap_or_else(|_| Utc::now().with_timezone(&chrono::FixedOffset::east_opt(0).unwrap()))
            .with_timezone(&Utc);

        let time_since_last_event = now - last_event;

        // Check for no_signal (30 min without event)
        if session.state == "working" && time_since_last_event > Duration::minutes(30) {
            return "no_signal".to_string();
        }

        // Check for waiting_you (PermissionRequest pending > 1s)
        if session.state == "working" {
            if let Ok(requests) = self.storage.get_pending_requests(&session.session_id) {
                for req in requests {
                    if let Ok(created) = DateTime::parse_from_rfc3339(&req.created_at) {
                        let created_utc = created.with_timezone(&Utc);
                        if now - created_utc > Duration::seconds(1) && req.cleaned_at.is_none() {
                            return "waiting_you".to_string();
                        }
                    }
                }
            }
        }

        session.state.clone()
    }

    pub fn calculate_ai_elapsed_ms(&self, session_id: &str) -> u64 {
        // Sum all work spans
        match self.storage.get_work_spans(session_id) {
            Ok(spans) => {
                let mut total_ms = 0u64;
                for span in spans {
                    if let (Ok(start), Ok(end)) = (
                        DateTime::parse_from_rfc3339(&span.start_at),
                        span.end_at.as_ref().and_then(|s| DateTime::parse_from_rfc3339(s).ok()),
                    ) {
                        let duration = end
                            .unwrap_or_else(|| Utc::now().with_timezone(&chrono::FixedOffset::east_opt(0).unwrap()))
                            .with_timezone(&Utc)
                            - start.with_timezone(&Utc);
                        total_ms += duration.num_milliseconds() as u64;
                    }
                }
                total_ms
            }
            Err(_) => 0,
        }
    }

    fn start_work_span(&mut self, session_id: &str, now: &str) -> Result<(), String> {
        let span_id = uuid();
        self.storage
            .create_work_span(&span_id, session_id, now, None)?;
        Ok(())
    }

    fn end_work_span(&mut self, session_id: &str, now: &str) -> Result<(), String> {
        // End the last open span
        if let Ok(spans) = self.storage.get_work_spans(session_id) {
            if let Some(last_span) = spans.last() {
                if last_span.end_at.is_none() {
                    self.storage
                        .update_work_span_end(&last_span.span_id, now)?;
                }
            }
        }
        Ok(())
    }

    fn clean_pending_request(&mut self, session_id: &str, tool_name: Option<&str>) {
        // Clean request with matching tool_name
        if let Ok(requests) = self.storage.get_pending_requests(session_id) {
            for req in requests {
                if req.cleaned_at.is_none()
                    && tool_name.map_or(false, |t| t == req.tool_name)
                {
                    let _ = self.storage.clean_request(&req.request_id);
                }
            }
        }
    }

    fn clean_all_pending_requests(&mut self, session_id: &str) {
        if let Ok(requests) = self.storage.get_pending_requests(session_id) {
            for req in requests {
                if req.cleaned_at.is_none() {
                    let _ = self.storage.clean_request(&req.request_id);
                }
            }
        }
    }

    fn hash_request(
        &self,
        tool_name: &Option<String>,
        tool_input: &Option<serde_json::Value>,
    ) -> String {
        // Simple hash of tool_name + tool_input
        format!(
            "{:?}_{:?}",
            tool_name,
            tool_input.as_ref().map(|v| v.to_string())
        )
    }
}

fn uuid() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{:x}", nanos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_uuid_generation() {
        let u1 = uuid();
        let u2 = uuid();
        assert_eq!(u1.len(), 32); // 128 bits in hex
        assert_ne!(u1, u2); // Should be different
    }
}
