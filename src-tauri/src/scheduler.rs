//! 调度器：FSRS 间隔计算 + 隐形分级解锁 + 每日概览
//! FSRS 使用官方 fsrs crate（默认参数，目标留存率 0.9）

use crate::commands::TodayInfo;
use fsrs::{FSRS, MemoryState};
use rusqlite::{params, Connection};
use serde_json::Value;

const DESIRED_RETENTION: f32 = 0.9;
const UNLOCK_THRESHOLD: f64 = 0.8;
const STAGES: [&str; 4] = ["A1", "A2", "B1", "B2"];

fn fsrs() -> FSRS {
    FSRS::new(Some(&vec![])).expect("fsrs default params")
}

/// 复习后的稳定性与下次间隔。correct=false 时走 again 分支（短间隔）。
pub fn schedule_after_review(conn: &Connection, item_id: &str, correct: bool) -> Result<(), String> {
    let (stability, difficulty, last_review): (f64, f64, Option<String>) = conn.query_row(
        "SELECT stability,difficulty,last_review FROM user_reviews WHERE item_id=?1",
        params![item_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).map_err(|e| e.to_string())?;

    let days_elapsed = last_review.as_deref().map(|s| {
        chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
            .or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S"))
            .map(|dt| chrono::Local::now().naive_local().signed_duration_since(dt).num_days().max(0) as u32)
            .unwrap_or(0)
    }).unwrap_or(0);

    let memory = if stability > 0.0 {
        Some(MemoryState { stability: stability as f32, difficulty: difficulty as f32 })
    } else { None };

    let engine = fsrs();
    let states = engine.next_states(memory, DESIRED_RETENTION, days_elapsed).map_err(|e| e.to_string())?;
    let state = if correct { &states.good } else { &states.again };
    let next_stability = state.memory.stability as f64;
    let next_difficulty = state.memory.difficulty as f64;
    let interval = state.interval.max(1.0 / 24.0); // 至少 1 小时
    let due = chrono::Local::now() + chrono::Duration::minutes((interval * 24.0 * 60.0).round() as i64);

    conn.execute(
        "UPDATE user_reviews SET
           stability=?2, difficulty=?3, elapsed_days=?4,
           due_date=?5, last_review=datetime('now'), updated_at=datetime('now')
         WHERE item_id=?1",
        params![item_id, next_stability, next_difficulty, days_elapsed as i64, due.format("%Y-%m-%d %H:%M:%S").to_string()],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

/// 当前处于第几阶段（1-4）：取已解锁的最高阶段
pub fn current_stage(conn: &Connection) -> Result<i32, String> {
    let unlocked = unlocked_stages(conn)?;
    Ok(unlocked.len() as i32)
}

/// 已解锁阶段列表。A1 始终解锁；后续阶段需前一阶段"理解"及以上占比 ≥80%。
pub fn unlocked_stages(conn: &Connection) -> Result<Vec<String>, String> {
    let mut out = vec!["A1".to_string()];
    for i in 1..STAGES.len() {
        let prev = STAGES[i - 1];
        let (total, mastered): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), SUM(CASE WHEN r.mastery >= 2 THEN 1 ELSE 0 END)
             FROM vocab_items v LEFT JOIN user_reviews r ON r.item_id=v.id
             WHERE v.stage=?1",
            params![prev], |r| {
                let t: i64 = r.get(0)?;
                let m: Option<i64> = r.get(1)?;
                Ok((t, m.unwrap_or(0)))
            },
        ).map_err(|e| e.to_string())?;
        if total == 0 { break; }
        let ratio = mastered as f64 / total as f64;
        if ratio >= UNLOCK_THRESHOLD { out.push(STAGES[i].to_string()); }
        else { break; }
    }
    Ok(out)
}

pub fn today_info(conn: &Connection) -> Result<TodayInfo, String> {
    let stage = current_stage(conn)?;
    let unlocked = unlocked_stages(conn)?;
    let ph = unlocked.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let args: Vec<rusqlite::types::Value> = unlocked.iter().map(|s| rusqlite::types::Value::Text(s.clone())).collect();

    // 总进度：理解及以上的条目 / 总条目
    let (total, done): (i64, i64) = conn.query_row(
        "SELECT COUNT(*), SUM(CASE WHEN r.mastery >= 2 THEN 1 ELSE 0 END)
         FROM vocab_items v LEFT JOIN user_reviews r ON r.item_id=v.id",
        [], |r| { let t: i64 = r.get(0)?; let d: Option<i64> = r.get(1)?; Ok((t, d.unwrap_or(0))) },
    ).map_err(|e| e.to_string())?;

    // 到期复习数（在解锁阶段内）
    let sql = format!(
        "SELECT COUNT(*) FROM user_reviews r JOIN vocab_items v ON v.id=r.item_id
         WHERE v.stage IN ({ph}) AND r.due_date <= datetime('now') AND r.rep_count > 0"
    );
    let due: i64 = conn.query_row(&sql, rusqlite::params_from_iter(args.clone()), |r| r.get(0)).unwrap_or(0);

    let daily_limit: i64 = conn.query_row(
        "SELECT value FROM user_settings WHERE key='daily_new_limit'", [],
        |r| r.get::<_,String>(0).and_then(|s| s.parse().map_err(|_| rusqlite::Error::InvalidQuery)),
    ).unwrap_or(20);
    let new_count = daily_limit.min(50);

    // 连续打卡：从 user_settings 读取（由前端每日提交时更新）
    let streak: i64 = conn.query_row(
        "SELECT value FROM user_settings WHERE key='streak'", [],
        |r| r.get::<_,String>(0).and_then(|s| s.parse().map_err(|_| rusqlite::Error::InvalidQuery)),
    ).unwrap_or(0);

    let _ = args; // 已使用
    Ok(TodayInfo {
        stage, stage_total: 4,
        progress: if total > 0 { done as f64 / total as f64 } else { 0.0 },
        due_count: due as i32, new_count: new_count as i32,
        output_count: 0, streak: streak as i32,
        unlocked: format!("{}/4 阶段", stage),
    })
}

/// 读取设置里是否启用了某能力（供未来 AI 库使用）
pub fn setting_bool(conn: &Connection, key: &str, default: bool) -> bool {
    match conn.query_row("SELECT value FROM user_settings WHERE key=?1", params![key], |r| r.get::<_,String>(0)) {
        Ok(v) => matches!(v.to_lowercase().as_str(), "1" | "true" | "yes"),
        Err(_) => default,
    }
}

pub fn setting_json(conn: &Connection, key: &str) -> Option<Value> {
    conn.query_row("SELECT value FROM user_settings WHERE key=?1", params![key], |r| r.get::<_,String>(0))
        .ok().and_then(|s| serde_json::from_str(&s).ok())
}
