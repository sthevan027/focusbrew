//! Testes de aceite da Fase 1a (PR #48), parte 3. Copiar para src-tauri-service/tests/test_ai_routes_3.rs.
//! Usam um banco temporário e um cofre em memória: nunca o banco nem o cofre reais.
//! `pass(n)` simula n minutos: empurra para trás todas as colunas `*_at` das tabelas `ai_*`.
//! Por isso, os horários precisam ficar nessas colunas.
#![allow(unused)]
use axum::{body::Body, http::Request};
use focusbrew_tracker::{
    ai::{
        auth::AuthKeys,
        keystore::{InMemoryKeyStore, KeyStore},
        service::AiService,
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
    hashes: Arc<tokio::sync::Mutex<std::collections::HashMap<String, String>>>,
    agents: focusbrew_tracker::ai::service::RequestAgents,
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
        let hashes = state.input_hashes.clone();
        let agents = state.request_agents.clone();
        Api { router: build_router(state), path, hashes, agents }
    }

    /// O serviço reiniciou: mesmo banco, memória vazia.
    fn restart(&mut self) {
        let store = InMemoryKeyStore::new();
        store.set_key("ai-hook-key", HOOK).unwrap();
        store.set_key("ai-app-key", APP).unwrap();
        let mut state = AppState::new(Storage::new(&self.path).unwrap(), Config::default());
        state.auth_keys = AuthKeys::new(Arc::new(store));
        self.hashes = state.input_hashes.clone();
        self.agents = state.request_agents.clone();
        self.router = build_router(state);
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
async fn y01_idle_time_between_stop_and_the_next_prompt_is_not_work() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(10);
    t.hook("Stop", "a", json!({})).await;
    t.pass(20);
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(5);
    t.hook("Stop", "a", json!({})).await;
    t.pass(15);
    near(t.worked("a").await, 15.0);
    near(minutes(&t.report(-90, 1).await["summary"]["ai_time_ms"]), 15.0);
}

#[tokio::test]
async fn y02_wait_longer_than_30_minutes_does_not_eat_real_work() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(10);
    t.ask("a", bash("ls")).await;
    t.pass(40);
    t.hook("PostToolUse", "a", bash("ls")).await;
    t.pass(5);
    t.hook("Stop", "a", json!({})).await;
    near(t.worked("a").await, 15.0);
    near(minutes(&t.report(-90, 1).await["summary"]["ai_time_ms"]), 15.0);
}

#[tokio::test]
async fn y03_tool_time_leaves_out_waiting_and_idle_time() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("PostToolUse", "a", tool("Read")).await;
    t.pass(5);
    t.ask("a", bash("ls")).await;
    t.pass(10);
    t.hook("PostToolUse", "a", bash("ls")).await;
    t.pass(5);
    t.hook("Stop", "a", json!({})).await;
    t.pass(20);
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("Stop", "a", json!({})).await;
    let r = t.report(-90, 1).await;
    for name in ["Read", "Bash"] {
        let rows = r["by_tool"].as_array().unwrap();
        let row = rows.iter().find(|x| x["tool_name"] == name).expect(name);
        near(minutes(&row["ai_time_ms"]), 5.0);
    }
}

#[tokio::test]
async fn y04_right_key_keeps_a_32_mb_limit() {
    let t = Api::new();
    // Até o limite, o conteúdo é lido: lixo é recusado por não ser JSON.
    assert_eq!(t.call("POST", "/api/ai/hook", HOOK, vec![b'x'; 3_000_000]).await.0, 400);
    assert_eq!(t.call("POST", "/api/ai/hook", HOOK, vec![b'x'; 33 * 1024 * 1024]).await.0, 413);
}

#[tokio::test]
async fn y05_command_hash_leaves_memory_when_the_request_is_cleared() {
    let t = Api::new();
    for (end, extra) in [
        ("PostToolUse", bash("ls")),
        ("Stop", json!({})),
        ("UserPromptSubmit", json!({})),
        ("SessionEnd", json!({})),
    ] {
        t.hook("UserPromptSubmit", "a", json!({})).await;
        t.hook("PermissionRequest", "a", bash("ls")).await;
        assert_eq!(t.hashes.lock().await.len(), 1);
        t.hook(end, "a", extra).await;
        assert_eq!(t.hashes.lock().await.len(), 0, "sobrou hash depois de {end}");
    }
}

/// Cartões do OpenBot que esperam a pessoa (acréscimo da Fase 1b).
fn openbot_call(name: &str) -> Value {
    json!({ "tool_name": "mcp__openbot__tool_call",
            "tool_input": { "name": name, "arguments": { "title": "SEGREDO-123" } } })
}

async fn pending(t: &Api, id: &str) -> Vec<(String, bool)> {
    let s = t.session(id).await.expect("sessão deveria aparecer");
    s["pending_requests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["tool_name"].as_str().unwrap().into(), r["question"].as_bool().unwrap()))
        .collect()
}

#[tokio::test]
async fn y06_openbot_cards_need_the_person_at_once() {
    let t = Api::new();
    let cards = [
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
    for (i, card) in cards.iter().enumerate() {
        let id = format!("direct-{i}");
        t.hook("PermissionRequest", &id, tool(card)).await;
        assert_eq!(pending(&t, &id).await, [(card.to_string(), true)]);
    }
    for (i, name) in ["openbot.ask_ui", "mcp__openbot__request_api_key", "openbot_browser.request_takeover"]
        .iter()
        .enumerate()
    {
        let id = format!("indirect-{i}");
        t.hook("PermissionRequest", &id, openbot_call(name)).await;
        let found = pending(&t, &id).await;
        assert_eq!(found.len(), 1, "{name}");
        assert!(found[0].1 && cards.contains(&found[0].0.as_str()), "{name}: {found:?}");
    }
}

#[tokio::test]
async fn y07_ordinary_openbot_tools_do_not_ask_for_the_person() {
    let t = Api::new();
    for (i, extra) in [
        tool("mcp__openbot__start_task"),
        tool("mcp__openbot__send_message"),
        openbot_call("openbot.start_task"),
        openbot_call("openbot.ask_ui_history"),
        openbot_call("other.ask_ui"),
        tool("mcp__openbot__tool_call"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("s{i}");
        t.hook("PermissionRequest", &id, extra).await;
        assert!(pending(&t, &id).await.is_empty(), "caso {i}");
    }
}

#[tokio::test]
async fn y08_an_answered_card_leaves_and_another_tool_call_does_not_close_it() {
    let t = Api::new();
    let card = openbot_call("openbot.ask_ui");

    t.hook("PermissionRequest", "a", card.clone()).await;
    t.hook("PostToolUse", "a", openbot_call("openbot.start_task")).await;
    t.hook("PostToolBatch", "a", json!({ "tool_calls": [openbot_call("openbot.send_message")] })).await;
    assert_eq!(pending(&t, "a").await.len(), 1);
    t.hook("PostToolUse", "a", card.clone()).await;
    assert!(pending(&t, "a").await.is_empty());

    t.hook("PermissionRequest", "b", card.clone()).await;
    t.hook("PostToolBatch", "b", json!({ "tool_calls": [card.clone()] })).await;
    assert!(pending(&t, "b").await.is_empty());

    t.hook("PermissionRequest", "c", tool("mcp__openbot__request_api_key")).await;
    t.hook("PostToolUseFailure", "c", tool("mcp__openbot__request_api_key")).await;
    assert!(pending(&t, "c").await.is_empty());
}

#[tokio::test]
async fn y09_nothing_from_a_card_input_is_kept() {
    let t = Api::new();
    t.hook("PermissionRequest", "a", openbot_call("openbot.ask_ui")).await;
    assert!(t.hashes.lock().await.is_empty());
    t.hook("PostToolUse", "a", openbot_call("openbot.ask_ui")).await;
    for (table, col) in t.columns() {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE CAST({col} AS TEXT) LIKE '%SEGREDO%'");
        assert_eq!(t.count(&sql), 0, "{table}.{col}");
    }
}

/// Bash longo liberado sozinho + Write com diálogo aberto: o aviso não diz de qual é.
#[tokio::test]
async fn y10_the_alert_stays_while_the_dialog_is_open() {
    let t = Api::new();
    let write = json!({ "tool_name": "Write", "tool_input": { "file_path": "a.txt" } });
    t.hook("PermissionRequest", "a", bash("sleep 60")).await;
    t.ask("a", write.clone()).await;
    t.hook("PostToolUse", "a", bash("sleep 60")).await;
    assert_eq!(pending(&t, "a").await, [("Write".to_string(), false)]);
    t.pass(1);
    assert_eq!(t.state("a").await, "waiting_you");
    t.hook("PostToolUse", "a", write.clone()).await;
    assert!(pending(&t, "a").await.is_empty());

    // Uma chamada feita depois do aviso não herda o lugar.
    t.ask("b", write.clone()).await;
    t.pass(1);
    t.hook("PermissionRequest", "b", bash("sleep 60")).await;
    t.hook("PostToolUse", "b", write).await;
    assert!(pending(&t, "b").await.is_empty());
}

#[tokio::test]
async fn y11_a_large_output_still_clears_the_request() {
    let t = Api::new();
    let mut done = bash("type big.log");
    done["tool_response"] = json!({ "stdout": "x".repeat(3_000_000) });
    t.ask("a", bash("type big.log")).await;
    t.hook("PostToolUse", "a", done.clone()).await;
    assert!(pending(&t, "a").await.is_empty());

    t.ask("b", bash("type big.log")).await;
    t.hook("PostToolBatch", "b", json!({ "tool_calls": [done.clone(), done] })).await;
    assert!(pending(&t, "b").await.is_empty());
}

#[tokio::test]
async fn y12_accepting_after_a_restart_clears_the_request() {
    let mut t = Api::new();
    let write = |f: &str| json!({ "tool_name": "Write", "tool_input": { "file_path": f } });
    t.ask("a", write("old.txt")).await;
    t.restart();
    // Um pedido novo é achado pelo conteúdo, e não leva o antigo junto.
    t.ask("a", write("new.txt")).await;
    t.hook("PostToolUse", "a", write("new.txt")).await;
    t.hook("PostToolBatch", "a", json!({ "tool_calls": [write("new.txt")] })).await;
    assert_eq!(pending(&t, "a").await.len(), 1);
    // Outra ferramenta não fecha o antigo; a mesma, sim.
    t.hook("PostToolUse", "a", bash("ls")).await;
    assert_eq!(pending(&t, "a").await.len(), 1);
    t.hook("PostToolUse", "a", write("old.txt")).await;
    assert!(pending(&t, "a").await.is_empty());

    t.ask("b", write("old.txt")).await;
    t.restart();
    t.hook("PostToolUseFailure", "b", write("old.txt")).await;
    assert!(pending(&t, "b").await.is_empty());
}

#[tokio::test]
async fn y13_a_bad_batch_item_does_not_drop_the_others() {
    let t = Api::new();
    t.ask("a", bash("ls")).await;
    let calls = json!([{ "tool_input": { "command": "x" } }, "lixo", null, { "tool_name": 7 }, bash("ls")]);
    t.hook("PostToolBatch", "a", json!({ "tool_calls": calls })).await;
    assert!(pending(&t, "a").await.is_empty());
}

/// Subagentes (sessão real do Claude Code 2.1.345): só os eventos deles trazem `agent_id`,
/// e o `Stop` do principal lista em `background_tasks` os que continuam vivos.
fn sub(agent: &str, mut extra: Value) -> Value {
    extra["agent_id"] = json!(agent);
    extra
}

fn alive(agents: &[&str]) -> Value {
    let tasks: Vec<Value> = agents
        .iter()
        .map(|id| json!({ "id": id, "type": "subagent", "status": "running", "description": "SEGREDO-BG" }))
        .collect();
    json!({ "background_tasks": tasks })
}

fn write(file: &str) -> Value {
    json!({ "tool_name": "Write", "tool_input": { "file_path": file } })
}

fn batch(call: Value) -> Value {
    json!({ "tool_calls": [call] })
}

#[tokio::test]
async fn s01_stop_of_the_main_agent_keeps_the_dialog_of_a_subagent() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.ask("a", sub("s1", write("s1.txt"))).await;
    t.hook("Stop", "a", alive(&["s1"])).await;
    t.pass(1);
    assert_eq!(pending(&t, "a").await, [("Write".to_string(), false)]);
    assert_eq!(t.state("a").await, "waiting_you");

    // Respondido: sai, e o turno automático do aviso de tarefa leva a sessão a "done".
    t.hook("PostToolUse", "a", sub("s1", write("s1.txt"))).await;
    assert!(pending(&t, "a").await.is_empty());
    t.hook("PostToolBatch", "a", sub("s1", batch(write("s1.txt")))).await;
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("Stop", "a", alive(&[])).await;
    assert_eq!(t.state("a").await, "done");
}

#[tokio::test]
async fn s02_the_next_dialog_survives_the_automatic_prompt() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("Stop", "a", alive(&["s1", "s2"])).await;
    t.ask("a", sub("s1", write("s1.txt"))).await;
    t.ask("a", sub("s2", write("s2.txt"))).await;
    t.pass(1);
    assert_eq!(t.state("a").await, "waiting_you");

    // O primeiro termina: o Claude abre um turno sozinho com o diálogo do segundo na tela.
    t.hook("PostToolUse", "a", sub("s1", write("s1.txt"))).await;
    t.hook("PostToolBatch", "a", sub("s1", batch(write("s1.txt")))).await;
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("Stop", "a", alive(&["s2"])).await;
    assert_eq!(pending(&t, "a").await.len(), 1);
    assert_eq!(t.state("a").await, "waiting_you");

    // Negado no diálogo: só chega o lote.
    t.hook("PostToolBatch", "a", sub("s2", batch(write("s2.txt")))).await;
    assert!(pending(&t, "a").await.is_empty());
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("Stop", "a", alive(&[])).await;
    assert_eq!(t.state("a").await, "done");
}

#[tokio::test]
async fn s03_a_subagent_that_dies_without_answering_does_not_stay() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("Stop", "a", alive(&["s1"])).await;
    t.ask("a", sub("s1", write("s1.txt"))).await;
    t.pass(1);
    assert_eq!(t.state("a").await, "waiting_you");

    // Parado pela pessoa: nem SubagentStop nem lote, só o turno automático.
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("Stop", "a", alive(&[])).await;
    assert!(pending(&t, "a").await.is_empty());
    assert_eq!(t.state("a").await, "done");
}

#[tokio::test]
async fn s04_end_of_session_and_interrupt_close_every_request() {
    let t = Api::new();
    for end in ["SessionEnd", "Interrupt"] {
        t.ask(end, sub("s1", write("s1.txt"))).await;
        t.ask(end, bash("ls")).await;
        t.hook(end, end, json!({})).await;
        assert!(pending(&t, end).await.is_empty(), "{end}");
    }

    // Erro da API no principal: os pedidos dele saem, o do subagente fica.
    t.ask("f", sub("s1", write("s1.txt"))).await;
    t.ask("f", bash("ls")).await;
    t.hook("StopFailure", "f", json!({})).await;
    t.pass(1);
    assert_eq!(pending(&t, "f").await, [("Write".to_string(), false)]);
    assert_eq!(t.state("f").await, "waiting_you");
    // Um formato inesperado da lista não derruba o evento: vale como lista ausente.
    t.hook("Stop", "f", json!({ "background_tasks": "x" })).await;
    assert_eq!(pending(&t, "f").await.len(), 1);
    t.hook("Stop", "f", alive(&[])).await;
    assert!(pending(&t, "f").await.is_empty());
}

#[tokio::test]
async fn s05_each_agent_only_answers_its_own_request() {
    let t = Api::new();
    // A mesma chamada no principal, liberada sozinha, não leva o diálogo do subagente.
    t.ask("a", sub("s1", bash("ls"))).await;
    t.hook("PostToolUse", "a", bash("ls")).await;
    t.hook("PostToolBatch", "a", batch(bash("ls"))).await;
    t.hook("PostToolUse", "a", sub("s2", bash("ls"))).await;
    assert_eq!(pending(&t, "a").await.len(), 1);
    t.hook("PostToolUse", "a", sub("s1", bash("ls"))).await;
    assert!(pending(&t, "a").await.is_empty());

    // E o subagente não leva o do principal, nem pergunta nem permissão.
    let question = tool("AskUserQuestion");
    t.hook("PermissionRequest", "b", question.clone()).await;
    t.hook("PostToolUse", "b", sub("s1", question)).await;
    assert_eq!(pending(&t, "b").await.len(), 1);
    t.ask("c", bash("ls")).await;
    t.hook("PostToolUse", "c", sub("s1", bash("ls"))).await;
    assert_eq!(pending(&t, "c").await.len(), 1);
}

#[tokio::test]
async fn s06_after_a_restart_a_subagent_still_closes_its_request() {
    let mut t = Api::new();
    t.ask("a", sub("s1", write("s1.txt"))).await;
    t.ask("b", sub("s1", tool("mcp__openbot__ask_ui"))).await;
    t.restart();
    t.hook("PostToolUse", "a", sub("s1", write("s1.txt"))).await;
    t.hook("PostToolUse", "b", sub("s1", tool("mcp__openbot__ask_ui"))).await;
    assert!(pending(&t, "a").await.is_empty());
    assert!(pending(&t, "b").await.is_empty());
}

#[tokio::test]
async fn s07_nothing_from_the_background_task_list_is_kept() {
    let t = Api::new();
    t.ask("a", sub("s1", write("s1.txt"))).await;
    t.hook("Stop", "a", alive(&["s1"])).await;
    for (table, col) in t.columns() {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE CAST({col} AS TEXT) LIKE '%SEGREDO%'");
        assert_eq!(t.count(&sql), 0, "{table}.{col}");
    }
}

#[tokio::test]
async fn s08_who_asked_leaves_memory_with_the_request() {
    let t = Api::new();
    let ends = [
        ("PostToolUse", sub("s1", bash("ls"))),
        ("PostToolBatch", sub("s1", batch(bash("ls")))),
        ("Stop", alive(&[])),
        ("SessionEnd", json!({})),
    ];
    for (end, extra) in ends {
        t.hook("PermissionRequest", "a", sub("s1", bash("ls"))).await;
        assert_eq!(t.agents.lock().await.len(), 1);
        t.hook(end, "a", extra).await;
        assert!(t.agents.lock().await.is_empty(), "sobrou depois de {end}");
        assert!(t.hashes.lock().await.is_empty(), "sobrou hash depois de {end}");
    }
}

/// Acabamento: sessão morta, aviso que sumia e formatos inesperados.
const NOTIFY: &str = "permission_prompt";

impl Api {
    async fn notify(&self, id: &str) {
        self.hook("Notification", id, json!({ "notification_type": NOTIFY })).await;
    }
}

async fn names(t: &Api, id: &str) -> Vec<String> {
    pending(t, id).await.into_iter().map(|(name, _)| name).collect()
}

#[tokio::test]
async fn z01_a_dead_session_leaves_after_24_hours_even_with_a_request_open() {
    let t = Api::new();
    t.ask("permission", bash("ls")).await;
    t.hook("PermissionRequest", "question", tool("AskUserQuestion")).await;
    t.hook("PermissionRequest", "hidden", bash("ls")).await;
    t.hook("UserPromptSubmit", "old", json!({})).await;
    t.ask("waiting", bash("ls")).await;
    t.pass(23 * 60);
    assert_eq!(t.state("waiting").await, "waiting_you");
    t.pass(2 * 60);
    // Um pedido recente numa sessão antiga continua aparecendo.
    t.ask("old", bash("ls")).await;
    for id in ["permission", "question", "hidden", "waiting"] {
        assert!(t.session(id).await.is_none(), "{id} não deveria aparecer");
    }
    assert_eq!(names(&t, "old").await, ["Bash"]);
}

#[tokio::test]
async fn z02_retention_also_forgets_what_was_in_memory() {
    let t = Api::new();
    t.hook("PermissionRequest", "a", bash("ls")).await;
    t.hook("PermissionRequest", "b", sub("s1", write("s1.txt"))).await;
    t.hook("PermissionRequest", "b", tool("AskUserQuestion")).await;
    t.pass(31 * 24 * 60);
    t.hook("PermissionRequest", "c", bash("ls")).await;

    let storage = Arc::new(tokio::sync::Mutex::new(Storage::new(&t.path).unwrap()));
    AiService::new(storage, t.hashes.clone())
        .with_request_agents(t.agents.clone())
        .apply_retention(30)
        .await
        .unwrap();

    assert_eq!(t.count("SELECT COUNT(*) FROM ai_requests"), 1);
    assert_eq!(t.hashes.lock().await.len(), 1);
    assert_eq!(t.agents.lock().await.len(), 1);
}

#[tokio::test]
async fn z03_the_alert_moves_on_when_the_subagent_holding_it_dies() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("Stop", "a", alive(&["s1", "s2"])).await;
    // O comando de s1 foi liberado sozinho; o diálogo na tela é o de s2.
    t.hook("PermissionRequest", "a", sub("s1", bash("sleep 600"))).await;
    t.hook("PermissionRequest", "a", sub("s2", write("s2.txt"))).await;
    t.notify("a").await;
    t.hook("Stop", "a", alive(&["s2"])).await;
    t.pass(1);
    assert_eq!(names(&t, "a").await, ["Write"]);
    assert_eq!(t.state("a").await, "waiting_you");
}

#[tokio::test]
async fn z04_a_new_prompt_passes_the_alert_to_a_live_subagent() {
    let t = Api::new();
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.hook("PermissionRequest", "a", bash("sleep 600")).await;
    t.hook("PermissionRequest", "a", sub("s1", write("s1.txt"))).await;
    t.notify("a").await;
    t.hook("UserPromptSubmit", "a", json!({})).await;
    t.pass(1);
    assert_eq!(names(&t, "a").await, ["Write"]);
    assert_eq!(t.state("a").await, "waiting_you");

    // Um pedido que só existiu depois do aviso não herda nada.
    t.hook("PermissionRequest", "b", bash("ls")).await;
    t.notify("b").await;
    t.pass(1);
    t.hook("PermissionRequest", "b", sub("s1", write("s1.txt"))).await;
    t.hook("UserPromptSubmit", "b", json!({})).await;
    assert!(names(&t, "b").await.is_empty());
}

#[tokio::test]
async fn z05_a_permission_behind_a_question_is_shown() {
    let t = Api::new();
    let question = tool("AskUserQuestion");

    // Pergunta aberta e avisada; depois o diálogo do subagente manda o aviso dele.
    t.ask("a", question.clone()).await;
    t.ask("a", sub("s1", write("s1.txt"))).await;
    assert_eq!(names(&t, "a").await, ["AskUserQuestion", "Write"]);
    t.hook("PostToolUse", "a", question.clone()).await;
    assert_eq!(names(&t, "a").await, ["Write"]);

    // O pedido do subagente veio antes da pergunta, e os dois avisos depois dela.
    t.hook("PermissionRequest", "b", sub("s1", write("s1.txt"))).await;
    t.hook("PermissionRequest", "b", question.clone()).await;
    t.notify("b").await;
    t.notify("b").await;
    t.hook("PostToolUse", "b", question.clone()).await;
    assert_eq!(names(&t, "b").await, ["Write"]);

    // Um aviso por pergunta aberta não mostra comando liberado sozinho.
    t.hook("PermissionRequest", "c", question.clone()).await;
    t.hook("PermissionRequest", "c", sub("s1", tool("ExitPlanMode"))).await;
    t.hook("PermissionRequest", "c", bash("ls")).await;
    t.notify("c").await;
    t.notify("c").await;
    assert_eq!(names(&t, "c").await, ["AskUserQuestion", "ExitPlanMode"]);
}

#[tokio::test]
async fn z06_a_task_list_without_readable_ids_is_unknown() {
    let t = Api::new();
    t.ask("a", sub("s1", write("s1.txt"))).await;
    for list in [
        json!([{ "type": "shell" }]),
        json!([null, 7]),
        json!([{ "id": 7 }]),
        json!([{ "id": "s2" }, { "type": "shell" }]),
    ] {
        t.hook("Stop", "a", json!({ "background_tasks": list })).await;
        assert_eq!(names(&t, "a").await, ["Write"], "{list}");
    }
    t.hook("Stop", "a", json!({ "background_tasks": [] })).await;
    assert!(names(&t, "a").await.is_empty());
}

#[tokio::test]
async fn z07_an_agent_id_that_is_not_text_does_not_drop_the_event() {
    let t = Api::new();
    let numbered = |mut extra: Value| {
        extra["agent_id"] = json!(7);
        extra
    };
    t.ask("a", numbered(write("s.txt"))).await;
    // Continua sendo de um subagente: o principal não o responde.
    t.hook("PostToolUse", "a", write("s.txt")).await;
    assert_eq!(names(&t, "a").await, ["Write"]);
    t.hook("PostToolUse", "a", numbered(write("s.txt"))).await;
    assert!(names(&t, "a").await.is_empty());
}

#[tokio::test]
async fn z08_tool_calls_that_is_not_a_list_does_not_drop_the_event() {
    let t = Api::new();
    for (i, calls) in [json!("x"), json!({ "tool_name": "Bash" }), json!(3)].into_iter().enumerate() {
        let id = format!("s{i}");
        t.hook("PostToolBatch", &id, json!({ "tool_calls": calls })).await;
        assert_eq!(t.state(&id).await, "working");
    }
}

#[tokio::test]
async fn z09_a_passed_on_alert_never_reaches_newer_commands() {
    let t = Api::new();
    // (sessão, quem pediu o Write, como o Write fecha, subagentes vivos quando o Bash acaba)
    let paths = [
        ("resposta", None, "PostToolUse", write("s.txt")),
        ("prompt", None, "UserPromptSubmit", json!({})),
        ("stop", None, "Stop", alive(&["s1", "s2"])),
        ("morto", Some("s0"), "Stop", alive(&["s1", "s2"])),
    ];
    for (id, agent, event, extra) in paths {
        let first = match agent {
            Some(agent) => sub(agent, write("s.txt")),
            None => write("s.txt"),
        };
        t.hook("PermissionRequest", id, first).await;
        t.hook("PermissionRequest", id, sub("s1", bash("sleep 600"))).await;
        t.notify(id).await;
        t.pass(1);
        // Nasce depois do diálogo.
        t.hook("PermissionRequest", id, sub("s2", tool("Read"))).await;
        t.hook(event, id, extra).await;
        assert_eq!(names(&t, id).await, ["Bash"], "{id}");
        // O Bash que herdou o aviso acaba, respondido ou com o subagente morto.
        if agent.is_some() {
            t.hook("Stop", id, alive(&["s2"])).await;
        } else {
            t.hook("PostToolUse", id, sub("s1", bash("sleep 600"))).await;
        }
        assert!(names(&t, id).await.is_empty(), "{id}");
    }
}

#[tokio::test]
async fn z10_two_alerts_closed_together_pass_on_to_two_commands() {
    let t = Api::new();
    t.hook("PermissionRequest", "a", write("s.txt")).await;
    t.hook("PermissionRequest", "a", bash("ls")).await;
    t.hook("PermissionRequest", "a", sub("s1", tool("Read"))).await;
    t.hook("PermissionRequest", "a", sub("s2", tool("Grep"))).await;
    t.notify("a").await;
    t.notify("a").await;
    t.pass(1);
    t.hook("PermissionRequest", "a", sub("s3", tool("Glob"))).await;
    assert_eq!(names(&t, "a").await, ["Write", "Bash"]);
    t.hook("UserPromptSubmit", "a", json!({})).await;
    assert_eq!(names(&t, "a").await, ["Read", "Grep"]);
}

#[tokio::test]
async fn z11_a_newer_dialog_with_its_own_alert_is_not_lost() {
    let t = Api::new();
    // O aviso do diálogo novo cai num comando mais antigo e segue com ele até chegar.
    t.hook("PermissionRequest", "a", write("s.txt")).await;
    t.hook("PermissionRequest", "a", sub("s1", bash("sleep 600"))).await;
    t.notify("a").await;
    t.pass(1);
    t.hook("PermissionRequest", "a", sub("s2", tool("Edit"))).await;
    t.notify("a").await;
    t.hook("PostToolUse", "a", write("s.txt")).await;
    t.hook("PostToolUse", "a", sub("s1", bash("sleep 600"))).await;
    assert_eq!(names(&t, "a").await, ["Edit"]);

    // Dois avisos de horas diferentes fecham juntos: o mais antigo escolhe primeiro,
    // para o mais novo alcançar o diálogo que nasceu entre os dois.
    t.hook("PermissionRequest", "b", write("s.txt")).await;
    t.hook("PermissionRequest", "b", sub("s1", bash("sleep 600"))).await;
    t.hook("PermissionRequest", "b", sub("s2", tool("Read"))).await;
    t.hook("PermissionRequest", "b", sub("s3", tool("Grep"))).await;
    t.notify("b").await;
    t.pass(1);
    t.hook("PermissionRequest", "b", sub("s4", tool("Edit"))).await;
    t.notify("b").await;
    t.hook("PostToolUse", "b", write("s.txt")).await;
    assert_eq!(names(&t, "b").await, ["Bash", "Read"]);
    t.hook("Stop", "b", alive(&["s3", "s4"])).await;
    assert_eq!(names(&t, "b").await, ["Grep", "Edit"]);
}
