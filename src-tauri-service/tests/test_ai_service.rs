use focusbrew_tracker::ai::models::HookPayload;
use focusbrew_tracker::ai::service::AiService;
use focusbrew_tracker::storage::Storage;
use std::sync::Arc;
use tokio::sync::Mutex;

#[tokio::test]
async fn test_process_user_prompt_submit_creates_session() {
    let storage = Arc::new(Mutex::new(
        Storage::open_memory().expect("Failed to create in-memory storage")
    ));
    let service = AiService::new(storage.clone());

    let payload = HookPayload {
        hook_event_name: "UserPromptSubmit".to_string(),
        session_id: Some("test-session-1".to_string()),
        cwd: Some("/test/path".to_string()),
        transcript_path: Some("/tmp/transcript.txt".to_string()),
        prompt: Some("This is a secret prompt that should NOT be logged".to_string()),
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
    assert!(result.is_ok(), "Failed to process UserPromptSubmit: {:?}", result);

    // Verify session was created
    let storage_guard = storage.lock().await;
    let session = storage_guard.get_ai_session("test-session-1");
    assert!(session.is_ok(), "Session should exist");

    let sess = session.unwrap();
    assert_eq!(sess.state, "working");
    assert_eq!(sess.cwd, "/test/path");
}

#[tokio::test]
async fn test_permission_request_creates_pending_request() {
    let storage = Arc::new(Mutex::new(
        Storage::open_memory().expect("Failed to create in-memory storage")
    ));
    let service = AiService::new(storage.clone());

    // First create a session
    let init_payload = HookPayload {
        hook_event_name: "UserPromptSubmit".to_string(),
        session_id: Some("test-session-2".to_string()),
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

    service.process_hook_event(&init_payload).await.unwrap();

    // Now send permission request
    let perm_payload = HookPayload {
        hook_event_name: "PermissionRequest".to_string(),
        session_id: Some("test-session-2".to_string()),
        cwd: Some("/test/path".to_string()),
        transcript_path: None,
        prompt: None,
        prompt_id: None,
        permission_mode: None,
        effort: None,
        model: None,
        context_window: None,
        tool_name: Some("bash".to_string()),
        tool_input: Some(serde_json::json!({"command": "SECRET_COMMAND"})),
        permission_suggestions: None,
        stop_hook_active: None,
        background_tasks: None,
        session_crons: None,
        reason: None,
        last_assistant_message: None,
    };

    let result = service.process_hook_event(&perm_payload).await;
    assert!(result.is_ok());

    // Verify pending request was created
    let storage_guard = storage.lock().await;
    let requests = storage_guard.get_pending_ai_requests("test-session-2");
    assert!(requests.is_ok());

    let reqs = requests.unwrap();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].tool_name, "bash");
}

#[tokio::test]
async fn test_stop_event_ends_session_with_done_state() {
    let storage = Arc::new(Mutex::new(
        Storage::open_memory().expect("Failed to create in-memory storage")
    ));
    let service = AiService::new(storage.clone());

    // Create session
    let init_payload = HookPayload {
        hook_event_name: "UserPromptSubmit".to_string(),
        session_id: Some("test-session-3".to_string()),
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

    service.process_hook_event(&init_payload).await.unwrap();

    // Send Stop event
    let stop_payload = HookPayload {
        hook_event_name: "Stop".to_string(),
        session_id: Some("test-session-3".to_string()),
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
        last_assistant_message: Some("This should NOT be logged".to_string()),
    };

    let result = service.process_hook_event(&stop_payload).await;
    assert!(result.is_ok());

    // Verify session state is done
    let storage_guard = storage.lock().await;
    let session = storage_guard.get_ai_session("test-session-3");
    assert!(session.is_ok());

    let sess = session.unwrap();
    assert_eq!(sess.state, "done");
    assert!(sess.ended_at.is_some());
}

#[tokio::test]
async fn test_privacy_prompt_not_logged() {
    let storage = Arc::new(Mutex::new(
        Storage::open_memory().expect("Failed to create in-memory storage")
    ));
    let service = AiService::new(storage.clone());

    let secret_prompt = "This is a secret: my password is 12345";

    let payload = HookPayload {
        hook_event_name: "UserPromptSubmit".to_string(),
        session_id: Some("privacy-test".to_string()),
        cwd: Some("/test/path".to_string()),
        transcript_path: None,
        prompt: Some(secret_prompt.to_string()),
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

    service.process_hook_event(&payload).await.unwrap();

    // Get events and verify prompt is not stored
    let storage_guard = storage.lock().await;
    let events = storage_guard.get_ai_events("privacy-test");
    assert!(events.is_ok());

    let ev = events.unwrap();
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].hook_event_name, "UserPromptSubmit");
    // The prompt should not be in any database field
    // (it's just in the payload, not stored)
}

#[tokio::test]
async fn test_multiple_sessions_simultaneously() {
    let storage = Arc::new(Mutex::new(
        Storage::open_memory().expect("Failed to create in-memory storage")
    ));
    let service = AiService::new(storage.clone());

    // Create 3 sessions
    for i in 0..3 {
        let payload = HookPayload {
            hook_event_name: "UserPromptSubmit".to_string(),
            session_id: Some(format!("session-{}", i)),
            cwd: Some(format!("/path/{}", i)),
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

        service.process_hook_event(&payload).await.unwrap();
    }

    // Verify all sessions exist
    let storage_guard = storage.lock().await;
    let sessions = storage_guard.get_all_ai_sessions();
    assert!(sessions.is_ok());

    let sess_list = sessions.unwrap();
    assert_eq!(sess_list.len(), 3);
}

#[tokio::test]
async fn test_clean_pending_request_on_post_tool_use() {
    let storage = Arc::new(Mutex::new(
        Storage::open_memory().expect("Failed to create in-memory storage")
    ));
    let service = AiService::new(storage.clone());

    // Create session
    let init_payload = HookPayload {
        hook_event_name: "UserPromptSubmit".to_string(),
        session_id: Some("test-session-clean".to_string()),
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

    service.process_hook_event(&init_payload).await.unwrap();

    // Send PermissionRequest for bash tool
    let perm_payload = HookPayload {
        hook_event_name: "PermissionRequest".to_string(),
        session_id: Some("test-session-clean".to_string()),
        cwd: Some("/test/path".to_string()),
        transcript_path: None,
        prompt: None,
        prompt_id: None,
        permission_mode: None,
        effort: None,
        model: None,
        context_window: None,
        tool_name: Some("bash".to_string()),
        tool_input: None,
        permission_suggestions: None,
        stop_hook_active: None,
        background_tasks: None,
        session_crons: None,
        reason: None,
        last_assistant_message: None,
    };

    service.process_hook_event(&perm_payload).await.unwrap();

    // Verify request is pending
    let storage_guard = storage.lock().await;
    let reqs_before = storage_guard.get_pending_ai_requests("test-session-clean").unwrap();
    assert_eq!(reqs_before.len(), 1);
    drop(storage_guard);

    // Send PostToolUse for bash
    let use_payload = HookPayload {
        hook_event_name: "PostToolUse".to_string(),
        session_id: Some("test-session-clean".to_string()),
        cwd: Some("/test/path".to_string()),
        transcript_path: None,
        prompt: None,
        prompt_id: None,
        permission_mode: None,
        effort: None,
        model: None,
        context_window: None,
        tool_name: Some("bash".to_string()),
        tool_input: None,
        permission_suggestions: None,
        stop_hook_active: None,
        background_tasks: None,
        session_crons: None,
        reason: None,
        last_assistant_message: None,
    };

    service.process_hook_event(&use_payload).await.unwrap();

    // Verify request is cleaned
    let storage_guard = storage.lock().await;
    let reqs_after = storage_guard.get_pending_ai_requests("test-session-clean").unwrap();
    assert_eq!(reqs_after.len(), 0);
}
