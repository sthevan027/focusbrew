//! Testes de aceite da Fase 1a (PR #48), pelas rotas reais. Copiar para src-tauri-service/tests/test_ai_routes.rs.
//! Usam um banco temporário e um cofre em memória: nunca o banco nem o cofre reais.
//! `pass(n)` simula n minutos: empurra para trás todas as colunas `*_at` das tabelas `ai_*`.
//! Por isso, os horários precisam ficar nessas colunas.
use axum::{body::Body, http::Request};
use focusbrew_tracker::{
    ai::{
        auth::AuthKeys,
        keystore::{InMemoryKeyStore, KeyStore},
        utils::generate_uuid,
    },
    api::{build_router, AppState},
    models::Config,
    storage::Storage,
};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

const HOOK: &str = "hook-key-for-tests";
const APP: &str = "app-key-for-tests";

struct Api {
    router: axum::Router,
    path: String,
}

impl Drop for Api {
    fn drop(&mut self) {
        // No Windows o arquivo só pode ser apagado depois de fechar o banco.
        self.router = axum::Router::new();
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.path));
        }
    }
}

impl Api {
    fn new() -> Self {
        Self::with_keys(true)
    }

    fn with_keys(create: bool) -> Self {
        STARTED.with(|s| s.set(Some(std::time::Instant::now())));
        let file = format!("focusbrew-ai-test-{}.db", generate_uuid());
        let path = std::env::temp_dir().join(file).to_string_lossy().to_string();
        let store = InMemoryKeyStore::new();
        if create {
            store.set_key("ai-hook-key", HOOK).unwrap();
            store.set_key("ai-app-key", APP).unwrap();
        }
        let mut state = AppState::new(Storage::new(&path).unwrap(), Config::default());
        state.auth_keys = AuthKeys::new(Arc::new(store));
        Api { router: build_router(state), path }
    }

    async fn call(&self, method: &str, uri: &str, key: &str, body: Vec<u8>) -> (u16, String) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {key}"))
            .header("content-type", "application/json")
            .header("content-length", body.len())
            .body(Body::from(body))
            .unwrap();
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status().as_u16();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (status, String::from_utf8_lossy(&bytes).to_string())
    }

    async fn hook_in(&self, cwd: &str, event: &str, id: &str, extra: Value) -> (u16, String) {
        let mut v = json!({ "hook_event_name": event, "session_id": id, "cwd": cwd });
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        self.call("POST", "/api/ai/hook", HOOK, v.to_string().into_bytes()).await
    }

    async fn hook(&self, event: &str, id: &str, extra: Value) {
        let res = self.hook_in("C:/proj", event, id, extra).await;
        assert_eq!(res, (200, String::new()), "{event} deve responder 200 com corpo vazio");
    }

    /// Permissão que o Claude mostrou na tela: o aviso chega segundos depois do pedido.
    async fn ask(&self, id: &str, extra: Value) {
        self.hook("PermissionRequest", id, extra).await;
        self.hook("Notification", id, prompt_shown()).await;
    }

    async fn pending(&self, id: &str) -> usize {
        let s = self.session(id).await.expect("sessão deveria aparecer");
        s["pending_requests"].as_array().unwrap().len()
    }

    async fn session(&self, id: &str) -> Option<Value> {
        let (status, body) = self.call("GET", "/api/ai/state", APP, vec![]).await;
        assert_eq!(status, 200);
        let v: Value = serde_json::from_str(&body).unwrap();
        v["sessions"].as_array().unwrap().iter().find(|s| s["session_id"] == id).cloned()
    }

    async fn state(&self, id: &str) -> String {
        self.session(id).await.expect("sessão deveria aparecer")["state"].as_str().unwrap().into()
    }

    async fn worked(&self, id: &str) -> f64 {
        minutes(&self.session(id).await.expect("sessão deveria aparecer")["ai_elapsed_ms"])
    }

    /// Relatório de `from` a `to`, em minutos relativos a agora.
    async fn report(&self, from: i64, to: i64) -> Value {
        let at = |m: i64| {
            (chrono::Utc::now() + chrono::Duration::minutes(m))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };
        let uri = format!("/api/ai/report?from={}&to={}", at(from), at(to));
        let (status, body) = self.call("GET", &uri, APP, vec![]).await;
        assert_eq!(status, 200);
        serde_json::from_str(&body).unwrap()
    }

    fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(&self.path).unwrap()
    }

    /// Todas as colunas de texto das tabelas ai_*: (tabela, coluna).
    fn columns(&self) -> Vec<(String, String)> {
        let db = self.db();
        let mut q = db
            .prepare(
                "SELECT m.name, c.name FROM sqlite_master m, pragma_table_info(m.name) c
                 WHERE m.type = 'table' AND m.name LIKE 'ai\\_%' ESCAPE '\\'",
            )
            .unwrap();
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.map(|r| r.unwrap()).collect()
    }

    fn pass(&self, min: i64) {
        self.shift_seconds(min * 60);
    }

    /// Moves every stored timestamp `secs` seconds into the past (negative: into the future).
    /// Lets a test control elapsed time instead of racing the wall clock on a slow runner.
    fn shift_seconds(&self, secs: i64) {
        let back = -secs;
        let db = self.db();
        for (table, col) in self.columns().into_iter().filter(|(_, c)| c.ends_with("_at")) {
            db.execute(
                &format!(
                    "UPDATE {table} SET {col} = strftime('%Y-%m-%dT%H:%M:%fZ', {col}, '{back:+} seconds')
                     WHERE {col} IS NOT NULL"
                ),
                [],
            )
            .unwrap();
        }
    }

    fn count(&self, sql: &str) -> i64 {
        self.db().query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

fn minutes(v: &Value) -> f64 {
    v.as_f64().expect("número em ms") / 60_000.0
}

thread_local! {
    /// Quando o teste começou. Cada teste roda na sua própria thread.
    static STARTED: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

#[track_caller]
fn near(got: f64, want: f64) {
    // O tempo real gasto pelo teste também conta como trabalho, e o runner do CI é lento.
    let real = STARTED.with(|s| s.get()).map_or(0.0, |s| s.elapsed().as_secs_f64() / 60.0);
    assert!(got > want - 0.2 && got < want + 0.2 + real, "esperado {want} min, veio {got:.1} min");
}

fn prompt_shown() -> Value {
    json!({ "notification_type": "permission_prompt" })
}

fn question(answered: bool) -> Value {
    let mut input = json!({ "questions": [{ "question": "?" }] });
    if answered {
        input["answers"] = json!({ "?": "a" });
    }
    json!({ "tool_name": "AskUserQuestion", "tool_input": input })
}

fn batch(calls: &[Value]) -> Value {
    json!({ "tool_calls": calls })
}

fn bash(cmd: &str) -> Value {
    json!({ "tool_name": "Bash", "tool_input": { "command": cmd } })
}

fn tool(name: &str) -> Value {
    json!({ "tool_name": name, "tool_input": { "x": 1 } })
}

// ---------- 1. Estados ----------

#[tokio::test]
async fn s01_waiting_you_shows_after_one_second() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.ask("a", bash("ls")).await;
    // Put the request a minute in the future: "less than one second ago" no matter how slow
    // the machine is, so the first check cannot race the clock.
    t.shift_seconds(-60);
    assert_eq!(t.state("a").await, "working");
    // Then 61 s back: the request is now 1 s old, which is the rule being tested.
    t.shift_seconds(61);
    assert_eq!(t.state("a").await, "waiting_you");
}

#[tokio::test]
async fn s02_other_events_do_not_hide_a_pending_request() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.ask("a", bash("ls")).await;
    t.pass(1);
    t.hook("PostToolUse", "a", tool("Read")).await;
    t.hook("Notification", "a", json!({})).await;
    assert_eq!(t.state("a").await, "waiting_you");
}

#[tokio::test]
async fn s03_waiting_for_the_user_never_becomes_no_signal() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.ask("a", bash("ls")).await;
    t.pass(40);
    assert_eq!(t.state("a").await, "waiting_you");
}

#[tokio::test]
async fn s04_silent_session_becomes_no_signal() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(31);
    assert_eq!(t.state("a").await, "no_signal");
}

#[tokio::test]
async fn s05_done_becomes_stopped_then_leaves_after_24_hours() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("Stop", "a", json!({})).await;
    assert_eq!(t.state("a").await, "done");
    t.pass(11);
    assert_eq!(t.state("a").await, "stopped");
    t.pass(25 * 60);
    assert!(t.session("a").await.is_none(), "parada há mais de 24 h não deve aparecer");
}

#[tokio::test]
async fn s06_new_prompt_reopens_the_session() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("Stop", "a", json!({})).await;
    t.hook("UserPromptSubmit", "a", json!({})).await;
    let s = t.session("a").await.unwrap();
    assert_eq!(s["state"], "working");
    assert!(s["ended_at"].is_null());
}

#[tokio::test]
async fn s07_silent_session_leaves_after_24_hours() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(25 * 60);
    assert!(t.session("a").await.is_none());
}

// ---------- 2. Tempo ----------

#[tokio::test]
async fn t01_waiting_time_is_not_work_time() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(10);
    t.ask("a", bash("ls")).await;
    t.pass(10);
    near(t.worked("a").await, 10.0);
    t.hook("PostToolUse", "a", bash("ls")).await;
    t.pass(10);
    t.hook("Stop", "a", json!({})).await;
    near(t.worked("a").await, 20.0);
    let r = t.report(-60, 1).await;
    near(minutes(&r["summary"]["ai_time_ms"]), 20.0);
    near(minutes(&r["sessions"][0]["ai_waiting_ms"]), 10.0);
}

#[tokio::test]
async fn t02_no_signal_stops_the_clock() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(180);
    assert!(t.worked("a").await <= 30.2, "3 h sem sinal não são trabalho");
    let r = t.report(-300, 1).await;
    assert!(minutes(&r["summary"]["ai_time_ms"]) <= 30.2);
}

#[tokio::test]
async fn t03_second_prompt_without_stop_does_not_count_twice() {
    let t = Api::new(); // Esc no Claude Code interrompe sem mandar Stop.
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(10);
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(10);
    t.hook("Stop", "a", json!({})).await;
    t.pass(10);
    near(t.worked("a").await, 20.0);
}

#[tokio::test]
async fn t04_session_first_seen_by_another_event_counts_time() {
    let t = Api::new();
    t.hook("PostToolUse", "a", bash("ls")).await;
    t.pass(5);
    assert_eq!(t.state("a").await, "working");
    near(t.worked("a").await, 5.0);
}

#[tokio::test]
async fn t05_report_never_counts_the_future_and_counts_running_sessions() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(10);
    let r = t.report(-60, 600).await;
    near(minutes(&r["summary"]["ai_time_ms"]), 10.0);
    assert_eq!(r["summary"]["sessions_count"], 1);
}

#[tokio::test]
async fn t06_report_includes_a_session_that_started_before_from() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(10);
    t.hook("Stop", "a", json!({})).await;
    near(minutes(&t.report(-5, 1).await["summary"]["ai_time_ms"]), 5.0);
}

#[tokio::test]
async fn t07_parallel_sessions_count_clock_time_once() {
    let t = Api::new();
    t.hook_in("C:/one", "UserPromptSubmit", "a", json!({})).await;
    t.hook_in("C:/two", "UserPromptSubmit", "b", json!({})).await;
    for _ in 0..6 {
        // Com eventos a cada 10 min: 60 min em silêncio valeriam só 30 (ver x02).
        t.pass(10);
        t.hook_in("C:/one", "PostToolUse", "a", tool("Read")).await;
        t.hook_in("C:/two", "PostToolUse", "b", tool("Read")).await;
    }
    t.hook_in("C:/one", "Stop", "a", json!({})).await;
    t.hook_in("C:/two", "Stop", "b", json!({})).await;
    let r = t.report(-90, 1).await;
    near(minutes(&r["summary"]["ai_time_ms"]), 60.0);
    assert_eq!(r["by_project"].as_array().unwrap().len(), 2);
    for p in r["by_project"].as_array().unwrap() {
        near(minutes(&p["ai_time_ms"]), 60.0);
    }
}

#[tokio::test]
async fn t08_tool_time_is_the_time_it_was_the_last_tool() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(10);
    t.hook("PostToolUse", "a", tool("Bash")).await;
    t.pass(6);
    t.hook("PostToolUse", "a", tool("Read")).await;
    t.pass(3);
    t.hook("Stop", "a", json!({})).await;
    assert_eq!(t.session("a").await.unwrap()["last_tool"], "Read");
    let r = t.report(-60, 1).await;
    for (name, want) in [("Bash", 6.0), ("Read", 3.0)] {
        let row = r["by_tool"].as_array().unwrap().iter().find(|x| x["tool_name"] == name).unwrap().clone();
        assert_eq!(row["calls"], 1);
        near(minutes(&row["ai_time_ms"]), want);
    }
}

#[tokio::test]
async fn t09_errors_stay_in_the_report_after_the_session_stops() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("StopFailure", "a", json!({})).await;
    t.pass(11);
    assert_eq!(t.state("a").await, "stopped");
    assert_eq!(t.report(-60, 1).await["summary"]["errors_count"], 1);
}

// ---------- 3 e 4. Pedidos e privacidade ----------

#[tokio::test]
async fn p01_failure_clears_only_the_matching_request() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.ask("a", bash("ls")).await;
    t.ask("a", bash("rm")).await;
    t.hook("PostToolUseFailure", "a", bash("ls")).await;
    let s = t.session("a").await.unwrap();
    assert_eq!(s["pending_requests"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn p02_no_private_text_and_no_input_hash_in_the_database() {
    let t = Api::new();
    let secret = "SEGREDO-9f3a";
    let body = json!({
        "prompt": secret, "tool_name": "Bash", "last_assistant_message": secret,
        "tool_input": { "command": secret, "error_type": secret },
        "notification_type": "permission_prompt", "message": secret,
        "tool_calls": [{ "tool_name": "Bash", "tool_input": { "command": secret }, "tool_response": secret }],
        "transcript_path": secret, "error": secret, "error_type": secret
    });
    let hash = focusbrew_tracker::ai::utils::hash_request(&body["tool_input"].to_string());
    for e in [
        "UserPromptSubmit", "PermissionRequest", "PostToolUse", "PostToolUseFailure",
        "PermissionRequest", "Notification", "PostToolBatch", "Stop", "StopFailure", "SessionEnd",
        "Interrupt",
    ] {
        t.hook(e, "a", body.clone()).await;
        for (table, col) in t.columns() {
            for text in [secret, hash.as_str()] {
                let n = t.count(&format!("SELECT count(*) FROM {table} WHERE instr(CAST({col} AS TEXT), '{text}') > 0"));
                assert_eq!(n, 0, "{table}.{col} guardou dado privado em {e}");
            }
        }
    }
}

// Comportamento medido no Claude Code 2.1.345 (verificação 5.1).

#[tokio::test]
async fn v01_call_approved_by_itself_never_shows_as_waiting() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("PermissionRequest", "a", bash("sleep 9")).await; // sem aviso: não há diálogo
    t.pass(2);
    assert_eq!(t.state("a").await, "working");
    assert_eq!(t.pending("a").await, 0);
    t.pass(40);
    assert_eq!(t.state("a").await, "working", "um comando em execução não é falta de sinal");
    t.hook("PostToolUse", "a", bash("sleep 9")).await;
    t.hook("Stop", "a", json!({})).await;
    near(minutes(&t.report(-60, 1).await["sessions"][0]["ai_waiting_ms"]), 0.0);
}

#[tokio::test]
async fn v02_denied_with_a_note_leaves_the_queue() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.ask("a", bash("rm x")).await;
    t.pass(1);
    assert_eq!(t.state("a").await, "waiting_you");
    t.hook("PostToolBatch", "a", batch(&[bash("rm x")])).await;
    assert_eq!(t.state("a").await, "working");
    assert_eq!(t.pending("a").await, 0);
}

#[tokio::test]
async fn v03_plain_deny_stops_the_session_and_the_clock() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(5);
    t.ask("a", bash("rm x")).await;
    t.pass(1);
    t.hook("Interrupt", "a", json!({})).await;
    assert_eq!(t.state("a").await, "stopped");
    assert_eq!(t.pending("a").await, 0);
    t.pass(10);
    near(t.worked("a").await, 5.0);
}

#[tokio::test]
async fn v04_question_waits_without_a_notification_and_leaves_when_answered() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("PermissionRequest", "a", question(false)).await;
    t.pass(1);
    assert_eq!(t.state("a").await, "waiting_you");
    t.hook("PostToolUse", "a", question(true)).await;
    assert_eq!(t.state("a").await, "working");
    assert_eq!(t.pending("a").await, 0);
}

#[tokio::test]
async fn v05_each_prompt_shown_reveals_one_request_oldest_first() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("PermissionRequest", "a", tool("Write")).await;
    t.hook("PermissionRequest", "a", bash("ls")).await;
    t.pass(1);
    t.hook("Notification", "a", prompt_shown()).await;
    let s = t.session("a").await.unwrap();
    let shown = s["pending_requests"].as_array().unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0]["tool_name"], "Write");
}

#[tokio::test]
async fn v06_notification_alone_does_not_invent_a_session() {
    let t = Api::new();
    t.hook("Notification", "a", json!({ "notification_type": "idle_prompt" })).await;
    assert!(t.session("a").await.is_none());
}

#[tokio::test]
async fn v07_database_from_before_this_change_gains_the_new_column() {
    let old = std::env::temp_dir().join(format!("focusbrew-old-{}.db", generate_uuid()));
    {
        let db = rusqlite::Connection::open(&old).unwrap();
        db.execute_batch(
            "CREATE TABLE ai_requests (request_id TEXT PRIMARY KEY, session_id TEXT NOT NULL,
             tool_name TEXT NOT NULL, created_at TIMESTAMP NOT NULL, cleaned_at TIMESTAMP);
             INSERT INTO ai_requests VALUES ('r', 's', 'Bash', '2026-01-01T00:00:00Z', NULL);",
        )
        .unwrap();
    }
    let path = old.to_string_lossy().to_string();
    for _ in 0..2 {
        let storage = Storage::new(&path).unwrap();
        let rows = storage.get_pending_ai_requests("s").unwrap();
        assert_eq!(rows.len(), 1, "o pedido antigo continua lá");
        assert!(rows[0].confirmed_at.is_none());
    }
    let _ = std::fs::remove_file(old);
}

// ---------- 5 e 6. Entrada e segurança ----------

#[tokio::test]
async fn h01_unused_fields_of_any_type_do_not_drop_the_event() {
    let t = Api::new();
    let odd = json!({ "effort": { "level": "high" }, "prompt": [1], "last_assistant_message": { "a": 1 }, "transcript_path": 7 });
    t.hook("UserPromptSubmit", "a", odd).await;
    assert_eq!(t.state("a").await, "working");
}

#[tokio::test]
async fn h02_key_is_checked_before_the_body_size() {
    let t = Api::new();
    let big = vec![b'x'; 33 * 1024 * 1024];
    assert_eq!(t.call("POST", "/api/ai/hook", "wrong", big.clone()).await.0, 401);
    assert_eq!(t.call("POST", "/api/ai/hook", HOOK, big).await.0, 413);
}

#[tokio::test]
async fn h03_each_key_opens_only_its_own_routes() {
    let t = Api::new();
    assert_eq!(t.call("GET", "/api/ai/state", HOOK, vec![]).await.0, 401);
    assert_eq!(t.call("POST", "/api/ai/hook", APP, b"{}".to_vec()).await.0, 401);
    let empty = Api::with_keys(false);
    assert_eq!(empty.call("POST", "/api/ai/hook", HOOK, b"{}".to_vec()).await.0, 401);
    assert_eq!(empty.call("GET", "/api/ai/state", APP, vec![]).await.0, 401);
}

// ---------- 7. Retenção ----------

#[tokio::test]
async fn r01_cleanup_removes_old_sessions_even_without_stop() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "ended", json!({})).await;
    t.hook("Stop", "ended", json!({})).await;
    t.hook("UserPromptSubmit", "closed-window", json!({})).await;
    t.pass(60 * 24 * 60);
    t.hook("UserPromptSubmit", "live", json!({})).await;
    Storage::new(&t.path).unwrap().cleanup_old_ai_records(30).unwrap();
    assert_eq!(t.count("SELECT count(*) FROM ai_sessions"), 1);
    assert_eq!(t.count("SELECT count(*) FROM ai_sessions WHERE session_id = 'live'"), 1);
    assert_eq!(t.count("SELECT count(*) FROM ai_events WHERE session_id <> 'live'"), 0);
}
