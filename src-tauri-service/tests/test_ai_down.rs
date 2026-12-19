//! Teste de aceite da Fase 1a (PR #48), parte 4: desfazer a mudança no banco ("down").
//! Copiar para src-tauri-service/tests/test_ai_down.rs. Usa só um banco temporário.
use focusbrew_tracker::{ai::utils::generate_uuid, storage::Storage};

const AI_TABLES: [&str; 4] = ["ai_events", "ai_requests", "ai_sessions", "ai_work_spans"];

struct TempDb(String);

impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.0));
        }
    }
}

fn ai_objects(storage: &Storage) -> Vec<String> {
    let sql = "SELECT name FROM sqlite_master
               WHERE type = 'table' AND name LIKE 'ai\\_%' ESCAPE '\\' ORDER BY name";
    let mut stmt = storage.db.prepare(sql).unwrap();
    let rows = stmt.query_map([], |row| row.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

fn count(storage: &Storage, table: &str) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    storage.db.query_row(&sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn z01_down_removes_only_ai_tables_and_reopening_recreates_them() {
    let file = format!("focusbrew-ai-test-{}.db", generate_uuid());
    let db = TempDb(std::env::temp_dir().join(file).to_string_lossy().to_string());

    let storage = Storage::new(&db.0).unwrap();
    storage
        .db
        .execute(
            "INSERT INTO activities (app_name, started_at, ended_at)
             VALUES ('Code.exe', '2026-12-01T10:00:00.000Z', '2026-12-01T10:30:00.000Z')",
            [],
        )
        .unwrap();
    storage.set_config("retention_days", "45").unwrap();
    storage.upsert_ai_session("s1", "C:/projeto", "working").unwrap();
    storage.create_ai_work_span("w1", "s1").unwrap();
    storage.create_ai_request("r1", "s1", "Bash").unwrap();
    storage.create_ai_event("e1", "s1", "UserPromptSubmit", None, None).unwrap();

    storage.drop_ai_tables().unwrap();
    assert!(ai_objects(&storage).is_empty(), "sobrou: {:?}", ai_objects(&storage));
    assert_eq!(count(&storage, "activities"), 1, "apagou as atividades");
    assert_eq!(storage.get_config("retention_days").unwrap(), "45", "apagou a configuração");
    // Rodar de novo não pode dar erro.
    storage.drop_ai_tables().unwrap();
    drop(storage);

    let storage = Storage::new(&db.0).unwrap();
    assert_eq!(ai_objects(&storage), AI_TABLES, "reabrir não recriou as tabelas");
    for table in AI_TABLES {
        assert_eq!(count(&storage, table), 0, "{table} não voltou vazia");
    }
    assert_eq!(count(&storage, "activities"), 1);
    assert_eq!(storage.get_config("retention_days").unwrap(), "45");
}
