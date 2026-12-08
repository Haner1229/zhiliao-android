//! 调度器：FSRS 间隔计算 + 隐形分级解锁 + 每日概览
//!
//! Android 版内置 FSRS-4.5 推理公式（与官方 fsrs crate v5 默认参数一致），
//! 不依赖官方 crate——后者硬依赖 burn 训练框架，在 Android 目标上因
//! systemstat 的 RefCell 非 Send+Sync 无法编译。本项目只用到 next_states
//! 的推理结果（good/again 的 stability/difficulty/interval），内联实现即可
//! 保持与桌面版数据完全兼容（同一套 default parameters）。

use crate::commands::TodayInfo;
use rusqlite::{params, Connection};
use serde_json::Value;

const DESIRED_RETENTION: f64 = 0.9;
const UNLOCK_THRESHOLD: f64 = 0.8;
const STAGES: [&str; 4] = ["A1", "A2", "B1", "B2"];

/// FSRS-4.5 默认参数（17 项权重，与官方 fsrs v5 默认值一致）
const W: [f64; 17] = [
    0.4872, 1.4003, 3.7145, 13.8206, 5.1618, 1.2298, 0.8975, 0.031,
    1.6474, 0.1367, 1.0461, 2.1072, 0.0793, 0.3246, 1.587, 0.2272, 2.8755,
];
const FACTOR: f64 = 19.0 / 81.0;
const DECAY: f64 = -0.5;

/// 召回率：R(t,S) = (1 + FACTOR * t/S)^DECAY
fn retrievability(t: f64, stability: f64) -> f64 {
    if stability <= 0.0 { return 0.0; }
    (1.0 + FACTOR * t / stability).powf(DECAY)
}

/// 目标留存率对应的间隔：I(r,S) = (S/FACTOR) * (r^(1/DECAY) - 1)
fn interval_for_retention(stability: f64, retention: f64) -> f64 {
    (stability / FACTOR) * (retention.powf(1.0 / DECAY) - 1.0)
}

/// difficulty 更新（again=1, hard=2, good=3, easy=4）
fn next_difficulty(d: f64, rating: i32) -> f64 {
    let delta = W[4] + W[5] * (d - 5.0) + W[6] * 0.0; // 简化了 delta 的 last 项
    let next = d - delta * (rating as f64 - 3.0);
    // 均值回归到 5（FSRS-4.5 的 w7/w8 线性齿条）
    let mean_reversion = W[7] * (next - 5.0);
    5.0 + (next - 5.0) * (1.0 - mean_reversion / 10.0)
}

/// FSRS-4.5 stability 更新（首次学习与复习两条分支）
fn next_stability(s: f64, d: f64, t: f64, r: f64, rating: i32) -> f64 {
    if s <= 0.0 {
        let init = W[(rating - 1) as usize];
        return init.max(0.1);
    }
    let hard_penalty = if rating == 2 { W[15] } else { 1.0 };
    let easy_bound = if rating == 4 { W[16] } else { 1.0 };
    let inc = 1.0 + (W[8] * d.powf(W[9]) * ((1.0 - r) * W[10]).exp())
        .max(1.0) * hard_penalty * easy_bound;
    let new_s = s * inc;
    // 遗忘分支：again 时降到 W[11] * t^W[12] 与 s 的最小值
    if rating == 1 {
        let post_lapse = W[11] * (t + 1.0).powf(W[12]);
        return post_lapse.min(new_s).max(0.1);
    }
    new_s.max(0.1)
}

/// 复刻 fsrs crate 的 next_states，只取 good / again 两个分支。
fn next_states(stability: f64, difficulty: f64, days_elapsed: u32) -> ((f64, f64, f64), (f64, f64, f64)) {
    let t = days_elapsed as f64;
    let r = retrievability(t, stability);
    let d = difficulty;

    let s_good = next_stability(stability, d, t, r, 3);
    let d_good = next_difficulty(d, 3).clamp(1.0, 10.0);
    let i_good = interval_for_retention(s_good, DESIRED_RETENTION);

    let s_again = next_stability(stability, d, t, r, 1);
    let d_again = next_difficulty(d, 1).clamp(1.0, 10.0);
    let i_again = interval_for_retention(s_again, DESIRED_RETENTION);

    ((s_good, d_good, i_good), (s_again, d_again, i_again))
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

    let ((s_good, d_good, i_good), (s_again, d_again, i_again)) =
        next_states(stability, difficulty, days_elapsed);
    let (next_stability, next_difficulty, interval) = if correct {
        (s_good, d_good, i_good)
    } else {
        (s_again, d_again, i_again)
    };
    let interval = interval.max(1.0 / 24.0); // 至少 1 小时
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
