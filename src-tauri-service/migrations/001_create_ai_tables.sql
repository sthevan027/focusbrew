-- Criar tabelas para AI State Service (Fase 1a)
-- Data: 2026-12-18
-- Reversível: execute DOWN section below
-- DOWN: (delete only ai_* tables, keep activities table)
-- DROP TABLE IF EXISTS ai_events;
-- DROP TABLE IF EXISTS ai_requests;
-- DROP TABLE IF EXISTS ai_work_spans;
-- DROP TABLE IF EXISTS ai_sessions;

CREATE TABLE ai_sessions (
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

CREATE TABLE ai_work_spans (
  span_id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES ai_sessions(session_id),
  start_at TIMESTAMP NOT NULL,
  end_at TIMESTAMP,
  created_at TIMESTAMP NOT NULL,
  FOREIGN KEY (session_id) REFERENCES ai_sessions(session_id) ON DELETE CASCADE
);

CREATE TABLE ai_requests (
  request_id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES ai_sessions(session_id),
  tool_name TEXT NOT NULL,
  created_at TIMESTAMP NOT NULL,
  cleaned_at TIMESTAMP,
  FOREIGN KEY (session_id) REFERENCES ai_sessions(session_id) ON DELETE CASCADE
);

CREATE TABLE ai_events (
  event_id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES ai_sessions(session_id),
  hook_event_name TEXT NOT NULL,
  tool_name TEXT,
  error_type TEXT,
  created_at TIMESTAMP NOT NULL,
  FOREIGN KEY (session_id) REFERENCES ai_sessions(session_id) ON DELETE CASCADE
);

CREATE INDEX idx_ai_sessions_cwd ON ai_sessions(cwd);
CREATE INDEX idx_ai_sessions_created_at ON ai_sessions(created_at);
CREATE INDEX idx_ai_work_spans_session ON ai_work_spans(session_id);
CREATE INDEX idx_ai_requests_session ON ai_requests(session_id);
CREATE INDEX idx_ai_events_session ON ai_events(session_id);
