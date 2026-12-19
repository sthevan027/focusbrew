use crate::models::ActivityRecord;
use crate::ai::models::{AiSession, AiRequest, AiEvent, AiWorkSpan};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, Connection};

type DateInterval = (DateTime<Utc>, DateTime<Utc>);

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
                    updated_at TIMESTAMP NOT NULL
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

        Ok(())
    }

    /// Add ai_elapsed_ms and ai_waiting_ms columns to ai_sessions if missing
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
                     (session_id, cwd, state, started_at, created_at, updated_at, last_event_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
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
                        created_at, updated_at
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
                        ai_elapsed_ms: 0,
                        ai_waiting_ms: 0,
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
                        created_at, updated_at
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
                    ai_elapsed_ms: 0,
                    ai_waiting_ms: 0,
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

    /// Calculate work intervals based on events (not spans).
    /// Each interval between events is capped at 30 min, waiting time is subtracted.
    pub fn calculate_work_intervals(
        &self,
        session_id: &str,
        from: chrono::DateTime<chrono::Utc>,
        to: chrono::DateTime<chrono::Utc>,
    ) -> Result<u64, String> {
        let events = self.get_ai_events(session_id)?;
        if events.is_empty() {
            return Ok(0);
        }

        // Parse all event times and sort chronologically (events are returned DESC from DB)
        let mut event_times: Vec<chrono::DateTime<chrono::Utc>> = Vec::new();
        for event in &events {
            if let Ok(et) = chrono::DateTime::parse_from_rfc3339(&event.created_at)
                .map(|dt| dt.with_timezone(&chrono::Utc)) {
                event_times.push(et);
            }
        }
        event_times.sort();

        // Create intervals between consecutive events, capped at 30 min
        let mut intervals: Vec<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> = Vec::new();
        for i in 0..event_times.len() {
            let start = event_times[i];
            let end = if i + 1 < event_times.len() {
                event_times[i + 1]
            } else {
                // For last interval, use min(now, to) to respect report period
                chrono::Utc::now().min(to)
            };

            let mut duration = end.signed_duration_since(start);
            let max_duration = chrono::Duration::minutes(30);

            // Cap at 30 min
            if duration > max_duration {
                duration = max_duration;
            }

            let interval_end = start + duration;
            intervals.push((start, interval_end));
        }

        // Calculate total working time in [from, to], subtract waiting
        let mut total_ms: u64 = 0;
        for (start, end) in intervals {
            if start < to && end > from {
                let overlap_start = start.max(from);
                let overlap_end = end.min(to);
                let overlap_duration = overlap_end.signed_duration_since(overlap_start);
                total_ms += overlap_duration.num_milliseconds().max(0) as u64;
            }
        }

        // Subtract waiting time (also clipped to [from, to])
        let waiting_ms = self.calculate_ai_waiting_ms_in_range(session_id, from, to)?;
        Ok(total_ms.saturating_sub(waiting_ms))
    }

    /// Get work intervals AFTER subtracting waiting time (for union across sessions)
    pub fn get_work_intervals_after_waiting(
        &self,
        session_id: &str,
        from: chrono::DateTime<chrono::Utc>,
        to: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<DateInterval>, String> {
        let events = self.get_ai_events(session_id)?;
        if events.is_empty() {
            return Ok(Vec::new());
        }

        // Parse event times and types, sort chronologically
        let mut event_data: Vec<(DateTime<Utc>, String)> = Vec::new();
        for event in &events {
            if let Ok(et) = chrono::DateTime::parse_from_rfc3339(&event.created_at)
                .map(|dt| dt.with_timezone(&chrono::Utc)) {
                event_data.push((et, event.hook_event_name.clone()));
            }
        }
        event_data.sort_by_key(|e| e.0);

        // Create raw intervals between consecutive events, skip intervals starting from Stop/StopFailure/SessionEnd
        let mut raw_intervals: Vec<DateInterval> = Vec::new();
        for i in 0..event_data.len() {
            let (start, event_name) = &event_data[i];

            // Skip creating interval FROM Stop/StopFailure/SessionEnd
            if event_name == "Stop" || event_name == "StopFailure" || event_name == "SessionEnd" {
                continue;
            }

            let end = if i + 1 < event_data.len() {
                event_data[i + 1].0
            } else {
                chrono::Utc::now().min(to)
            };

            let mut duration = end.signed_duration_since(*start);
            if duration > chrono::Duration::minutes(30) {
                duration = chrono::Duration::minutes(30);
            }

            let interval_end = *start + duration;
            raw_intervals.push((*start, interval_end));
        }

        // Get all waiting periods for this session
        let mut stmt = self
            .db
            .prepare("SELECT created_at, cleaned_at FROM ai_requests WHERE session_id = ?1")
            .map_err(|e| format!("Failed to prepare query: {e}"))?;

        let all_requests: Vec<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> = stmt
            .query_map(params![session_id], |row| {
                let created_at: String = row.get(0)?;
                let cleaned_at: Option<String> = row.get(1)?;
                let end_at = cleaned_at.unwrap_or_else(|| fmt_ts(chrono::Utc::now()));

                let created = chrono::DateTime::parse_from_rfc3339(&created_at)
                    .ok()
                    .map(|dt| dt.with_timezone(&chrono::Utc))
                    .unwrap_or_else(chrono::Utc::now);
                let ended = chrono::DateTime::parse_from_rfc3339(&end_at)
                    .ok()
                    .map(|dt| dt.with_timezone(&chrono::Utc))
                    .unwrap_or_else(chrono::Utc::now);

                Ok((created, ended))
            })
            .map_err(|e| format!("Query failed: {e}"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Row mapping failed: {e}"))?;

        // Create merged waiting intervals (don't clip yet)
        let mut waiting_intervals: Vec<DateInterval> = Vec::new();
        for (created, ended) in all_requests {
            let wait_start = created + Duration::seconds(1);
            waiting_intervals.push((wait_start, ended));
        }

        waiting_intervals.sort_by_key(|i| i.0);
        let mut merged_waiting: Vec<DateInterval> = Vec::new();
        for (start, end) in waiting_intervals {
            if let Some(last) = merged_waiting.last_mut() {
                if start <= last.1 {
                    last.1 = last.1.max(end);
                } else {
                    merged_waiting.push((start, end));
                }
            } else {
                merged_waiting.push((start, end));
            }
        }

        // Subtract waiting from raw intervals
        let mut work_intervals: Vec<DateInterval> = Vec::new();
        for (start, end) in raw_intervals {
            let mut current = start;
            for (wait_start, wait_end) in &merged_waiting {
                if current < end && wait_end > &current {
                    // Before waiting starts, add interval
                    if current < *wait_start && current < end {
                        work_intervals.push((current, (*wait_start).min(end)));
                    }
                    // Skip the waiting period
                    current = (*wait_end).max(current);
                }
            }
            // Add remaining after waiting
            if current < end {
                work_intervals.push((current, end));
            }
        }

        // Clip final intervals to [from, to]
        let mut final_intervals: Vec<DateInterval> = Vec::new();
        for (start, end) in work_intervals {
            if start < to && end > from {
                let clipped_start = start.max(from);
                let clipped_end = end.min(to);
                if clipped_end > clipped_start {
                    final_intervals.push((clipped_start, clipped_end));
                }
            }
        }

        Ok(final_intervals)
    }

    /// Sum duration of intervals in milliseconds
    pub fn sum_intervals_ms(intervals: &[DateInterval]) -> u64 {
        intervals.iter()
            .map(|(start, end)| {
                let duration = end.signed_duration_since(*start);
                duration.num_milliseconds().max(0) as u64
            })
            .sum()
    }

    /// Merge overlapping intervals and return the union
    pub fn merge_intervals(intervals: Vec<DateInterval>) -> Vec<DateInterval> {
        if intervals.is_empty() {
            return Vec::new();
        }

        let mut sorted = intervals;
        sorted.sort_by_key(|i| i.0);

        let mut merged: Vec<DateInterval> = Vec::new();
        for (start, end) in sorted {
            if let Some(last) = merged.last_mut() {
                if start <= last.1 {
                    last.1 = last.1.max(end);
                } else {
                    merged.push((start, end));
                }
            } else {
                merged.push((start, end));
            }
        }
        merged
    }

    /// Calculate waiting time within a specific [from, to] range (union of overlapping waits)
    pub fn calculate_ai_waiting_ms_in_range(
        &self,
        session_id: &str,
        from: chrono::DateTime<chrono::Utc>,
        to: chrono::DateTime<chrono::Utc>,
    ) -> Result<u64, String> {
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

        // Calculate union of overlapping wait periods
        let mut intervals: Vec<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> = Vec::new();

        for (created_at, end_at) in all_requests {
            if let (Ok(created), Ok(ended)) = (
                chrono::DateTime::parse_from_rfc3339(&created_at).map(|dt| dt.with_timezone(&chrono::Utc)),
                chrono::DateTime::parse_from_rfc3339(&end_at).map(|dt| dt.with_timezone(&chrono::Utc)),
            ) {
                let wait_start = created + Duration::seconds(1);

                // Clip to [from, to]
                if wait_start < to && ended > from {
                    let overlap_start = wait_start.max(from);
                    let overlap_end = ended.min(to);

                    if overlap_end > overlap_start {
                        intervals.push((overlap_start, overlap_end));
                    }
                }
            }
        }

        // Merge overlapping intervals
        if intervals.is_empty() {
            return Ok(0);
        }

        intervals.sort_by_key(|i| i.0);
        let mut merged: Vec<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> = Vec::new();

        for (start, end) in intervals {
            if let Some(last) = merged.last_mut() {
                if start <= last.1 {
                    // Overlaps, merge
                    last.1 = last.1.max(end);
                } else {
                    // No overlap, add new interval
                    merged.push((start, end));
                }
            } else {
                merged.push((start, end));
            }
        }

        // Sum durations
        let mut waiting_ms: u64 = 0;
        for (start, end) in merged {
            let duration = end.signed_duration_since(start);
            waiting_ms += duration.num_milliseconds().max(0) as u64;
        }

        Ok(waiting_ms)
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
                        created_at, updated_at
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
                    ai_elapsed_ms: 0,
                    ai_waiting_ms: 0,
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
