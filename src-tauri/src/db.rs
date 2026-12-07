use rusqlite::{params, Connection};
use std::path::PathBuf;
use tauri::Manager;

pub const SCHEMA: &str = r#"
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

-- AI 生成内容回写缓存：随使用积累，形成个人化内容库。
-- 预置内容包放独立只读库（ATTACH 为 pack），两者互不污染。
CREATE TABLE IF NOT EXISTS ai_content_cache (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  payload TEXT NOT NULL,
  theme TEXT,
  created_at TEXT NOT NULL DEFAULT (datetime('now')),
  last_used_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_ai_cache_kind ON ai_content_cache(kind, theme);
"#;

pub fn db_path(app: &tauri::AppHandle) -> PathBuf {
    let dir = app.path().app_data_dir().expect("app data dir");
    std::fs::create_dir_all(&dir).ok();
    let new_db = dir.join("zhiliao.db");
    // 应用标识从 com.zhile.app 改为 com.zhiliao.app，数据目录随之改变。
    // 若旧库存在而新库尚不存在，复制旧库（含 WAL/SHM）到新目录，保留真机学习进度。
    if !new_db.exists() {
        let legacy = dir.parent()
            .map(|p| p.join("com.zhile.app").join("zhile.db"));
        if let Some(old) = legacy.filter(|p| p.exists()) {
            if let Err(e) = std::fs::copy(&old, &new_db) {
                eprintln!("[zhiliao] legacy db migration skipped: {}", e);
            } else {
                for suffix in ["-wal", "-shm"] {
                    let mut src = old.clone().into_os_string();
                    src.push(suffix);
                    let src = PathBuf::from(src);
                    if src.exists() {
                        let mut dst = new_db.clone().into_os_string();
                        dst.push(suffix);
                        std::fs::copy(src, PathBuf::from(dst)).ok();
                    }
                }
                eprintln!("[zhiliao] migrated legacy db from com.zhile.app");
            }
        }
    }
    new_db
}

pub fn open(app: &tauri::AppHandle) -> Connection {
    let conn = Connection::open(db_path(app)).expect("open db");
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;").ok();
    conn.execute_batch(SCHEMA).expect("init schema");
    // 旧库迁移后，密钥引用前缀仍是 zhile.provider.*，一次性改为 zhiliao.provider.*，
    // 否则设置页会显示「密钥丢失」。新库执行此语句无副作用。
    conn.execute_batch(
        "UPDATE ai_providers SET api_key_ref = 'zhiliao.provider.' || substr(api_key_ref, 16) \
         WHERE api_key_ref LIKE 'zhile.provider.%';"
    ).ok();
    attach_content_pack(&conn, app);
    conn
}

/// 挂载预置内容包为只读库 `pack`。包不存在时静默跳过，保持 App 可启动。
/// 路径来自应用资源目录，只含生成器写入的标识符，但仍转义单引号防御注入。
pub fn attach_content_pack(conn: &Connection, app: &tauri::AppHandle) {
    if let Some(dir) = app.path().resource_dir().ok() {
        let pack = dir.join("resources").join("content_pack.db");
        if pack.exists() {
            let escaped = pack.to_string_lossy().replace('\'', "''");
            let sql = format!("ATTACH DATABASE '{}' AS pack", escaped);
            if let Err(e) = conn.execute_batch(&sql) {
                eprintln!("[zhiliao] content pack attach skipped: {}", e);
            }
        }
    }
}

/// 判断预置内容包是否已挂载（供前端展示内容库状态）。
pub fn has_content_pack(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT COUNT(*) FROM pragma_database_list WHERE name='pack'", [], |r| r.get::<_, i64>(0)
    ).map(|n| n > 0).unwrap_or(false)
}

/// 查询内容包元数据：版本、各类条目数量。
pub fn content_pack_info(conn: &Connection) -> Option<serde_json::Value> {
    if !has_content_pack(conn) { return None; }
    let read = |sql: &str| -> i64 {
        conn.query_row(sql, [], |r| r.get(0)).unwrap_or(0)
    };
    let version: String = conn.query_row(
        "SELECT value FROM pack.pack_meta WHERE key='version'", [], |r| r.get(0)
    ).unwrap_or_else(|_| "unknown".to_string());
    Some(serde_json::json!({
        "version": version,
        "passages": read("SELECT COUNT(*) FROM pack.passages"),
        "quizzes": read("SELECT COUNT(*) FROM pack.context_quizzes"),
        "collocations": read("SELECT COUNT(*) FROM pack.collocations"),
        "scoring_rules": read("SELECT COUNT(*) FROM pack.scoring_patterns")
    }))
}

/// 首次启动导入词库种子数据（TSV 打包在资源中）
pub fn import_seed_if_empty(conn: &Connection, seed_path: Option<PathBuf>) -> Result<usize, String> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM vocab_items", [], |r| r.get(0)).unwrap_or(0);
    if count > 0 {
        return Ok(0);
    }
    let path = seed_path.ok_or_else(|| "未找到词库种子文件".to_string())?;
    let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let mut imported = 0usize;
    let mut stage = String::new();
    // 从文件名推断阶段，TSV 每行也有阶段列
    for (i, line) in content.lines().enumerate() {
        if i == 0 { continue; }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 5 { continue; }
        let (front, back, st, typ, theme) = (cols[0].trim(), cols[1].trim(), cols[2].trim(), cols[3].trim(), cols[4].trim());
        if st == "A1" || st == "A2" || st == "B1" || st == "B2" { stage = st.to_string(); }
        let id = format!("{}-{:04}", stage, i);
        // 种子 8 列：前 7 列为词表/例句，第 8 列为人工审定的英文释义。
        // 兼容旧版 5/7 列种子：缺列时留空，不阻断导入。
        let example = cols.get(5).map(|s| s.trim()).unwrap_or("");
        let example_cn = cols.get(6).map(|s| s.trim()).unwrap_or("");
        let definition_en = cols.get(7).map(|s| s.trim()).unwrap_or("");
        conn.execute(
            "INSERT OR IGNORE INTO vocab_items
             (id,front,back,stage,type,theme,example,example_cn,definition_en)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![id, front, back, stage, typ, theme, example, example_cn, definition_en],
        ).ok();
        imported += 1;
    }
    Ok(imported)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT INTO user_settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, value],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn get_setting(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM user_settings WHERE key=?1", params![key], |r| r.get(0)).ok()
}

#[cfg(test)]
mod seed_tests {
    use super::*;

    #[test]
    fn import_seed_reads_eight_columns() {
        let path = std::env::temp_dir().join(format!(
            "zhiliao_seed_test_{}_{}.tsv", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::write(&path,
            "Front\tBack\tStage\tType\tTheme\tExample\tExampleCn\tDefinitionEn\n\
             hello\t你好\tA1\tword\tgreeting\tHello there.\t你好。\tused to greet someone\n"
        ).unwrap();
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        let n = import_seed_if_empty(&conn, Some(path.clone())).unwrap();
        assert_eq!(n, 1);
        let def: String = conn.query_row(
            "SELECT definition_en FROM vocab_items WHERE id='A1-0001'", [], |r| r.get(0)
        ).unwrap();
        assert_eq!(def, "used to greet someone");
        std::fs::remove_file(path).ok();
    }
}
