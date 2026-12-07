
CREATE TABLE IF NOT EXISTS vocab_items (
  id TEXT PRIMARY KEY,
  front TEXT NOT NULL,
  back TEXT NOT NULL,
  stage TEXT NOT NULL,
  type TEXT NOT NULL,
  theme TEXT NOT NULL,
  example TEXT,
  example_cn TEXT,
  definition_en TEXT,
  audio_path TEXT,
  image_path TEXT,
  family_id TEXT,
  pos TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_vocab_stage ON vocab_items(stage);
CREATE INDEX IF NOT EXISTS idx_vocab_theme ON vocab_items(theme);

CREATE TABLE IF NOT EXISTS user_reviews (
  item_id TEXT PRIMARY KEY,
  stability REAL NOT NULL DEFAULT 0,
  difficulty REAL NOT NULL DEFAULT 0,
  elapsed_days REAL NOT NULL DEFAULT 0,
  due_date TEXT NOT NULL DEFAULT (datetime('now')),
  last_review TEXT,
  lapses INTEGER NOT NULL DEFAULT 0,
  rep_count INTEGER NOT NULL DEFAULT 0,
  evidence_score INTEGER NOT NULL DEFAULT 0,
  correct_sessions INTEGER NOT NULL DEFAULT 0,
  has_output_record INTEGER NOT NULL DEFAULT 0,
  last_correct_date TEXT,
  queue_status TEXT NOT NULL DEFAULT 'new',
  mastery INTEGER NOT NULL DEFAULT 0,
  pending_upgrade INTEGER NOT NULL DEFAULT 0,
  updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- 二元判断的单步撤销快照：提交前保存 user_reviews 整行，误点可精确回滚
CREATE TABLE IF NOT EXISTS review_undo (
  item_id TEXT PRIMARY KEY,
  existed INTEGER NOT NULL,
  stability REAL, difficulty REAL, elapsed_days REAL, due_date TEXT,
  last_review TEXT, lapses INTEGER, rep_count INTEGER, evidence_score INTEGER,
  correct_sessions INTEGER, has_output_record INTEGER, last_correct_date TEXT,
  queue_status TEXT, mastery INTEGER, pending_upgrade INTEGER, updated_at TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS sentence_bank (
  id TEXT PRIMARY KEY,
  text TEXT NOT NULL,
  source_item_ids TEXT,
  scene_prompt TEXT,
  stability REAL NOT NULL DEFAULT 0,
  difficulty REAL NOT NULL DEFAULT 0,
  due_date TEXT NOT NULL DEFAULT (datetime('now')),
  last_practiced TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS error_log (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  item_id TEXT NOT NULL,
  error_type TEXT NOT NULL,
  user_answer TEXT,
  correct_answer TEXT,
  context_sentence TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_error_item ON error_log(item_id);

CREATE TABLE IF NOT EXISTS user_settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS ai_providers (
  id TEXT PRIMARY KEY,
  preset_id TEXT NOT NULL,
  display_name TEXT NOT NULL,
  base_url TEXT NOT NULL,
  api_key_ref TEXT,
  model TEXT NOT NULL,
  models TEXT,
  capabilities TEXT NOT NULL DEFAULT '["generate","evaluate"]',
  is_active INTEGER NOT NULL DEFAULT 0,
  priority INTEGER NOT NULL DEFAULT 0,
  last_test_at TEXT,
  last_test_ok INTEGER,
  last_latency INTEGER,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS ai_settings (
  id INTEGER PRIMARY KEY CHECK (id=1),
  provider_for_generate TEXT,
  provider_for_evaluate TEXT,
  enable_fallback INTEGER NOT NULL DEFAULT 1,
  timeout_sec INTEGER NOT NULL DEFAULT 20,
  max_retries INTEGER NOT NULL DEFAULT 2
);
INSERT OR IGNORE INTO ai_settings(id) VALUES(1);

CREATE TABLE IF NOT EXISTS ai_call_log (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  provider_id TEXT,
  task_type TEXT NOT NULL,
  latency_ms INTEGER,
  status TEXT NOT NULL,
  error_kind TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
