//! Testes de aceite da Fase 1a (PR #48), parte 2. Copiar para src-tauri-service/tests/test_ai_routes_2.rs.
//! Usam um banco temporário e um cofre em memória: nunca o banco nem o cofre reais.
//! `pass(n)` simula n minutos: empurra para trás todas as colunas `*_at` das tabelas `ai_*`.
//! Por isso, os horários precisam ficar nessas colunas.
#![allow(unused)]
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
use std::{sync::Arc, time::Duration};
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

    /// Permissão que o Claude mostrou na tela: o aviso chega segundos depois do pedido.
    async fn ask(&self, id: &str, extra: Value) {
        self.hook("PermissionRequest", id, extra).await;
        self.hook("Notification", id, json!({ "notification_type": "permission_prompt" })).await;
    }

    async fn hook(&self, event: &str, id: &str, extra: Value) {
        let res = self.hook_in("C:/proj", event, id, extra).await;
        assert_eq!(res, (200, String::new()), "{event} deve responder 200 com corpo vazio");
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
        let db = self.db();
        for (table, col) in self.columns().into_iter().filter(|(_, c)| c.ends_with("_at")) {
            db.execute(
                &format!(
                    "UPDATE {table} SET {col} = strftime('%Y-%m-%dT%H:%M:%fZ', {col}, '-{min} minutes')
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

fn bash(cmd: &str) -> Value {
    json!({ "tool_name": "Bash", "tool_input": { "command": cmd } })
}

fn tool(name: &str) -> Value {
    json!({ "tool_name": name, "tool_input": { "x": 1 } })
}

#[tokio::test]
async fn x01_active_session_longer_than_30_minutes_counts_in_full() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    for _ in 0..6 {
        t.pass(10);
        t.hook("PostToolUse", "a", tool("Read")).await;
    }
    assert_eq!(t.state("a").await, "working");
    near(t.worked("a").await, 60.0);
    near(minutes(&t.report(-90, 1).await["summary"]["ai_time_ms"]), 60.0);
}

#[tokio::test]
async fn x02_silent_hours_do_not_count_when_the_session_closes_later() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(180);
    t.hook("Stop", "a", json!({})).await;
    assert!(t.worked("a").await <= 30.2, "veio {:.1} min", t.worked("a").await);
}

#[tokio::test]
async fn x03_waiting_stays_out_of_the_total_with_two_prompts() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(10);
    t.hook("Stop", "a", json!({})).await;
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(5);
    t.ask("a", bash("ls")).await;
    t.pass(20);
    t.hook("PostToolUse", "a", bash("ls")).await;
    t.pass(5);
    t.hook("Stop", "a", json!({})).await;
    near(minutes(&t.report(-90, 1).await["summary"]["ai_time_ms"]), 20.0);
}

#[tokio::test]
async fn x04_two_requests_at_once_count_the_wait_once() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(15);
    t.ask("a", bash("ls")).await;
    t.ask("a", bash("rm")).await;
    t.pass(10);
    t.hook("PostToolUse", "a", bash("ls")).await;
    t.hook("PostToolUse", "a", bash("rm")).await;
    t.hook("Stop", "a", json!({})).await;
    near(t.worked("a").await, 15.0);
    near(minutes(&t.report(-60, 1).await["sessions"][0]["ai_waiting_ms"]), 10.0);
}

#[tokio::test]
async fn x05_waiting_outside_the_period_is_not_subtracted() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.ask("a", bash("ls")).await;
    t.pass(20);
    t.hook("PostToolUse", "a", bash("ls")).await;
    t.pass(10);
    t.hook("Stop", "a", json!({})).await;
    let r = t.report(-5, 1).await;
    near(minutes(&r["summary"]["ai_time_ms"]), 5.0);
    near(minutes(&r["sessions"][0]["ai_waiting_ms"]), 0.0);
}

#[tokio::test]
async fn x06_error_stays_in_the_report_after_session_end() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("StopFailure", "a", json!({})).await;
    t.hook("SessionEnd", "a", json!({})).await;
    assert_eq!(t.report(-60, 1).await["summary"]["errors_count"], 1);
}

#[tokio::test]
async fn x07_tool_time_is_cut_by_the_period() {
    let t = Api::new();
    t.hook("PostToolUse", "a", tool("Read")).await;
    t.pass(25);
    t.hook("Stop", "a", json!({})).await;
    let r = t.report(-30, -15).await;
    near(minutes(&r["by_tool"][0]["ai_time_ms"]), 10.0);
}

#[tokio::test]
async fn x08_no_unused_columns_in_the_schema() {
    let t = Api::new();
    for (table, col) in t.columns() {
        assert!(!["input_hash", "ai_elapsed_ms", "ai_waiting_ms"].contains(&col.as_str()), "{table}.{col}");
    }
}

#[tokio::test]
async fn x09_wrong_key_with_a_3_mb_body_is_401() {
    let t = Api::new();
    assert_eq!(t.call("POST", "/api/ai/hook", "wrong", vec![b'x'; 3_000_000]).await.0, 401);
}
