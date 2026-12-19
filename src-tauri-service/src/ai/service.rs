use std::sync::Arc;
use std::collections::HashMap;
use super::models::*;
use crate::storage::Storage;
use chrono::Utc;
use tokio::sync::Mutex;
use super::utils::{generate_uuid, hash_request};

/// OpenBot cards that stop the agent until the person answers, by exact name. Each one was
/// checked against the tool description. Tools that wait only sometimes are left out, and so
/// is every other `mcp__openbot__*` tool.
const OPENBOT_CARDS: [&str; 9] = [
    "mcp__openbot__acknowledge_request",
    "mcp__openbot__ask_ui",
    "mcp__openbot__ask_user",
    "mcp__openbot__request_api_key",
    "mcp__openbot__request_location",
    "mcp__openbot__send_gmail_draft",
    "mcp__openbot_browser__request_link_payment",
    "mcp__openbot_browser__request_takeover",
    "mcp__openbot_browser__request_vault_item",
];

/// Requests that the widget shows as a question
pub fn is_question(tool: &str) -> bool {
    tool == "AskUserQuestion" || OPENBOT_CARDS.contains(&tool)
}

/// Tools that only finish after the person answers. Claude may add the answer to their
/// input, so their requests are matched by name instead of by input.
fn needs_person(tool: &str) -> bool {
    tool == "ExitPlanMode" || is_question(tool)
}

/// OpenBot can also open a card through `tool_call`: answer with the card's own name then.
/// Only the `name` field of the input is read, and nothing of the input is kept.
fn called_tool<'a>(tool: &'a str, input: Option<&serde_json::Value>) -> &'a str {
    if tool != "mcp__openbot__tool_call" {
        return tool;
    }
    let Some(name) = input.and_then(|v| v.get("name")).and_then(|v| v.as_str()) else {
        return tool;
    };
    // `name` comes as "openbot.ask_ui" or as "mcp__openbot__ask_ui"
    let full = match name.split_once('.') {
        Some((server, short)) => format!("mcp__{server}__{short}"),
        None => name.to_string(),
    };
    OPENBOT_CARDS.into_iter().find(|card| *card == full).unwrap_or(tool)
}

fn ensure_span(storage: &Storage, session_id: &str) -> Result<(), String> {
    if storage.get_ai_work_spans(session_id)?.is_empty() {
        storage.create_ai_work_span(&generate_uuid(), session_id)?;
    }
    Ok(())
}

/// What is known about a request and is not in the database.
pub struct Asker {
    /// `None` is the main agent, `Some` is a subagent
    pub agent: Option<String>,
    /// A question already took its own permission_prompt notification
    pub notified: bool,
}

/// Who asked for each request. A request that is not here was asked before the service
/// restarted. In memory only.
pub type RequestAgents = Arc<Mutex<HashMap<String, Asker>>>;

/// Close the pending request that this finished tool call answers: the oldest one with the
/// same input. With `or_unknown_input`, when none has it, the oldest one of this tool whose input
/// is not in memory: it was asked before the service restarted. An agent only answers its own
/// requests and the ones from before a restart.
fn close_request(
    storage: &Storage,
    hashes: &mut HashMap<String, String>,
    agents: &mut HashMap<String, Asker>,
    session_id: &str,
    agent: Option<&str>,
    tool: &str,
    input: Option<&serde_json::Value>,
    or_unknown_input: bool,
) -> Result<(), String> {
    let input_hash = input.map(|v| hash_request(&v.to_string()));
    let pending = storage.get_pending_ai_requests(session_id)?;
    let same_tool = || pending.iter().filter(|r| r.tool_name == tool);
    let owner = |id: &str| agents.get(id).map(|a| a.agent.as_deref());
    let mine = |id: &str| owner(id) == Some(agent);
    let unknown = |id: &str| owner(id).is_none();
    let found = if needs_person(tool) {
        same_tool()
            .find(|r| mine(&r.request_id))
            .or_else(|| same_tool().find(|r| unknown(&r.request_id)))
    } else {
        same_tool()
            .find(|r| {
                mine(&r.request_id)
                    && input_hash.is_some()
                    && hashes.get(&r.request_id) == input_hash.as_ref()
            })
            .or_else(|| {
                same_tool().find(|r| {
                    or_unknown_input
                        && !hashes.contains_key(&r.request_id)
                        && (mine(&r.request_id) || unknown(&r.request_id))
                })
            })
    };
    if let Some(request) = found {
        storage.clean_ai_request(&request.request_id)?;
        hashes.remove(&request.request_id);
        agents.remove(&request.request_id);
        pass_alert_on(storage, session_id, request)?;
    }
    Ok(())
}

/// Call after closing a request. The notification does not say which call has the dialog,
/// and calls that Claude approves by itself are pending too, so the one shown may not be it.
/// When it closes, the oldest hidden call that already existed when the alert appeared takes
/// its place and keeps that time, so the alert never reaches newer calls, however long the
/// chain. It may still outlast the dialog, on calls that are only running.
/// A question keeps its alert to itself.
fn pass_alert_on(storage: &Storage, session_id: &str, closed: &AiRequest) -> Result<(), String> {
    let Some(shown_at) = closed.confirmed_at.as_ref().filter(|_| !needs_person(&closed.tool_name))
    else {
        return Ok(());
    };
    let pending = storage.get_pending_ai_requests(session_id)?;
    if let Some(next) = pending.iter().find(|r| r.confirmed_at.is_none() && r.created_at <= *shown_at) {
        storage.confirm_ai_request_at(&next.request_id, shown_at)?;
    }
    Ok(())
}

/// Close the pending requests of the session that `closes` picks by who asked. It gets `None`
/// for the main agent and for requests from before a restart.
fn close_requests(
    storage: &Storage,
    hashes: &mut HashMap<String, String>,
    agents: &mut HashMap<String, Asker>,
    session_id: &str,
    closes: impl Fn(Option<&str>) -> bool,
) -> Result<(), String> {
    let mut closed = storage.get_pending_ai_requests(session_id)?;
    closed.retain(|r| closes(agents.get(&r.request_id).and_then(|a| a.agent.as_deref())));
    for request in &closed {
        storage.clean_ai_request(&request.request_id)?;
        hashes.remove(&request.request_id);
        agents.remove(&request.request_id);
    }
    // Only after all of them are closed, so the alert goes to one that stays. The oldest alert
    // picks first: a newer one can also reach the calls born after the older one.
    closed.sort_by(|a, b| a.confirmed_at.cmp(&b.confirmed_at));
    for request in &closed {
        pass_alert_on(storage, session_id, request)?;
    }
    Ok(())
}

fn close_open_span(storage: &Storage, session_id: &str) {
    if let Ok(spans) = storage.get_ai_work_spans(session_id) {
        if let Some(span) = spans.iter().find(|s| s.end_at.is_none()) {
            let _ = storage.end_ai_work_span(&span.span_id);
        }
    }
}

pub struct AiService {
    storage: Arc<Mutex<Storage>>,
    input_hashes: Arc<Mutex<HashMap<String, String>>>,
    request_agents: RequestAgents,
}

impl AiService {
    pub fn new(storage: Arc<Mutex<Storage>>, input_hashes: Arc<Mutex<HashMap<String, String>>>) -> Self {
        AiService {
            storage,
            input_hashes,
            request_agents: RequestAgents::default(),
        }
    }

    /// Share who asked for each request between hook calls
    pub fn with_request_agents(mut self, request_agents: RequestAgents) -> Self {
        self.request_agents = request_agents;
        self
    }

    /// Delete the AI records older than the retention period, from the database and memory
    pub async fn apply_retention(&self, retention_days: u32) -> Result<(), String> {
        let mut hashes = self.input_hashes.lock().await;
        let mut agents = self.request_agents.lock().await;
        let storage = self.storage.lock().await;
        for request_id in storage.cleanup_old_ai_records(retention_days)? {
            hashes.remove(&request_id);
            agents.remove(&request_id);
        }
        Ok(())
    }

    /// Process incoming hook event
    pub async fn process_hook_event(
        &self,
        payload: &HookPayload,
    ) -> Result<(), String> {
        let session_id = payload.session_id.as_ref().ok_or("Missing session_id")?;
        let cwd = payload.cwd.as_ref().ok_or("Missing cwd")?;
        let event_name = payload.hook_event_name.as_str();
        let tool_name = payload.tool_name.as_deref();

        let agent = payload.agent_id.as_deref();

        // Lock order: hashes, agents, then storage. Nothing below awaits.
        let mut hashes = self.input_hashes.lock().await;
        let mut agents = self.request_agents.lock().await;
        let storage = self.storage.lock().await;
        let event_id = generate_uuid();
        let now = Utc::now();

        if storage.get_ai_session(session_id).is_err() {
            match event_name {
                // A notification alone (ex.: idle reminder) must not invent a working session.
                "Notification" => return Ok(()),
                "UserPromptSubmit" => {}
                _ => storage.upsert_ai_session(session_id, cwd, "working")?,
            }
        }

        match event_name {
            "UserPromptSubmit" => {
                storage.upsert_ai_session(session_id, cwd, "working")?;
                storage.reset_session_ended_at(session_id)?;

                // A new prompt closes whatever the previous turn left open
                close_open_span(&storage, session_id);
                storage.create_ai_work_span(&generate_uuid(), session_id)?;

                // Privacy: the prompt is never recorded
                storage.create_ai_event(&event_id, session_id, event_name, None, None)?;
                // The dialog of a background subagent stays: Claude also sends this by itself
                // when one of them ends, with another still waiting
                close_requests(&storage, &mut hashes, &mut agents, session_id, |owner| owner.is_none())?;
            }

            "PostToolUse" => {
                ensure_span(&storage, session_id)?;
                storage.create_ai_event(&event_id, session_id, event_name, tool_name, None)?;

                if let Some(tool) = tool_name {
                    storage.upsert_ai_session(session_id, cwd, "working")?;
                    let input = payload.tool_input.as_ref();
                    let tool = called_tool(tool, input);
                    close_request(&storage, &mut hashes, &mut agents, session_id, agent, tool, input, true)?;
                }
            }

            "PostToolUseFailure" => {
                ensure_span(&storage, session_id)?;
                // Generic error type only, never tool input or output
                storage.create_ai_event(&event_id, session_id, event_name, None, Some("error"))?;

                if let Some(tool) = tool_name {
                    let input = payload.tool_input.as_ref();
                    let tool = called_tool(tool, input);
                    close_request(&storage, &mut hashes, &mut agents, session_id, agent, tool, input, true)?;
                }
            }

            // Sent when a group of tool calls is resolved, including calls the person denied
            // with a note. It is the only signal for that case.
            "PostToolBatch" => {
                for call in payload.tool_calls.iter().flatten() {
                    let input = call.tool_input.as_ref();
                    let tool = called_tool(&call.tool_name, input);
                    // The batch repeats calls already closed above, so only an exact match
                    close_request(&storage, &mut hashes, &mut agents, session_id, agent, tool, input, false)?;
                }
            }

            "PermissionRequest" => {
                ensure_span(&storage, session_id)?;
                let request_id = generate_uuid();
                let tool_name = called_tool(tool_name.unwrap_or("unknown"), payload.tool_input.as_ref());

                // Input hash lives in memory only, never in the database. Requests that are
                // matched by name need none.
                if let Some(input) = payload.tool_input.as_ref().filter(|_| !needs_person(tool_name)) {
                    let input_hash = hash_request(&input.to_string());
                    hashes.insert(request_id.clone(), input_hash);
                }

                storage.create_ai_request(&request_id, session_id, tool_name)?;
                let asker = Asker { agent: agent.map(String::from), notified: false };
                agents.insert(request_id.clone(), asker);
                // Claude also sends this for calls the host approves by itself, so only tools
                // that always wait for the person count right away. The others wait for the
                // permission_prompt notification.
                if needs_person(tool_name) {
                    storage.confirm_ai_request(&request_id)?;
                }
                storage.create_ai_event(&event_id, session_id, event_name, Some(tool_name), None)?;
            }

            "Notification" => {
                if payload.notification_type.as_deref() == Some("permission_prompt") {
                    let pending = storage.get_pending_ai_requests(session_id)?;
                    // Each dialog sends one notification, also when it waits behind another.
                    // An open question takes the first one as its own; one more means that a
                    // permission is waiting too.
                    let question = pending.iter().find(|r| {
                        needs_person(&r.tool_name)
                            && !agents.get(&r.request_id).is_some_and(|a| a.notified)
                    });
                    if let Some(question) = question {
                        if let Some(asker) = agents.get_mut(&question.request_id) {
                            asker.notified = true;
                        }
                    } else if let Some(request) = pending.iter().find(|r| r.confirmed_at.is_none()) {
                        // Claude shows one dialog at a time, oldest first
                        storage.confirm_ai_request(&request.request_id)?;
                    }
                }
                storage.create_ai_event(&event_id, session_id, event_name, None, None)?;
            }

            "Stop" | "StopFailure" | "SessionEnd" | "Interrupt" => {
                // Interrupt: the person pressed Esc or denied a dialog, and the turn is over
                let state = match event_name {
                    "Stop" => "done",
                    "StopFailure" => "error",
                    _ => "stopped",
                };
                storage.update_ai_session_state(session_id, state, Some(now))?;
                close_open_span(&storage, session_id);
                storage.create_ai_event(&event_id, session_id, event_name, None, None)?;
                // Background subagents outlive the turn of the main agent. Their dialogs stay
                // until Stop no longer lists them: a stopped one sends no other signal.
                let ends_session = matches!(event_name, "SessionEnd" | "Interrupt");
                close_requests(&storage, &mut hashes, &mut agents, session_id, |owner| match owner {
                    Some(id) if !ends_session => {
                        payload.background_tasks.as_ref().is_some_and(|alive| !alive.iter().any(|a| a == id))
                    }
                    _ => true,
                })?;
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
        // A tool that is still running keeps the session alive, seen by the person or not
        let has_open_call = !pending_requests.is_empty();
        let has_pending = pending_requests.iter().any(|r| r.confirmed_at.is_some());

        // Find oldest visible request (created_at)
        let oldest_request_time = if has_pending {
            pending_requests.iter().filter(|r| r.confirmed_at.is_some()).min_by_key(|r| &r.created_at)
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
            if !has_open_call && elapsed.num_minutes() >= 30 && current_state == "working" {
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
            notification_type: None,
            tool_calls: None,
            agent_id: None,
            background_tasks: None,
        };

        let result = service.process_hook_event(&payload).await;
        assert!(result.is_ok());

        // Verify session was created
        let storage_guard = storage.lock().await;
        let session = storage_guard.get_ai_session("test-session");
        assert!(session.is_ok());
    }
}
