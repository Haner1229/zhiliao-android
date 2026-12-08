use crate::db;
use crate::rating::{self, Event, Rating, RatingInput};
use crate::scheduler;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
#[cfg(not(target_os = "android"))]
use std::process::{Child, Command, Stdio};
use tauri::{State, Manager};

/// 当前正在播放的音频子进程；再次点击时先停掉，避免声音叠加。
#[cfg(not(target_os = "android"))]
static SPEAKER: Mutex<Option<Child>> = Mutex::new(None);

/// 音频文件名为 item_id.mp3。Android 上资源已落地到应用私有目录，
/// 桌面版仍在 bundle 资源目录，统一由 platform::media_path 解析。
fn audio_path_for(item_id: &str, app: &tauri::AppHandle) -> Option<String> {
    let name = format!("{}.mp3", item_id);
    crate::platform::media_path(app, "audio", &name)
        .map(|p| p.to_string_lossy().to_string())
}

#[tauri::command]
pub fn get_audio_path(item_id: String, app: tauri::AppHandle) -> Result<Option<String>, String> {
    Ok(audio_path_for(&item_id, &app))
}

/// 把词条音频读成 data URL 返回前端，由 WebView 的 <audio> 播放。
///
/// 这是 Android 上发音的可靠通道：Rust 侧能同时读取私有目录真实文件与
/// asset:// APK 资源；前端拿到 data URL 后直接播放，不依赖 Tauri 事件
/// 权限（core:event:allow-listen）与 asset:// 协议在 WebView 的加载行为。
#[tauri::command]
pub fn get_audio_data_url(item_id: String, app: tauri::AppHandle) -> Result<Option<String>, String> {
    let path = match audio_path_for(&item_id, &app) {
        Some(p) => p,
        None => return Ok(None),
    };
    let p = std::path::PathBuf::from(&path);

    // Android：resolve_resource 返回 asset://localhost/... URI，需 fs 插件读取。
    #[cfg(target_os = "android")]
    let bytes = {
        use tauri_plugin_fs::FsExt;
        app.fs().read(&p).map_err(|e| format!("读取音频资源失败：{}", e))?
    };

    // 桌面：真实文件系统路径。
    #[cfg(not(target_os = "android"))]
    let bytes = std::fs::read(&p).map_err(|e| format!("读取音频文件失败：{}", e))?;

    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(Some(format!("data:audio/mpeg;base64,{}", b64)))
}

/// 计算实际语速。用户选定档位（rate>0）优先；rate<=0 表示自动，按掌握度调速。
pub fn resolve_speak_rate(mastery: i32, rate: f64) -> f64 {
    if rate > 0.0 { return rate; }
    match mastery { 0 => 0.82, 1 => 0.90, _ => 1.0 }
}

/// 播放词条发音。优先播放预生成 mp3；缺失时用系统 TTS 兜底。
/// 桌面：afplay / say；Android：MediaPlayer / TextToSpeech（Kotlin 插件，见 android 目录）。
#[tauri::command]
pub fn speak(item_id: String, text: String, mastery: i32, rate: f64, app: tauri::AppHandle) -> Result<String, String> {
    #[cfg(not(target_os = "android"))]
    if let Ok(mut guard) = SPEAKER.lock() {
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    let rate: f64 = resolve_speak_rate(mastery, rate);
    let audio = audio_path_for(&item_id, &app);

    #[cfg(target_os = "android")]
    {
        // Android 侧由 Kotlin 插件完成播放；Rust 仅负责找到音频路径并下发参数。
        // 插件未就绪时降级为通过前端 WebView 的 speechSynthesis，返回 fallback 由 App.tsx 处理。
        if let Some(path) = audio {
            return crate::android_audio::play_audio(&app, &path, rate);
        }
        return crate::android_audio::play_tts(&app, &text, rate);
    }

    #[cfg(not(target_os = "android"))]
    {
        let mut cmd = if let Some(path) = audio {
            let mut c = Command::new("/usr/bin/afplay");
            c.arg("-r").arg(rate.to_string()).arg("-q").arg("1").arg(path);
            c
        } else {
            let wpm = (150.0 * rate).round() as i32;
            let mut c = Command::new("/usr/bin/say");
            c.arg("-v").arg("Samantha").arg("-r").arg(wpm.to_string()).arg(&text);
            c
        };
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
        let child = cmd.spawn().map_err(|e| format!("播放失败：{}", e))?;
        if let Ok(mut guard) = SPEAKER.lock() { *guard = Some(child); }
        Ok("playing".to_string())
    }
}

/// 返回配图文件的本地绝对路径（供前端 <img> 显示）。
/// 文件名 item_id.webp，放在 resource_dir/resources/images/ 或 resource_dir/images/。
#[tauri::command]
pub fn get_image_path(item_id: String, app: tauri::AppHandle) -> Result<Option<String>, String> {
    // Android 上 bundle 图片是 asset:// URI，不能用 exists() 判断；
    // 直接拼出路径交给前端，加载失败由 <img onError> 兜底显示占位。
    let name = format!("{}.webp", item_id);
    Ok(crate::platform::media_path(&app, "images", &name)
        .map(|p| p.to_string_lossy().to_string()))
}

pub type Db = Mutex<rusqlite::Connection>;

#[derive(Debug, Serialize, Clone)]
pub struct VocabItem {
    pub id: String,
    pub front: String,
    pub back: String,
    pub stage: String,
    #[serde(rename = "type")]
    pub item_type: String,
    pub theme: String,
    pub example: Option<String>,
    pub example_cn: Option<String>,
    pub definition_en: Option<String>,
    pub audio_path: Option<String>,
    pub image_path: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
pub struct ReviewInfo {
    pub item_id: String,
    pub mastery: i32,
    pub mastery_label: String,
    pub cadence: String,
    pub evidence_score: i32,
    pub stability_days: f64,
    pub due_date: String,
    pub queue_status: String,
    pub rep_count: i32,
    pub lapses: i32,
    pub basis: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct TodayInfo {
    pub stage: i32,
    pub stage_total: i32,
    pub progress: f64,
    pub due_count: i32,
    pub new_count: i32,
    pub output_count: i32,
    pub streak: i32,
    pub unlocked: String,
}

fn row_to_item(r: &rusqlite::Row<'_>) -> rusqlite::Result<VocabItem> {
    Ok(VocabItem {
        id: r.get(0)?, front: r.get(1)?, back: r.get(2)?, stage: r.get(3)?,
        item_type: r.get(4)?, theme: r.get(5)?,
        example: r.get(6)?, example_cn: r.get(7)?, definition_en: r.get(8)?,
        audio_path: r.get(9)?, image_path: r.get(10)?,
    })
}

const ITEM_COLS: &str = "id,front,back,stage,type,theme,example,example_cn,definition_en,audio_path,image_path";

#[tauri::command]
pub fn get_today(db: State<'_, Db>) -> Result<TodayInfo, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    scheduler::today_info(&conn)
}

/// 学习队列查询。默认所有词（含同族派生词）各自独立入队；
/// 只有用户显式把 family_dedupe 设为 "1" 时才按族合并。
pub fn due_items(conn: &rusqlite::Connection, limit: i32) -> Result<Vec<VocabItem>, String> {
    let unlocked = scheduler::unlocked_stages(conn)?;
    let placeholders = unlocked.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    // 按族合并时多取一些候选，过滤后仍尽量凑满 limit；SQL 只做排序，去重在内存完成。
    let dedupe = db::get_setting(conn, "family_dedupe").as_deref() == Some("1");
    let fetch = if dedupe { limit * 6 } else { limit };
    let sql = format!(
        "SELECT {cols}, v.family_id FROM vocab_items v
         WHERE stage IN ({ph})
           AND NOT EXISTS (SELECT 1 FROM user_reviews r WHERE r.item_id=v.id AND r.due_date > datetime('now'))
         ORDER BY CASE v.stage WHEN 'A1' THEN 1 WHEN 'A2' THEN 2 WHEN 'B1' THEN 3 ELSE 4 END, v.id
         LIMIT ?",
        cols = ITEM_COLS, ph = placeholders
    );
    let values: Vec<rusqlite::types::Value> = unlocked.into_iter()
        .map(|s| rusqlite::types::Value::Text(s)).chain(std::iter::once(rusqlite::types::Value::Integer(fetch as i64)))
        .collect();
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let mut rows = stmt.query(rusqlite::params_from_iter(values)).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    while let Some(r) = rows.next().map_err(|e| e.to_string())? {
        let family_id: String = r.get(11).unwrap_or_default();
        if dedupe && !family_id.is_empty() && !seen.insert(family_id) { continue; }
        out.push(row_to_item(r).map_err(|e| e.to_string())?);
        if out.len() as i32 >= limit { break; }
    }
    Ok(out)
}

#[tauri::command]
pub fn get_due_items(limit: i32, db: State<'_, Db>) -> Result<Vec<VocabItem>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    due_items(&conn, limit)
}

/// 词族卡：返回某词同族的成员、headword 与各成员评级，供学习页展开派生形式。
#[derive(Debug, Serialize, Clone)]
pub struct FamilyMember {
    pub id: String,
    pub front: String,
    pub back: String,
    pub stage: String,
    pub item_type: String,
    pub mastery: i32,
    pub is_headword: bool,
}

#[derive(Debug, Serialize, Clone)]
pub struct FamilyInfo {
    pub family_id: String,
    pub members: Vec<FamilyMember>,
}

/// 从词族成员中挑 headword：阶段靠前优先，其次类型是 word 优先，最后 front 字典序。
pub fn pick_headword(members: &[FamilyMember]) -> Option<usize> {
    fn stage_rank(s: &str) -> i32 { match s { "A1" => 1, "A2" => 2, "B1" => 3, _ => 4 } }
    members.iter().enumerate().min_by(|(_, a), (_, b)| {
        stage_rank(&a.stage).cmp(&stage_rank(&b.stage))
            .then_with(|| (a.item_type == "word").cmp(&(b.item_type == "word")).reverse())
            .then_with(|| a.front.cmp(&b.front))
    }).map(|(i, _)| i)
}

#[tauri::command]
pub fn get_family(item_id: String, db: State<'_, Db>) -> Result<FamilyInfo, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let family_id: String = conn.query_row(
        "SELECT family_id FROM vocab_items WHERE id=?1", params![item_id], |r| r.get(0)
    ).map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare(
        "SELECT v.id, v.front, v.back, v.stage, v.type, COALESCE(r.mastery,0)
         FROM vocab_items v LEFT JOIN user_reviews r ON r.item_id=v.id
         WHERE v.family_id=?1
         ORDER BY CASE v.stage WHEN 'A1' THEN 1 WHEN 'A2' THEN 2 WHEN 'B1' THEN 3 ELSE 4 END, v.id"
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![family_id], |r| Ok((
        r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?,
        r.get::<_,String>(3)?, r.get::<_,String>(4)?, r.get::<_,i32>(5)?,
    ))).map_err(|e| e.to_string())?;
    let mut members: Vec<FamilyMember> = rows.filter_map(|r| r.ok()).map(|(id, front, back, stage, item_type, mastery)| {
        FamilyMember { id, front, back, stage, item_type, mastery, is_headword: false }
    }).collect();
    if let Some(h) = pick_headword(&members) { members[h].is_headword = true; }
    Ok(FamilyInfo { family_id, members })
}

#[tauri::command]
pub fn submit_binary(item_id: String, answer: String, db: State<'_, Db>) -> Result<ReviewInfo, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    submit_binary_at(&conn, &item_id, &answer)
}

/// 二元提交的纯逻辑（不含 Tauri State），便于单元测试直接验证撤销闭环。
pub fn submit_binary_at(conn: &rusqlite::Connection, item_id: &str, answer: &str) -> Result<ReviewInfo, String> {
    save_undo_snapshot(conn, item_id)?;
    // 二元输入只设定队列状态，不写评级；选"认识"记 +10 证据分
    let queue = if answer == "认识" { "learning" } else { "new" };
    let score = if answer == "认识" { 10 } else { 0 };
    conn.execute(
        "INSERT INTO user_reviews(item_id,queue_status,evidence_score,updated_at)
         VALUES(?1,?2,?3,datetime('now'))
         ON CONFLICT(item_id) DO UPDATE SET
           queue_status=excluded.queue_status,
           evidence_score=MIN(100, evidence_score+?3),
           updated_at=datetime('now')",
        params![item_id, queue, score],
    ).map_err(|e| e.to_string())?;
    if answer == "认识" { apply_event(conn, item_id, Event::BinaryFamiliar)?; }
    review_info(conn, item_id)
}

/// 提交二元判断前，把 user_reviews 该行原样存入撤销快照。
/// 首次接触（无记录）也存一行 existed=0，撤销时直接删掉误建的记录。
fn save_undo_snapshot(conn: &rusqlite::Connection, item_id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM review_undo WHERE item_id=?1", params![item_id])
        .map_err(|e| e.to_string())?;
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM user_reviews WHERE item_id=?1", params![item_id], |r| r.get(0)
    ).map_err(|e| e.to_string())?;
    if exists > 0 {
        conn.execute(
            "INSERT INTO review_undo
              (item_id,existed,stability,difficulty,elapsed_days,due_date,last_review,lapses,
               rep_count,evidence_score,correct_sessions,has_output_record,last_correct_date,
               queue_status,mastery,pending_upgrade,updated_at)
             SELECT item_id,1,stability,difficulty,elapsed_days,due_date,last_review,lapses,
               rep_count,evidence_score,correct_sessions,has_output_record,last_correct_date,
               queue_status,mastery,pending_upgrade,updated_at
             FROM user_reviews WHERE item_id=?1",
            params![item_id],
        ).map_err(|e| e.to_string())?;
    } else {
        conn.execute("INSERT INTO review_undo(item_id,existed) VALUES(?1,0)", params![item_id])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 撤销最近一次二元判断：用快照精确还原 user_reviews（含证据分、稳定性、FSRS 日期、评级）。
/// 返回还原后的 ReviewInfo；若该词此前从未学习过，返回 None。
#[tauri::command]
pub fn undo_binary(item_id: String, db: State<'_, Db>) -> Result<Option<ReviewInfo>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    undo_binary_at(&conn, &item_id)
}

/// 撤销的纯逻辑（不含 Tauri State），便于单元测试验证快照回滚。
pub fn undo_binary_at(conn: &rusqlite::Connection, item_id: &str) -> Result<Option<ReviewInfo>, String> {
    let existed: i64 = match conn.query_row(
        "SELECT existed FROM review_undo WHERE item_id=?1", params![item_id], |r| r.get(0)
    ) {
        Ok(v) => v,
        // 没有快照说明不是刚提交的可撤销状态，直接视为无操作
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            let exists: i64 = conn.query_row(
                "SELECT COUNT(*) FROM user_reviews WHERE item_id=?1", params![item_id], |r| r.get(0)
            ).unwrap_or(0);
            return if exists > 0 { review_info(conn, item_id).map(Some) } else { Ok(None) };
        }
        Err(e) => return Err(e.to_string()),
    };
    conn.execute("DELETE FROM user_reviews WHERE item_id=?1", params![item_id])
        .map_err(|e| e.to_string())?;
    if existed == 1 {
        conn.execute(
            "INSERT INTO user_reviews
              (item_id,stability,difficulty,elapsed_days,due_date,last_review,lapses,
               rep_count,evidence_score,correct_sessions,has_output_record,last_correct_date,
               queue_status,mastery,pending_upgrade,updated_at)
             SELECT item_id,stability,difficulty,elapsed_days,due_date,last_review,lapses,
               rep_count,evidence_score,correct_sessions,has_output_record,last_correct_date,
               queue_status,mastery,pending_upgrade,updated_at
             FROM review_undo WHERE item_id=?1",
            params![item_id],
        ).map_err(|e| e.to_string())?;
    }
    conn.execute("DELETE FROM review_undo WHERE item_id=?1", params![item_id])
        .map_err(|e| e.to_string())?;
    let restored: i64 = conn.query_row(
        "SELECT COUNT(*) FROM user_reviews WHERE item_id=?1", params![item_id], |r| r.get(0)
    ).unwrap_or(0);
    if restored > 0 { review_info(conn, item_id).map(Some) } else { Ok(None) }
}

#[tauri::command]
pub fn record_event(item_id: String, event_type: String, correct: bool, db: State<'_, Db>) -> Result<ReviewInfo, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let ev = match (event_type.as_str(), correct) {
        ("cloze", true) => Some(Event::ClozeCorrect),
        ("definition", true) => Some(Event::DefMatchCorrect),
        ("context", true) => Some(Event::ContextCorrect),
        ("output", true) => Some(Event::OutputUsed),
        ("review", true) => Some(Event::ReviewCorrect),
        (_, false) => Some(Event::Forgot),
        _ => None,
    };
    if let Some(e) = ev { apply_event(&conn, &item_id, e)?; }
    if !correct {
        conn.execute(
            "INSERT INTO error_log(item_id,error_type,correct_answer,created_at) VALUES(?1,?2,'',datetime('now'))",
            params![item_id, event_type],
        ).ok();
    }
    review_info(&conn, &item_id)
}

fn apply_event(conn: &rusqlite::Connection, item_id: &str, ev: Event) -> Result<(), String> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    // 更新证据分
    conn.execute(
        "INSERT INTO user_reviews(item_id,evidence_score,updated_at) VALUES(?1,?2,datetime('now'))
         ON CONFLICT(item_id) DO UPDATE SET
           evidence_score=MAX(0, MIN(100, evidence_score+?2)), updated_at=datetime('now')",
        params![item_id, ev.score()],
    ).map_err(|e| e.to_string())?;

    match ev {
        Event::Forgot => {
            // 遗忘：稳定性降至 1/3，lapses+1，立即降级，pending 清零，不清零历史
            conn.execute(
                "UPDATE user_reviews SET
                   stability=MAX(0,stability/3.0), lapses=lapses+1,
                   queue_status='learning', pending_upgrade=0,
                   due_date=datetime('now'), updated_at=datetime('now')
                 WHERE item_id=?1", params![item_id],
            ).map_err(|e| e.to_string())?;
        }
        _ => {
            // 正确提取：跨日期才计入 correct_sessions（同一天不重复计）
            conn.execute(
                "UPDATE user_reviews SET
                   correct_sessions = correct_sessions + CASE WHEN last_correct_date IS NULL OR last_correct_date <> ?2 THEN 1 ELSE 0 END,
                   last_correct_date=?2,
                   rep_count=rep_count+1,
                   has_output_record = CASE WHEN ?3='output_used' THEN 1 ELSE has_output_record END,
                   updated_at=datetime('now')
                 WHERE item_id=?1",
                params![item_id, today, ev.key()],
            ).map_err(|e| e.to_string())?;
        }
    }
    // 重算评级
    recompute_rating(conn, item_id)?;
    // 用 fsrs 更新稳定性与下次日期
    scheduler::schedule_after_review(conn, item_id, ev.score() >= 0)?;
    Ok(())
}

pub fn recompute_rating(conn: &rusqlite::Connection, item_id: &str) -> Result<Rating, String> {
    let (score, stability, sessions, output_rec, pending, current): (i32,f64,i32,i32,i32,i32) = conn.query_row(
        "SELECT evidence_score,stability,correct_sessions,has_output_record,pending_upgrade,mastery FROM user_reviews WHERE item_id=?1",
        params![item_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)),
    ).map_err(|e| e.to_string())?;
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let input = RatingInput {
        evidence_score: score, stability_days: stability, correct_sessions: sessions,
        has_output_record: output_rec > 0, last_correct_date: None, today, pending_upgrade: pending,
    };
    let (new_rating, new_pending, _) = rating::recompute(&input, Rating::from_i32(current));
    conn.execute(
        "UPDATE user_reviews SET mastery=?2, pending_upgrade=?3, updated_at=datetime('now') WHERE item_id=?1",
        params![item_id, new_rating as i32, new_pending],
    ).map_err(|e| e.to_string())?;
    Ok(new_rating)
}

fn review_info(conn: &rusqlite::Connection, item_id: &str) -> Result<ReviewInfo, String> {
    let (mastery, score, stability, due, queue, reps, lapses): (i32,i32,f64,String,String,i32,i32) = conn.query_row(
        "SELECT mastery,evidence_score,stability,due_date,queue_status,rep_count,lapses FROM user_reviews WHERE item_id=?1",
        params![item_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?)),
    ).map_err(|e| e.to_string())?;
    let rt = Rating::from_i32(mastery);
    let basis = format!("{} 次正确提取 · 稳定性 {:.1} 天 · 证据分 {}", reps.max(0), stability, score);
    Ok(ReviewInfo {
        item_id: item_id.into(), mastery, mastery_label: rt.label().into(),
        cadence: rating::cadence_hint(rt).into(), evidence_score: score,
        stability_days: stability, due_date: due, queue_status: queue,
        rep_count: reps, lapses, basis,
    })
}

#[tauri::command]
pub fn get_rating(item_id: String, db: State<'_, Db>) -> Result<Option<ReviewInfo>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let exists: i64 = conn.query_row("SELECT COUNT(*) FROM user_reviews WHERE item_id=?1", params![item_id], |r| r.get(0)).unwrap_or(0);
    if exists == 0 { return Ok(None); }
    review_info(&conn, &item_id).map(Some)
}

#[derive(Debug, Deserialize)]
pub struct SettingPayload { pub key: String, pub value: String }

#[tauri::command]
pub fn get_settings(db: State<'_, Db>) -> Result<serde_json::Value, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let mut map = serde_json::Map::new();
    let mut stmt = conn.prepare("SELECT key,value FROM user_settings").map_err(|e| e.to_string())?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?))).map_err(|e| e.to_string())?;
    for row in rows.flatten() { map.insert(row.0, serde_json::Value::String(row.1)); }
    Ok(serde_json::Value::Object(map))
}

#[tauri::command]
pub fn set_setting(payload: SettingPayload, db: State<'_, Db>) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    db::set_setting(&conn, &payload.key, &payload.value)
}

/// 外观偏好：auto / light / dark，持久化到本机设置表。
#[tauri::command]
pub fn get_appearance(db: State<'_, Db>) -> String {
    let conn = db.lock().unwrap();
    match db::get_setting(&conn, "appearance").as_deref() {
        Some("light") => "light".to_string(),
        Some("dark") => "dark".to_string(),
        _ => "auto".to_string(),
    }
}

#[tauri::command]
pub fn set_appearance(mode: String, db: State<'_, Db>) -> Result<(), String> {
    let mode = match mode.as_str() { "light" | "dark" | "auto" => mode.as_str(), _ => "auto" };
    let conn = db.lock().map_err(|e| e.to_string())?;
    db::set_setting(&conn, "appearance", mode)
}

#[tauri::command]
pub fn search_vocab(q: String, limit: i32, db: State<'_, Db>) -> Result<Vec<VocabItem>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let pat = format!("%{}%", q);
    let mut stmt = conn.prepare(
        &format!("SELECT {ITEM_COLS} FROM vocab_items WHERE front LIKE ?1 OR back LIKE ?1 LIMIT ?2")
    ).map_err(|e| e.to_string())?;
    let mut rows = stmt.query(params![pat, limit]).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    while let Some(r) = rows.next().map_err(|e| e.to_string())? { out.push(row_to_item(r).map_err(|e| e.to_string())?); }
    Ok(out)
}

#[cfg(test)]
mod undo_tests {
    use super::*;

    fn mem_db() -> rusqlite::Connection {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(db::SCHEMA).unwrap();
        c.execute(
            "INSERT INTO vocab_items(id,front,back,stage,type,theme)
             VALUES('t1','apple','苹果','A1','word','食物与饮料')", [],
        ).unwrap();
        c
    }

    fn snapshot(c: &rusqlite::Connection) -> (f64, i32, i32, i32, String) {
        c.query_row(
            "SELECT stability,evidence_score,mastery,rep_count,due_date FROM user_reviews WHERE item_id='t1'",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        ).unwrap()
    }

    #[test]
    fn undo_first_contact_removes_record() {
        let c = mem_db();
        let submitted = submit_binary_at(&c, "t1", "认识").unwrap();
        assert_eq!(submitted.evidence_score, 20); // 队列 +10，BinaryFamiliar +10
        let restored = undo_binary_at(&c, "t1").unwrap();
        assert!(restored.is_none(), "首次接触撤销后应回到无记录状态");
        let n: i64 = c.query_row("SELECT COUNT(*) FROM user_reviews WHERE item_id='t1'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        let snaps: i64 = c.query_row("SELECT COUNT(*) FROM review_undo WHERE item_id='t1'", [], |r| r.get(0)).unwrap();
        assert_eq!(snaps, 0, "撤销后快照应被清理，避免重复撤销");
    }

    #[test]
    fn undo_restores_existing_review_exactly() {
        let c = mem_db();
        submit_binary_at(&c, "t1", "陌生").unwrap();
        c.execute(
            "UPDATE user_reviews SET evidence_score=42, stability=9.5, mastery=2, rep_count=7 WHERE item_id='t1'",
            [],
        ).unwrap();
        let before = snapshot(&c);

        submit_binary_at(&c, "t1", "认识").unwrap(); // 误点
        let after_wrong = snapshot(&c);
        assert_ne!(after_wrong.1, before.1, "误点应确实污染证据分");

        let restored = undo_binary_at(&c, "t1").unwrap().unwrap();
        let after_undo = snapshot(&c);
        assert_eq!(after_undo, before, "撤销应精确还原证据分、稳定性、评级、复习次数与到期日");
        assert_eq!(restored.evidence_score, before.1);
    }
}

#[cfg(test)]
mod speak_rate_tests {
    use super::resolve_speak_rate;

    #[test]
    fn auto_rate_follows_mastery() {
        assert_eq!(resolve_speak_rate(0, 0.0), 0.82);
        assert_eq!(resolve_speak_rate(1, 0.0), 0.90);
        assert_eq!(resolve_speak_rate(2, 0.0), 1.0);
        assert_eq!(resolve_speak_rate(3, 0.0), 1.0);
    }

    #[test]
    fn explicit_rate_overrides_mastery() {
        for v in [0.75, 1.0, 1.25] {
            assert_eq!(resolve_speak_rate(0, v), v);
            assert_eq!(resolve_speak_rate(3, v), v);
        }
    }
}

#[cfg(test)]
mod due_queue_tests {
    use super::due_items;
    use rusqlite::params;

    fn seed_family(conn: &rusqlite::Connection) {
        conn.execute_batch(crate::db::SCHEMA).unwrap();
        for (id, front, fam) in [
            ("a", "achieve", "fam-achieve"),
            ("b", "achievement", "fam-achieve"),
            ("c", "achievable", "fam-achieve"),
            ("d", "banana", ""),
        ] {
            conn.execute(
                "INSERT INTO vocab_items(id,front,back,stage,type,theme,family_id)
                 VALUES(?1,?2,'释义','A1','word','test',?3)",
                params![id, front, fam],
            ).unwrap();
        }
    }

    #[test]
    fn default_queue_includes_every_family_member() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        seed_family(&conn);
        // 全新用户：user_settings 里没有 family_dedupe 键
        let items = due_items(&conn, 20).unwrap();
        let fronts: Vec<&str> = items.iter().map(|i| i.front.as_str()).collect();
        assert_eq!(fronts, vec!["achieve", "achievement", "achievable", "banana"]);
    }

    #[test]
    fn explicit_zero_also_includes_every_member() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        seed_family(&conn);
        crate::db::set_setting(&conn, "family_dedupe", "0").unwrap();
        let items = due_items(&conn, 20).unwrap();
        assert_eq!(items.len(), 4);
    }

    #[test]
    fn explicit_one_still_merges_family() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        seed_family(&conn);
        crate::db::set_setting(&conn, "family_dedupe", "1").unwrap();
        let items = due_items(&conn, 20).unwrap();
        let fronts: Vec<&str> = items.iter().map(|i| i.front.as_str()).collect();
        assert_eq!(fronts, vec!["achieve", "banana"]);
    }
}

#[cfg(test)]
mod family_tests {
    use super::{pick_headword, FamilyMember};

    fn m(id: &str, front: &str, stage: &str, typ: &str) -> FamilyMember {
        FamilyMember { id: id.into(), front: front.into(), back: String::new(),
            stage: stage.into(), item_type: typ.into(), mastery: 0, is_headword: false }
    }

    #[test]
    fn headword_prefers_earlier_stage() {
        let ms = vec![m("b","achievement","B1","word"), m("a","achieve","A2","word")];
        assert_eq!(pick_headword(&ms), Some(1));
    }

    #[test]
    fn headword_prefers_word_over_phrase_at_same_stage() {
        let ms = vec![m("p","to achieve","B1","phrase"), m("w","achieve","B1","word")];
        assert_eq!(pick_headword(&ms), Some(1));
    }

    #[test]
    fn headword_empty_is_none() {
        assert_eq!(pick_headword(&[]), None);
    }
}

#[cfg(test)]
mod perf_tests {
    use rusqlite::params;
    use std::time::Instant;

    #[test]
    fn due_query_2968_items_under_2s_for_100_runs() {
        let mut c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(crate::db::SCHEMA).unwrap();
        let tx = c.transaction().unwrap();
        for i in 0..2968 {
            let stage = match i % 4 { 0 => "A1", 1 => "A2", 2 => "B1", _ => "B2" };
            tx.execute(
                "INSERT INTO vocab_items(id,front,back,stage,type,theme,family_id) VALUES(?1,?2,?3,?4,'word','perf',?5)",
                params![format!("p-{}", i), format!("w{}", i), format!("词{}", i), stage, format!("fam-{}", i % 1903)],
            ).unwrap();
        }
        tx.commit().unwrap();
        let start = Instant::now();
        for _ in 0..100 {
            let mut stmt = c.prepare(
                "SELECT id,front,back,stage,type,theme,COALESCE(example,''),COALESCE(example_cn,''),COALESCE(definition_en,''),COALESCE(audio_path,''),COALESCE(image_path,''),family_id
                 FROM vocab_items v WHERE stage IN ('A1','A2')
                 AND NOT EXISTS (SELECT 1 FROM user_reviews r WHERE r.item_id=v.id AND r.due_date > datetime('now'))
                 ORDER BY CASE v.stage WHEN 'A1' THEN 1 ELSE 2 END, v.id LIMIT 120"
            ).unwrap();
            let rows = stmt.query_map([], |r| r.get::<_, String>(11)).unwrap();
            let mut seen = std::collections::HashSet::new();
            let mut n = 0;
            for f in rows.flatten() {
                if !f.is_empty() && !seen.insert(f) { continue; }
                n += 1;
                if n >= 20 { break; }
            }
            assert_eq!(n, 20);
        }
        let elapsed = start.elapsed();
        assert!(elapsed.as_secs_f64() < 2.0, "100 次查询+去重耗时 {:?} 超过 2 秒", elapsed);
    }
}
