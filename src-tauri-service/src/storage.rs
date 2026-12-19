use crate::models::ActivityRecord;
use crate::ai::models::{AiSession, AiRequest, AiEvent, AiWorkSpan};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection};

/// Seconds one activity row contributes inside `[?1, ?2)`; both bound as fixed-width timestamps.
const OVERLAP_SECS: &str = "(MIN(julianday(COALESCE(ended_at, ?2)), julianday(?2)) - MAX(julianday(started_at), julianday(?1))) * 86400";

pub struct Storage {
    pub db: Connection,
}

// Storage cannot be cloned due to Connection, but we can pass references via Arc<Mutex<_>>

/// Fixed-width UTC timestamps (always millis + `Z`), so SQLite's text comparisons order correctly.
pub fn fmt_ts(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}

impl Storage {
    pub fn new(db_path: &str) -> Result<Self, String> {
        let db = Connection::open(db_path).map_err(|e| format!("Failed to open database: {e}"))?;
        let storage = Storage { db };
        storage.init_schema()?;
        Ok(storage)
    }

    pub fn open_memory() -> Result<Self, String> {
        let db = Connection::open_in_memory().map_err(|e| format!("Failed to open in-memory db: {e}"))?;
        let storage = Storage { db };
        storage.init_schema()?;
        Ok(storage)
    }

    fn init_schema(&self) -> Result<(), String> {
        self.db
            .execute_batch(
                "
                CREATE TABLE IF NOT EXISTS activities (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    app_name TEXT NOT NULL,
                    started_at DATETIME NOT NULL,
                    ended_at DATETIME,
                    is_idle INTEGER DEFAULT 0,
                    continued INTEGER NOT NULL DEFAULT 0,
                    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE IF NOT EXISTS config (
                    key TEXT PRIMARY KEY,
                    value TEXT,
                    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
                );
                CREATE INDEX IF NOT EXISTS idx_activities_started ON activities(started_at);
                CREATE INDEX IF NOT EXISTS idx_activities_app ON activities(app_name);

                CREATE TABLE IF NOT EXISTS ai_sessions (
                    session_id TEXT PRIMARY KEY,
                    cwd TEXT NOT NULL,
                    state TEXT NOT NULL DEFAULT 'working',
                    started_at TIMESTAMP NOT NULL,
                    ended_at TIMESTAMP,
                    last_event_at TIMESTAMP NOT NULL,
                    created_at TIMESTAMP NOT NULL,
                    updated_at TIMESTAMP NOT NULL,
                    ai_elapsed_ms INTEGER NOT NULL DEFAULT 0,
                    ai_waiting_ms INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE IF NOT EXISTS ai_work_spans (
                    span_id TEXT PRIMARY KEY,
                    session_id TEXT NOT NULL REFERENCES ai_sessions(session_id),
                    start_at TIMESTAMP NOT NULL,
                    end_at TIMESTAMP,
                    created_at TIMESTAMP NOT NULL,
                    FOREIGN KEY (session_id) REFERENCES ai_sessions(session_id) ON DELETE CASCADE
                );
                CREATE TABLE IF NOT EXISTS ai_requests (
                    request_id TEXT PRIMARY KEY,
                    session_id TEXT NOT NULL REFERENCES ai_sessions(session_id),
                    tool_name TEXT NOT NULL,
                    input_hash TEXT,
                    created_at TIMESTAMP NOT NULL,
                    cleaned_at TIMESTAMP,
                    FOREIGN KEY (session_id) REFERENCES ai_sessions(session_id) ON DELETE CASCADE
                );
                CREATE TABLE IF NOT EXISTS ai_events (
                    event_id TEXT PRIMARY KEY,
                    session_id TEXT NOT NULL REFERENCES ai_sessions(session_id),
                    hook_event_name TEXT NOT NULL,
                    tool_name TEXT,
                    error_type TEXT,
                    created_at TIMESTAMP NOT NULL,
                    FOREIGN KEY (session_id) REFERENCES ai_sessions(session_id) ON DELETE CASCADE
                );

                CREATE INDEX IF NOT EXISTS idx_ai_sessions_cwd ON ai_sessions(cwd);
                CREATE INDEX IF NOT EXISTS idx_ai_sessions_created_at ON ai_sessions(created_at);
                CREATE INDEX IF NOT EXISTS idx_ai_work_spans_session ON ai_work_spans(session_id);
                CREATE INDEX IF NOT EXISTS idx_ai_requests_session ON ai_requests(session_id);
                CREATE INDEX IF NOT EXISTS idx_ai_events_session ON ai_events(session_id);
                ",
            )
            .map_err(|e| format!("Failed to init schema: {e}"))?;
        self.add_continued_column_if_missing()
    }

    /// Databases written before sessions were told apart from checkpoints lack the column.
    fn add_continued_column_if_missing(&self) -> Result<(), String> {
        let present: bool = self
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('activities') WHERE name = 'continued')",
                [],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed to inspect schema: {e}"))?;
        if !present {
            self.db
                .execute("ALTER TABLE activities ADD COLUMN continued INTEGER NOT NULL DEFAULT 0", [])
                .map_err(|e| format!("Failed to migrate schema: {e}"))?;
        }

        // Add AI elapsed and waiting columns if missing
        self.add_ai_elapsed_columns_if_missing()?;

        Ok(())
    }

    /// Add ai_elapsed_ms and ai_waiting_ms columns to ai_sessions if missing
    fn add_ai_elapsed_columns_if_missing(&self) -> Result<(), String> {
        // Check if table exists
        let table_exists: bool = self
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='ai_sessions')",
                [],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed to check table existence: {e}"))?;

        if !table_exists {
            return Ok(());
        }

        // Check for ai_elapsed_ms column
        let elapsed_present: bool = self
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('ai_sessions') WHERE name = 'ai_elapsed_ms')",
                [],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed to inspect schema: {e}"))?;

        if !elapsed_present {
            self.db
                .execute("ALTER TABLE ai_sessions ADD COLUMN ai_elapsed_ms INTEGER NOT NULL DEFAULT 0", [])
                .map_err(|e| format!("Failed to add ai_elapsed_ms: {e}"))?;
        }

        // Check for ai_waiting_ms column
        let waiting_present: bool = self
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('ai_sessions') WHERE name = 'ai_waiting_ms')",
                [],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed to inspect schema: {e}"))?;

        if !waiting_present {
            self.db
                .execute("ALTER TABLE ai_sessions ADD COLUMN ai_waiting_ms INTEGER NOT NULL DEFAULT 0", [])
                .map_err(|e| format!("Failed to add ai_waiting_ms: {e}"))?;
        }

        Ok(())
    }

    pub fn write_activity(&self, record: &ActivityRecord) -> Result<(), String> {
        self.db
            .execute(
                "INSERT INTO activities (app_name, started_at, ended_at, is_idle, continued)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    record.app_name,
                    fmt_ts(record.started_at),
                    record.ended_at.map(fmt_ts),
                    record.is_idle as i32,
                    record.continued as i32,
                ],
            )
            .map_err(|e| format!("Failed to write activity: {e}"))?;
        Ok(())
    }

    /// Active time per app inside `[from, to)`. Each session is clipped to the range,
    /// so a session that straddles a boundary counts only its part inside it.
    /// Returns (app_name, seconds, sessions), longest first.
    pub fn query_activities(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        app_filter: Option<&str>,
    ) -> Result<Vec<(String, u32, u32)>, String> {
        let sql = format!(
            "SELECT
                MIN(app_name) AS app,
                CAST(ROUND(SUM({OVERLAP_SECS})) AS INTEGER) AS seconds,
                MAX(1, SUM(CASE WHEN continued = 0 THEN 1 ELSE 0 END)) AS sessions
             FROM activities
             WHERE is_idle = 0 AND started_at < ?2 AND COALESCE(ended_at, ?2) > ?1
             GROUP BY LOWER(app_name)
             ORDER BY seconds DESC"
        );
        let mut stmt = self
            .db
            .prepare(&sql)
            .map_err(|e| format!("Failed to prepare query: {e}"))?;

        let rows = stmt
            .query_map(params![fmt_ts(from), fmt_ts(to)], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?, row.get::<_, u32>(2)?))
            })
            .map_err(|e| format!("Query failed: {e}"))?;

        let filter = app_filter.map(str::to_lowercase);
        let mut results = Vec::new();
        for row in rows {
            let (app, secs, sessions) = row.map_err(|e| format!("Row mapping failed: {e}"))?;
            if let Some(f) = &filter {
                if !app.to_lowercase().contains(f) {
                    continue;
                }
            }
            results.push((app, secs, sessions));
        }
        Ok(results)
    }

    pub fn get_config(&self, key: &str) -> Result<String, String> {
        self.db
            .query_row("SELECT value FROM config WHERE key = ?1", params![key], |row| row.get(0))
            .map_err(|_| format!("Config key '{key}' not found"))
    }

    pub fn set_config(&self, key: &str, value: &str) -> Result<(), String> {
        self.db
            .execute(
                "INSERT OR REPLACE INTO config (key, value, updated_at) VALUES (?1, ?2, ?3)",
                params![key, value, fmt_ts(Utc::now())],
            )
            .map_err(|e| format!("Failed to set config: {e}"))?;
        Ok(())
    }

    /// Deletes records that started before the retention window.
    pub fn cleanup_old_records(&self, retention_days: u32) -> Result<(), String> {
        let cutoff = Utc::now() - Duration::days(retention_days as i64);
        self.db
            .execute("DELETE FROM activities WHERE started_at < ?1", params![fmt_ts(cutoff)])
            .map_err(|e| format!("Failed to cleanup: {e}"))?;
        Ok(())
    }
}

impl Storage {
    /// Idle time inside `[from, to)`, clipped to the range like `query_activities`.
    pub fn query_idle_seconds(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<u32, String> {
        let sql = format!(
            "SELECT COALESCE(CAST(ROUND(SUM({OVERLAP_SECS})) AS INTEGER), 0)
             FROM activities
             WHERE is_idle = 1 AND started_at < ?2 AND COALESCE(ended_at, ?2) > ?1"
        );
        self.db
            .query_row(&sql, params![fmt_ts(from), fmt_ts(to)], |row| row.get(0))
            .map_err(|e| format!("Idle query failed: {e}"))
    }
}

// AI State Service methods
impl Storage {
    /// Create or update AI session
    pub fn upsert_ai_session(
        &self,
        session_id: &str,
        cwd: &str,
        state: &str,
    ) -> Result<(), String> {
        let now = fmt_ts(Utc::now());

        // Check if exists
        let exists: bool = self
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM ai_sessions WHERE session_id = ?1)",
                params![session_id],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed to check session existence: {e}"))?;

        if exists {
            self.db
                .execute(
                    "UPDATE ai_sessions SET state = ?1, updated_at = ?2, last_event_at = ?3
                     WHERE session_id = ?4",
                    params![state, now, now, session_id],
                )
                .map_err(|e| format!("Failed to update session: {e}"))?;
        } else {
            self.db
                .execute(
                    "INSERT INTO ai_sessions
                     (session_id, cwd, state, started_at, created_at, updated_at, last_event_at,
                      ai_elapsed_ms, ai_waiting_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 0)",
                    params![session_id, cwd, state, now, now, now, now],
                )
                .map_err(|e| format!("Failed to insert session: {e}"))?;
        }
        Ok(())
    }

    /// Get session by ID
    pub fn get_ai_session(&self, session_id: &str) -> Result<AiSession, String> {
        self.db
            .query_row(
                "SELECT session_id, cwd, state, started_at, ended_at, last_event_at,
                        created_at, updated_at, ai_elapsed_ms, ai_waiting_ms
                 FROM ai_sessions WHERE session_id = ?1",
                params![session_id],
                |row| {
                    Ok(AiSession {
                        session_id: row.get(0)?,
                        cwd: row.get(1)?,
                        state: row.get(2)?,
                        started_at: row.get(3)?,
                        ended_at: row.get(4)?,
                        last_event_at: row.get(5)?,
                        created_at: row.get(6)?,
                        updated_at: row.get(7)?,
                        ai_elapsed_ms: row.get::<_, i64>(8)? as u64,
                        ai_waiting_ms: row.get::<_, i64>(9)? as u64,
                    })
                },
            )
            .map_err(|e| format!("Failed to get session: {e}"))
    }

    /// Get all active sessions
    pub fn get_all_ai_sessions(&self) -> Result<Vec<AiSession>, String> {
        let mut stmt = self
            .db
            .prepare(
                "SELECT session_id, cwd, state, started_at, ended_at, last_event_at,
                        created_at, updated_at, ai_elapsed_ms, ai_waiting_ms
                 FROM ai_sessions ORDER BY created_at DESC",
            )
            .map_err(|e| format!("Failed to prepare query: {e}"))?;

        let sessions = stmt
            .query_map([], |row| {
                Ok(AiSession {
                    session_id: row.get(0)?,
                    cwd: row.get(1)?,
                    state: row.get(2)?,
                    started_at: row.get(3)?,
                    ended_at: row.get(4)?,
                    last_event_at: row.get(5)?,
                    created_at: row.get(6)?,
                    updated_at: row.get(7)?,
                    ai_elapsed_ms: row.get::<_, i64>(8)? as u64,
                    ai_waiting_ms: row.get::<_, i64>(9)? as u64,
                })
            })
            .map_err(|e| format!("Query failed: {e}"))?;

        let mut results = Vec::new();
        for row in sessions {
            results.push(row.map_err(|e| format!("Row mapping failed: {e}"))?);
        }
        Ok(results)
    }

    /// Update session state and end time
    pub fn update_ai_session_state(
        &self,
        session_id: &str,
        state: &str,
        ended_at: Option<DateTime<Utc>>,
    ) -> Result<(), String> {
        let now = fmt_ts(Utc::now());
        let ended_at_str = ended_at.map(fmt_ts);

        self.db
            .execute(
                "UPDATE ai_sessions SET state = ?1, ended_at = ?2, updated_at = ?3, last_event_at = ?4
                 WHERE session_id = ?5",
                params![state, ended_at_str, now, now, session_id],
            )
            .map_err(|e| format!("Failed to update session state: {e}"))?;
        Ok(())
    }

    /// Reset ended_at to NULL (for UserPromptSubmit on existing session)
    pub fn reset_session_ended_at(&self, session_id: &str) -> Result<(), String> {
        let now = fmt_ts(Utc::now());

        self.db
            .execute(
                "UPDATE ai_sessions SET ended_at = NULL, updated_at = ?1, last_event_at = ?2
                 WHERE session_id = ?3",
                params![now, now, session_id],
            )
            .map_err(|e| format!("Failed to reset session ended_at: {e}"))?;
        Ok(())
    }

    /// Update elapsed and waiting times
    pub fn update_ai_session_times(
        &self,
        session_id: &str,
        ai_elapsed_ms: u64,
        ai_waiting_ms: u64,
    ) -> Result<(), String> {
        let now = fmt_ts(Utc::now());

        self.db
            .execute(
                "UPDATE ai_sessions SET ai_elapsed_ms = ?1, ai_waiting_ms = ?2, updated_at = ?3
                 WHERE session_id = ?4",
                params![ai_elapsed_ms as i64, ai_waiting_ms as i64, now, session_id],
            )
            .map_err(|e| format!("Failed to update session times: {e}"))?;
        Ok(())
    }

    /// Create a new work span (open it)
    pub fn create_ai_work_span(&self, span_id: &str, session_id: &str) -> Result<(), String> {
        let now = fmt_ts(Utc::now());

        self.db
            .execute(
                "INSERT INTO ai_work_spans (span_id, session_id, start_at, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![span_id, session_id, now, now],
            )
            .map_err(|e| format!("Failed to create work span: {e}"))?;
        Ok(())
    }

    /// End a work span (close it)
    pub fn end_ai_work_span(&self, span_id: &str) -> Result<(), String> {
        let now = fmt_ts(Utc::now());

        self.db
            .execute(
                "UPDATE ai_work_spans SET end_at = ?1 WHERE span_id = ?2",
                params![now, span_id],
            )
            .map_err(|e| format!("Failed to end work span: {e}"))?;
        Ok(())
    }

    /// Get all work spans for a session
    pub fn get_ai_work_spans(&self, session_id: &str) -> Result<Vec<AiWorkSpan>, String> {
        let mut stmt = self
            .db
            .prepare(
                "SELECT span_id, session_id, start_at, end_at, created_at FROM ai_work_spans
                 WHERE session_id = ?1 ORDER BY start_at DESC",
            )
            .map_err(|e| format!("Failed to prepare query: {e}"))?;

        let spans = stmt
            .query_map(params![session_id], |row| {
                Ok(AiWorkSpan {
                    span_id: row.get(0)?,
                    session_id: row.get(1)?,
                    start_at: row.get(2)?,
                    end_at: row.get(3)?,
                    created_at: row.get(4)?,
                })
            })
            .map_err(|e| format!("Query failed: {e}"))?;

        let mut results = Vec::new();
        for row in spans {
            results.push(row.map_err(|e| format!("Row mapping failed: {e}"))?);
        }
        Ok(results)
    }

    /// Calculate time spent with pending requests (waiting_you state)
    pub fn calculate_ai_waiting_ms(&self, session_id: &str) -> Result<u64, String> {
        // Get all requests (pending and cleaned) to calculate historical waiting time
        let mut stmt = self
            .db
            .prepare(
                "SELECT created_at, cleaned_at FROM ai_requests WHERE session_id = ?1",
            )
            .map_err(|e| format!("Failed to prepare query: {e}"))?;

        let all_requests: Vec<(String, String)> = stmt
            .query_map(params![session_id], |row| {
                let created_at: String = row.get(0)?;
                let cleaned_at: Option<String> = row.get(1)?;
                Ok((created_at, cleaned_at.unwrap_or_else(|| fmt_ts(chrono::Utc::now()))))
            })
            .map_err(|e| format!("Query failed: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Row mapping failed: {e}"))?;

        // Calculate union of all waiting periods
        let mut waiting_ms: u64 = 0;

        for (created_at, end_at) in all_requests {
            if let (Ok(created), Ok(ended)) = (
                chrono::DateTime::parse_from_rfc3339(&created_at).map(|dt| dt.with_timezone(&chrono::Utc)),
                chrono::DateTime::parse_from_rfc3339(&end_at).map(|dt| dt.with_timezone(&chrono::Utc)),
            ) {
                // Waiting starts 1 second after request creation
                let wait_start = created + Duration::seconds(1);

                // Calculate duration from wait_start to when it was cleaned/now
                if ended > wait_start {
                    let duration = ended.signed_duration_since(wait_start);
                    waiting_ms += duration.num_milliseconds().max(0) as u64;
                }
            }
        }

        Ok(waiting_ms)
    }

    pub fn calculate_ai_elapsed_ms_from_spans(&self, session_id: &str) -> Result<u64, String> {
        let spans = self.get_ai_work_spans(session_id)?;
        let mut total_ms: u64 = 0;

        for span in spans {
            let start = chrono::DateTime::parse_from_rfc3339(&span.start_at)
                .ok()
                .map(|dt| dt.with_timezone(&chrono::Utc));

            let end = span.end_at.as_ref()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok().map(|dt| dt.with_timezone(&chrono::Utc)));

            if let Some(start_time) = start {
                let now = chrono::Utc::now();
                let mut end_time = end.unwrap_or_else(|| now);

                // If span is open (no end_at) and would exceed 30 min, truncate at 30 min (no_signal threshold)
                if end.is_none() {
                    let elapsed_since_start = now.signed_duration_since(start_time);
                    let max_working_duration = chrono::Duration::minutes(30);

                    if elapsed_since_start > max_working_duration {
                        end_time = start_time + max_working_duration;
                    } else {
                        end_time = now;
                    }
                }

                let elapsed = end_time.signed_duration_since(start_time);
                total_ms += elapsed.num_milliseconds().max(0) as u64;
            }
        }

        // Subtract waiting time from total time
        let waiting_ms = self.calculate_ai_waiting_ms(session_id).unwrap_or(0);
        Ok(total_ms.saturating_sub(waiting_ms))
    }

    /// Create pending request (input_hash is memory-only for privacy)
    pub fn create_ai_request(
        &self,
        request_id: &str,
        session_id: &str,
        tool_name: &str,
    ) -> Result<(), String> {
        let now = fmt_ts(Utc::now());

        self.db
            .execute(
                "INSERT INTO ai_requests (request_id, session_id, tool_name, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![request_id, session_id, tool_name, now],
            )
            .map_err(|e| format!("Failed to create request: {e}"))?;
        Ok(())
    }

    /// Get pending requests for a session
    pub fn get_pending_ai_requests(&self, session_id: &str) -> Result<Vec<AiRequest>, String> {
        let mut stmt = self
            .db
            .prepare(
                "SELECT request_id, session_id, tool_name, created_at, cleaned_at
                 FROM ai_requests WHERE session_id = ?1 AND cleaned_at IS NULL",
            )
            .map_err(|e| format!("Failed to prepare query: {e}"))?;

        let requests = stmt
            .query_map(params![session_id], |row| {
                Ok(AiRequest {
                    request_id: row.get(0)?,
                    session_id: row.get(1)?,
                    tool_name: row.get(2)?,
                    created_at: row.get(3)?,
                    cleaned_at: row.get(4)?,
                })
            })
            .map_err(|e| format!("Query failed: {e}"))?;

        let mut results = Vec::new();
        for row in requests {
            results.push(row.map_err(|e| format!("Row mapping failed: {e}"))?);
        }
        Ok(results)
    }

    /// Clean specific request
    pub fn clean_ai_request(&self, request_id: &str) -> Result<(), String> {
        let now = fmt_ts(Utc::now());

        self.db
            .execute(
                "UPDATE ai_requests SET cleaned_at = ?1 WHERE request_id = ?2",
                params![now, request_id],
            )
            .map_err(|e| format!("Failed to clean request: {e}"))?;
        Ok(())
    }

    /// Clean all pending requests for a session
    pub fn clean_all_ai_requests(&self, session_id: &str) -> Result<(), String> {
        let now = fmt_ts(Utc::now());

        self.db
            .execute(
                "UPDATE ai_requests SET cleaned_at = ?1 WHERE session_id = ?2 AND cleaned_at IS NULL",
                params![now, session_id],
            )
            .map_err(|e| format!("Failed to clean requests: {e}"))?;
        Ok(())
    }

    /// Create event record and update session's last_event_at
    pub fn create_ai_event(
        &self,
        event_id: &str,
        session_id: &str,
        hook_event_name: &str,
        tool_name: Option<&str>,
        error_type: Option<&str>,
    ) -> Result<(), String> {
        let now = fmt_ts(Utc::now());

        // Insert event
        self.db
            .execute(
                "INSERT INTO ai_events (event_id, session_id, hook_event_name, tool_name, error_type, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![event_id, session_id, hook_event_name, tool_name, error_type, now],
            )
            .map_err(|e| format!("Failed to create event: {e}"))?;

        // Update session's last_event_at
        self.db
            .execute(
                "UPDATE ai_sessions SET last_event_at = ?1, updated_at = ?2
                 WHERE session_id = ?3",
                params![now, now, session_id],
            )
            .map_err(|e| format!("Failed to update session last_event_at: {e}"))?;

        Ok(())
    }

    /// Get events for a session
    pub fn get_ai_events(&self, session_id: &str) -> Result<Vec<AiEvent>, String> {
        let mut stmt = self
            .db
            .prepare(
                "SELECT event_id, session_id, hook_event_name, tool_name, error_type, created_at
                 FROM ai_events WHERE session_id = ?1 ORDER BY created_at DESC",
            )
            .map_err(|e| format!("Failed to prepare query: {e}"))?;

        let events = stmt
            .query_map(params![session_id], |row| {
                Ok(AiEvent {
                    event_id: row.get(0)?,
                    session_id: row.get(1)?,
                    hook_event_name: row.get(2)?,
                    tool_name: row.get(3)?,
                    error_type: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })
            .map_err(|e| format!("Query failed: {e}"))?;

        let mut results = Vec::new();
        for row in events {
            results.push(row.map_err(|e| format!("Row mapping failed: {e}"))?);
        }
        Ok(results)
    }

    /// Get sessions in date range
    pub fn get_ai_sessions_in_range(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<AiSession>, String> {
        let mut stmt = self
            .db
            .prepare(
                "SELECT session_id, cwd, state, started_at, ended_at, last_event_at,
                        created_at, updated_at, ai_elapsed_ms, ai_waiting_ms
                 FROM ai_sessions
                 WHERE started_at < ?2 AND (ended_at IS NULL OR ended_at >= ?1)
                 ORDER BY started_at DESC",
            )
            .map_err(|e| format!("Failed to prepare query: {e}"))?;

        let sessions = stmt
            .query_map(params![fmt_ts(from), fmt_ts(to)], |row| {
                Ok(AiSession {
                    session_id: row.get(0)?,
                    cwd: row.get(1)?,
                    state: row.get(2)?,
                    started_at: row.get(3)?,
                    ended_at: row.get(4)?,
                    last_event_at: row.get(5)?,
                    created_at: row.get(6)?,
                    updated_at: row.get(7)?,
                    ai_elapsed_ms: row.get::<_, i64>(8)? as u64,
                    ai_waiting_ms: row.get::<_, i64>(9)? as u64,
                })
            })
            .map_err(|e| format!("Query failed: {e}"))?;

        let mut results = Vec::new();
        for row in sessions {
            results.push(row.map_err(|e| format!("Row mapping failed: {e}"))?);
        }
        Ok(results)
    }

    /// Clean up old AI records (not active sessions)
    pub fn cleanup_old_ai_records(&self, retention_days: u32) -> Result<(), String> {
        let cutoff = Utc::now() - Duration::days(retention_days as i64);
        let cutoff_str = fmt_ts(cutoff);

        // Delete sessions that haven't had an event in retention_days (by last_event_at age)
        // Only keep currently-waiting sessions (waiting_you)
        self.db
            .execute(
                "DELETE FROM ai_sessions
                 WHERE last_event_at < ?1 AND state NOT IN ('waiting_you')",
                params![cutoff_str]
            )
            .map_err(|e| format!("Failed to cleanup ai_sessions: {e}"))?;
        Ok(())
    }
}
