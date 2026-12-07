//! 阅读/输出模式的 Tauri 命令。
use crate::content::{self, OutputEvaluation, ReadingPassage};
use crate::db;
use crate::commands::Db;
use rusqlite::params;
use std::collections::HashSet;
use tauri::State;

/// 内容模式：local=本地内容包优先（默认，零网络零 AI）；ai=AI 增强，失败回退本地。
/// 读取设置，缺省 local。
fn content_mode(conn: &rusqlite::Connection) -> String {
    db::get_setting(conn, "content_mode").unwrap_or_else(|| "local".to_string())
}

#[tauri::command]
pub async fn get_reading(theme: Option<String>, use_ai: Option<bool>, db: State<'_, Db>) -> Result<ReadingPassage, String> {
    // ① 短锁：读取内容模式、自适应参数、已掌握词、AI 配置快照
    let (mode, max_new, mastered, cfg) = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        let mode = content_mode(&conn);
        let stage = crate::scheduler::current_stage(&conn).unwrap_or(1);
        let max_new = crate::adaptive::new_word_budget(stage);
        let mastered: Vec<String> = conn.prepare(
            "SELECT v.front FROM vocab_items v JOIN user_reviews r ON r.item_id=v.id WHERE r.mastery>=2 LIMIT 40"
        ).map(|mut s| {
            s.query_map([], |r| r.get(0)).map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
        }).unwrap_or_default();
        // use_ai 显式参数优先；否则按内容模式决定
        let want_ai = use_ai.unwrap_or(mode == "ai");
        let cfg = if want_ai { crate::ai_router::prepare(&conn, "generate").ok().flatten() } else { None };
        (mode, max_new, mastered, cfg)
    }; // guard 已释放

    // ② AI 模式：线程池网络调用；成功回写本地缓存，失败降级内容包
    let mut notice = None;
    if let Some(cfg) = cfg {
        let topic = theme.clone().unwrap_or_else(|| "daily life".to_string());
        let log_cfg = cfg.clone();
        let cache_key = topic.clone();
        let ai_result = tauri::async_runtime::spawn_blocking(move ||
            content::generate_reading_ai(&cfg, &topic, &mastered)).await;
        match ai_result {
            Ok(Ok(mut p)) => {
                if let Ok(conn) = db.lock() {
                    content::annotate_words(&conn, &mut p);
                    crate::ai_router::log_call(&conn, Some(&log_cfg.id), "generate", 0, true, None);
                    // 回写缓存：AI 生成内容沉淀为个人化内容库
                    let payload = serde_json::to_string(&p).unwrap_or_default();
                    conn.execute(
                        "INSERT INTO ai_content_cache(id,kind,payload,theme,last_used_at)
                         VALUES(?1,'reading',?2,?3,datetime('now'))
                         ON CONFLICT(id) DO UPDATE SET payload=excluded.payload,last_used_at=datetime('now')",
                        params![format!("reading-{}", cache_key), payload, cache_key],
                    ).ok();
                }
                return Ok(p);
            }
            Ok(Err(e)) => {
                notice = Some(format!("AI 生成失败（{}），已用本地内容库。", e.message()));
                if let Ok(conn) = db.lock() {
                    crate::ai_router::log_call(&conn, Some(&log_cfg.id), "generate", 0, false, Some(e.kind()));
                }
            }
            Err(e) => {
                notice = Some(format!("AI 生成任务被中断（{}），已用本地内容库。", e));
            }
        }
    } else if mode == "ai" {
        notice = Some("未配置或启用 AI 服务商，已用本地内容库。".to_string());
    }

    // ③ 本地降级：优先内容包（句子来自审定词库），包缺失时回退到词库拼句
    let conn = db.lock().map_err(|e| e.to_string())?;
    let mut p = crate::content_pack::reading_from_pack(&conn, theme.as_deref())
        .unwrap_or_else(|| content::generate_reading_local(&conn, theme.as_deref(), max_new)
            .unwrap_or_else(|_| ReadingPassage {
                title: "今日短文".to_string(), sentences: vec![], source: "local".to_string(), notice: None,
            }));
    p.notice = notice;
    Ok(p)
}

/// 点词查询：返回词条释义，供阅读页查词卡片使用。
#[tauri::command]
pub fn lookup_word(q: String, db: State<'_, Db>) -> Result<Option<serde_json::Value>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let r = conn.query_row(
        "SELECT front,back,definition_en,example,example_cn,type,theme FROM vocab_items WHERE lower(front)=lower(?1) LIMIT 1",
        params![q],
        |r| Ok(serde_json::json!({
            "front": r.get::<_,String>(0)?, "back": r.get::<_,String>(1)?,
            "definition_en": r.get::<_,String>(2)?, "example": r.get::<_,String>(3)?,
            "example_cn": r.get::<_,String>(4)?, "type": r.get::<_,String>(5)?,
            "theme": r.get::<_,String>(6)?,
        })),
    );
    match r { Ok(v) => Ok(Some(v)), Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None), Err(e) => Err(e.to_string()) }
}

#[tauri::command]
pub async fn evaluate_output(situation: String, sentence: String, use_ai: Option<bool>, db: State<'_, Db>) -> Result<OutputEvaluation, String> {
    let (mode, cfg) = {
        let conn = db.lock().map_err(|e| e.to_string())?;
        let mode = content_mode(&conn);
        let want_ai = use_ai.unwrap_or(mode == "ai");
        let cfg = if want_ai { crate::ai_router::prepare(&conn, "evaluate").ok().flatten() } else { None };
        (mode, cfg)
    };
    let mut notice = None;
    if let Some(cfg) = cfg {
        let log_cfg = cfg.clone();
        let ai_situation = situation.clone();
        let ai_sentence = sentence.clone();
        let result = tauri::async_runtime::spawn_blocking(move ||
            content::evaluate_ai(&cfg, &ai_situation, &ai_sentence)).await;
        match result {
            Ok(Ok(mut ev)) => {
                if let Ok(conn) = db.lock() {
                    crate::ai_router::log_call(&conn, Some(&log_cfg.id), "evaluate", 0, true, None);
                    let payload = serde_json::to_string(&ev).unwrap_or_default();
                    conn.execute(
                        "INSERT INTO ai_content_cache(id,kind,payload,theme,last_used_at)
                         VALUES(?1,'evaluation',?2,?3,datetime('now'))
                         ON CONFLICT(id) DO UPDATE SET payload=excluded.payload,last_used_at=datetime('now')",
                        params![format!("eval-{}", situation), payload, situation],
                    ).ok();
                }
                return Ok(ev);
            }
            Ok(Err(e)) => {
                notice = Some(format!("AI 评分失败（{}），已用本地词块评分。", e.message()));
                if let Ok(conn) = db.lock() {
                    crate::ai_router::log_call(&conn, Some(&log_cfg.id), "evaluate", 0, false, Some(e.kind()));
                }
            }
            Err(e) => notice = Some(format!("AI 评分任务被中断（{}），已用本地词块评分。", e)),
        }
    } else if mode == "ai" {
        notice = Some("未配置或启用 AI 服务商，已用本地规则评分。".to_string());
    }
    let conn = db.lock().map_err(|e| e.to_string())?;
    let mut ev = crate::content_pack::evaluate_with_pack(&conn, &sentence);
    ev.notice = notice;
    Ok(ev)
}

#[tauri::command]
pub fn save_output(sentence: String, situation: String, used_words: Vec<String>, db: State<'_, Db>) -> Result<String, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    content::save_sentence(&conn, &sentence, &situation, &used_words)
}

#[tauri::command]
pub fn due_sentences(limit: Option<i32>, db: State<'_, Db>) -> Result<Vec<(String,String,String)>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    content::due_sentences(&conn, limit.unwrap_or(10))
}

/// 错误日志：答错时记录，供难点模式取用。
#[tauri::command]
pub fn log_error(item_id: String, error_type: String, db: State<'_, Db>) -> Result<(), String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO error_log(item_id,error_type,created_at) VALUES(?1,?2,datetime('now'))",
        params![item_id, error_type],
    ).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn top_difficult(limit: Option<i32>, db: State<'_, Db>) -> Result<Vec<(String,String,i32)>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn.prepare(
        "SELECT e.item_id, v.front, COUNT(*) AS n FROM error_log e JOIN vocab_items v ON v.id=e.item_id
         GROUP BY e.item_id ORDER BY n DESC LIMIT ?1"
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![limit.unwrap_or(10)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows { out.push(r.map_err(|e| e.to_string())?); }
    Ok(out)
}

/// 把例句中目标词挖空，用作英文释义过于笼统时的替代线索。
fn blank_in_example(example: &str, front: &str) -> String {
    let lower = example.to_lowercase();
    let needle = front.to_lowercase();
    let idx = lower.find(&needle).or_else(|| {
        lower.find(needle.split_whitespace().next().unwrap_or(&needle))
    });
    match idx {
        Some(i) => {
            let len = if lower[i..].starts_with(&needle) { front.len() }
                      else { needle.split_whitespace().next().map(|w| w.len()).unwrap_or(front.len()) };
            format!("{}_____{}", &example[..i], &example[(i + len)..])
        }
        None => example.to_string(),
    }
}

/// 英文释义选择题：从词库抽 4 个不同词条，避免只出现 1 个选项。
/// 部分词条的 definition_en 是笼统模板（多条共用同一句），此时改用挖空例句作为线索。
#[tauri::command]
pub fn definition_quiz(item_id: String, db: State<'_, Db>) -> Result<serde_json::Value, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    build_definition_quiz(&conn, &item_id)
}

fn build_definition_quiz(conn: &rusqlite::Connection, item_id: &str) -> Result<serde_json::Value, String> {
    let (front, back, definition, example, stage, typ): (String, String, Option<String>, String, String, String) = conn.query_row(
        "SELECT front,back,definition_en,COALESCE(example,''),stage,type FROM vocab_items WHERE id=?1",
        params![item_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
    ).map_err(|e| e.to_string())?;

    let definition = definition.unwrap_or_default().trim().to_string();
    let dup: i64 = if definition.is_empty() { 99 } else {
        conn.query_row(
            "SELECT COUNT(*) FROM vocab_items WHERE lower(definition_en)=lower(?1)",
            params![&definition], |r| r.get(0),
        ).unwrap_or(99)
    };
    // 释义足够具体且不是多条共用，才用作题干；否则用例句挖空，保证题目可解。
    let (prompt, prompt_kind) = if definition.len() >= 12 && dup <= 1 {
        (definition.clone(), "definition")
    } else {
        (blank_in_example(&example, &front), "example")
    };

    let mut picked: Vec<String> = vec![front.clone()];
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(front.to_lowercase());
    // 优先同类同阶段，逐级放宽，保证尽可能凑满 4 个不同选项
    let queries: Vec<(&str, Vec<rusqlite::types::Value>)> = vec![
        ("SELECT DISTINCT front FROM vocab_items WHERE lower(front)!=lower(?1) AND type=?2 AND stage=?3 ORDER BY RANDOM() LIMIT 8",
         vec![front.clone().into(), typ.clone().into(), stage.clone().into()]),
        ("SELECT DISTINCT front FROM vocab_items WHERE lower(front)!=lower(?1) AND stage=?2 ORDER BY RANDOM() LIMIT 8",
         vec![front.clone().into(), stage.clone().into()]),
        ("SELECT DISTINCT front FROM vocab_items WHERE lower(front)!=lower(?1) ORDER BY RANDOM() LIMIT 12",
         vec![front.clone().into()]),
    ];
    for (sql, values) in queries {
        if picked.len() >= 4 { break; }
        let result = conn.prepare(sql).and_then(|mut s| {
            s.query_map(rusqlite::params_from_iter(values.iter()), |r| r.get::<_, String>(0))
                .map(|rows| rows.filter_map(|r| r.ok()).collect::<Vec<_>>())
        });
        if let Ok(rows) = result {
            for w in rows {
                if seen.insert(w.to_lowercase()) { picked.push(w); }
                if picked.len() >= 4 { break; }
            }
        }
    }
    // SQLite 随机数打乱，避免总是正确答案排第一
    for i in (1..picked.len()).rev() {
        let j: usize = conn.query_row("SELECT ABS(RANDOM())%?1", params![(i + 1) as i64], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize;
        picked.swap(i, j);
    }
    let answer = picked.iter().position(|x| x == &front).unwrap_or(0) as i32;
    Ok(serde_json::json!({
        "prompt": prompt, "prompt_kind": prompt_kind, "options": picked,
        "answer": answer, "meaning": back, "example": example
    }))
}

/// 语境选词题：把审定例句里的目标词挖空，从词库抽 4 个词块选出正确的一个。
/// 答案来自例句本身，唯一客观——不再用「词条 theme」当场景答案（同一句话可属多个场景，标准主观）。
#[tauri::command]
pub fn context_quiz(item_id: String, db: State<'_, Db>) -> Result<serde_json::Value, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    context_quiz_at(&conn, &item_id)
}

fn context_quiz_at(conn: &rusqlite::Connection, item_id: &str) -> Result<serde_json::Value, String> {
    let (front, back, example, stage, typ): (String, String, String, String, String) = conn.query_row(
        "SELECT front,back,COALESCE(example,''),stage,type FROM vocab_items WHERE id=?1",
        params![item_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    ).map_err(|e| e.to_string())?;
    if example.trim().is_empty() { return Err("no_example".to_string()); }

    // 目标词必须真的出现在例句中，否则挖空会挖到错误位置，题目无解。
    let lower = example.to_lowercase();
    let needle = front.to_lowercase();
    if !lower.contains(&needle) { return Err("target_not_in_example".to_string()); }

    let prompt = blank_in_example(&example, &front);
    let mut picked: Vec<String> = vec![front.clone()];
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(front.to_lowercase());
    let queries: Vec<(&str, Vec<rusqlite::types::Value>)> = vec![
        ("SELECT DISTINCT front FROM vocab_items WHERE lower(front)!=lower(?1) AND type=?2 AND stage=?3 ORDER BY RANDOM() LIMIT 8",
         vec![front.clone().into(), typ.clone().into(), stage.clone().into()]),
        ("SELECT DISTINCT front FROM vocab_items WHERE lower(front)!=lower(?1) AND stage=?2 ORDER BY RANDOM() LIMIT 8",
         vec![front.clone().into(), stage.clone().into()]),
        ("SELECT DISTINCT front FROM vocab_items WHERE lower(front)!=lower(?1) ORDER BY RANDOM() LIMIT 12",
         vec![front.clone().into()]),
    ];
    for (sql, values) in queries {
        if picked.len() >= 4 { break; }
        if let Ok(rows) = conn.prepare(sql).and_then(|mut s| {
            s.query_map(rusqlite::params_from_iter(values.iter()), |r| r.get::<_, String>(0))
                .map(|rows| rows.filter_map(|r| r.ok()).collect::<Vec<_>>())
        }) {
            for w in rows {
                if seen.insert(w.to_lowercase()) { picked.push(w); }
                if picked.len() >= 4 { break; }
            }
        }
    }
    if picked.len() < 4 { return Err("not_enough_options".to_string()); }
    for i in (1..picked.len()).rev() {
        let j: usize = conn.query_row("SELECT ABS(RANDOM())%?1", params![(i+1) as i64], |r| r.get::<_,i64>(0))
            .unwrap_or(0) as usize;
        picked.swap(i, j);
    }
    let answer = picked.iter().position(|x| x == &front).unwrap_or(0) as i32;
    Ok(serde_json::json!({
        "front": front, "example": example, "prompt": prompt,
        "options": picked, "answer": answer, "meaning": back
    }))
}

/// 统计报告：评级分布、词族覆盖、顽固词块 Top10。
#[tauri::command]
pub fn get_stats(db: State<'_, Db>) -> Result<serde_json::Value, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM vocab_items", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    let families: i64 = conn.query_row("SELECT COUNT(DISTINCT family_id) FROM vocab_items", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    let reviewed: i64 = conn.query_row("SELECT COUNT(*) FROM user_reviews", [], |r| r.get(0)).unwrap_or(0);
    let mut dist = serde_json::Map::new();
    for (label, m) in [("陌生",0),("认识",1),("理解",2),("熟练",3)] {
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM user_reviews WHERE mastery=?1", params![m], |r| r.get(0)).unwrap_or(0);
        dist.insert(label.to_string(), serde_json::json!(n));
    }
    let mut stmt = conn.prepare(
        "SELECT e.item_id, v.front, COUNT(*) AS n FROM error_log e JOIN vocab_items v ON v.id=e.item_id
         GROUP BY e.item_id ORDER BY n DESC LIMIT 10"
    ).map_err(|e| e.to_string())?;
    let difficult: Vec<(String,String,i64)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|e| e.to_string())?.filter_map(|r| r.ok()).collect();
    let top: Vec<serde_json::Value> = difficult.into_iter().map(|(id,front,n)| serde_json::json!({"id":id,"front":front,"errors":n})).collect();
    Ok(serde_json::json!({"total":total,"families":families,"reviewed":reviewed,"distribution":dist,"difficult":top}))
}

/// 导出全部学习数据为 JSON（剥离 AI 密钥与 api_key_ref）。
#[tauri::command]
pub fn export_data(db: State<'_, Db>) -> Result<String, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let reviews: Vec<serde_json::Value> = conn.prepare("SELECT * FROM user_reviews").map_err(|e| e.to_string())?
        .query_map([], |r| {
            Ok(serde_json::json!({
                "item_id": r.get::<_,String>(0)?, "stability": r.get::<_,f64>(1)?,
                "mastery": r.get::<_,i32>(13)?, "evidence_score": r.get::<_,i32>(8)?,
                "due_date": r.get::<_,String>(4)?, "queue_status": r.get::<_,String>(12)?
            }))
        }).map_err(|e| e.to_string())?.filter_map(|r| r.ok()).collect();
    let sentences: Vec<serde_json::Value> = conn.prepare("SELECT id,text,scene_prompt,due_date FROM sentence_bank").map_err(|e| e.to_string())?
        .query_map([], |r| Ok(serde_json::json!({"id":r.get::<_,String>(0)?,"text":r.get::<_,String>(1)?,"scene":r.get::<_,String>(2)?,"due":r.get::<_,String>(3)?})))
        .map_err(|e| e.to_string())?.filter_map(|r| r.ok()).collect();
    // 明确不导出 ai_providers 的 api_key_ref / 任何密钥
    Ok(serde_json::to_string_pretty(&serde_json::json!({
        "version": 1, "exported_at": chrono::Utc::now().to_rfc3339(),
        "reviews": reviews, "sentences": sentences
    })).map_err(|e| e.to_string())?)
}

/// 导入学习数据：解析 export_data 生成的 JSON，事务内 upsert。
/// 合并策略：同 ID 以导入数据为准；词库中不存在的 item_id 跳过，避免脏数据。
/// 只影响 reviews / sentences，不触碰任何 AI 配置或密钥。
#[tauri::command]
pub fn import_data(json: String, db: State<'_, Db>) -> Result<serde_json::Value, String> {
    let v: serde_json::Value = serde_json::from_str(&json).map_err(|e| format!("JSON 解析失败：{}", e))?;
    let version = v.get("version").and_then(|x| x.as_i64()).unwrap_or(0);
    if version != 1 {
        return Err(format!("不支持的数据版本：{}（支持 1）", version));
    }
    let reviews = v.get("reviews").and_then(|x| x.as_array()).ok_or("缺少 reviews 数组")?;
    let empty: Vec<serde_json::Value> = Vec::new();
    let sentences = v.get("sentences").and_then(|x| x.as_array()).unwrap_or(&empty);

    // 先解析全部字段到结构，校验类型，避免中途失败留下半导入状态
    #[derive(Clone)]
    struct R { id: String, stability: f64, score: i32, due: String, queue: String, mastery: i32 }
    let mut parsed_reviews: Vec<R> = Vec::new();
    for r in reviews {
        let id = r.get("item_id").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if id.is_empty() { continue; }
        parsed_reviews.push(R {
            id,
            stability: r.get("stability").and_then(|x| x.as_f64()).unwrap_or(0.0),
            score: r.get("evidence_score").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
            due: r.get("due_date").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            queue: r.get("queue_status").and_then(|x| x.as_str()).unwrap_or("new").to_string(),
            mastery: r.get("mastery").and_then(|x| x.as_i64()).unwrap_or(0) as i32,
        });
    }
    #[derive(Clone)]
    struct S { id: String, text: String, scene: String, due: String }
    let mut parsed_sentences: Vec<S> = Vec::new();
    for s in sentences {
        let id = s.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let text = s.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if id.is_empty() || text.is_empty() { continue; }
        parsed_sentences.push(S {
            id, text,
            scene: s.get("scene").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            due: s.get("due").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        });
    }

    let mut conn = db.lock().map_err(|e| e.to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut imported_reviews = 0usize;
    let mut skipped_reviews = 0usize;
    for r in &parsed_reviews {
        // 跳过词库中不存在的词条
        let exists: i64 = tx.query_row(
            "SELECT COUNT(*) FROM vocab_items WHERE id=?1", params![r.id], |x| x.get(0)
        ).unwrap_or(0);
        if exists == 0 { skipped_reviews += 1; continue; }
        tx.execute(
            "INSERT INTO user_reviews (item_id,stability,evidence_score,due_date,queue_status,mastery,updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,datetime('now'))
             ON CONFLICT(item_id) DO UPDATE SET
               stability=excluded.stability, evidence_score=excluded.evidence_score,
               due_date=excluded.due_date, queue_status=excluded.queue_status,
               mastery=excluded.mastery, updated_at=datetime('now')",
            params![r.id, r.stability, r.score, r.due, r.queue, r.mastery],
        ).map_err(|e| e.to_string())?;
        imported_reviews += 1;
    }
    let mut imported_sentences = 0usize;
    for s in &parsed_sentences {
        tx.execute(
            "INSERT INTO sentence_bank (id,text,scene_prompt,due_date)
             VALUES (?1,?2,?3,?4)
             ON CONFLICT(id) DO UPDATE SET
               text=excluded.text, scene_prompt=excluded.scene_prompt, due_date=excluded.due_date",
            params![s.id, s.text, s.scene, s.due],
        ).map_err(|e| e.to_string())?;
        imported_sentences += 1;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "reviews_imported": imported_reviews,
        "reviews_skipped": skipped_reviews,
        "sentences_imported": imported_sentences
    }))
}

/// 读取内容模式。缺省 local（本地内容库，零网络零 AI）。
#[tauri::command]
pub fn get_content_mode(db: State<'_, Db>) -> Result<String, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    Ok(content_mode(&conn))
}

/// 设置内容模式：local | ai。
#[tauri::command]
pub fn set_content_mode(mode: String, db: State<'_, Db>) -> Result<(), String> {
    if mode != "local" && mode != "ai" {
        return Err("content mode must be local or ai".to_string());
    }
    let conn = db.lock().map_err(|e| e.to_string())?;
    db::set_setting(&conn, "content_mode", &mode)
}

/// 内容包状态：版本与各类条目数量；包未挂载时返回空对象。
#[tauri::command]
pub fn get_content_pack_info(db: State<'_, Db>) -> Result<serde_json::Value, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    Ok(db::content_pack_info(&conn).unwrap_or_else(|| serde_json::json!({"version": null})))
}

/// 从预置内容包取语境题（4 选项、审定例句挖空）。
#[tauri::command]
pub fn pack_context_quiz(item_id: String, db: State<'_, Db>) -> Result<Option<crate::content_pack::PackQuiz>, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    Ok(crate::content_pack::context_quiz_from_pack(&conn, &item_id))
}

/// 清空 AI 回写缓存（用户想恢复纯预置内容时用）。
#[tauri::command]
pub fn clear_ai_cache(db: State<'_, Db>) -> Result<usize, String> {
    let conn = db.lock().map_err(|e| e.to_string())?;
    let n = conn.execute("DELETE FROM ai_content_cache", []).map_err(|e| e.to_string())?;
    Ok(n)
}

#[cfg(test)]
mod quiz_tests {
    use super::*;

    fn mem_db() -> rusqlite::Connection {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(crate::db::SCHEMA).unwrap();
        for (i, (front, definition)) in [
            ("hello", "used as a greeting"),
            ("hi", "used as a greeting"),
            ("apple", "a round fruit with red or green skin"),
            ("banana", "a long curved fruit with yellow skin"),
            ("run", "to move quickly on foot"),
        ].iter().enumerate() {
            c.execute(
                "INSERT INTO vocab_items(id,front,back,stage,type,theme,example,definition_en) VALUES(?1,?2,?3,'A1','word','test',?4,?5)",
                params![format!("t-{}", i + 1), front, format!("中文{}", front), format!("This is {} today.", front), definition],
            ).unwrap();
        }
        c
    }

    #[test]
    fn definition_quiz_has_four_unique_options() {
        let conn = mem_db();
        let q = build_definition_quiz(&conn, "t-1").unwrap();
        let opts = q["options"].as_array().unwrap();
        assert_eq!(opts.len(), 4);
        let unique: std::collections::HashSet<&str> = opts.iter().map(|v| v.as_str().unwrap()).collect();
        assert_eq!(unique.len(), 4);
        let answer = q["answer"].as_i64().unwrap() as usize;
        assert_eq!(opts[answer].as_str().unwrap(), "hello");
    }

    #[test]
    fn generic_definition_falls_back_to_blank_example() {
        let conn = mem_db();
        // hello 与 hi 共用释义，题干应改用挖空例句
        let q = build_definition_quiz(&conn, "t-1").unwrap();
        assert_eq!(q["prompt_kind"].as_str().unwrap(), "example");
        assert!(q["prompt"].as_str().unwrap().contains("_____"));
    }

    #[test]
    fn blank_in_example_replaces_target_word() {
        assert_eq!(blank_in_example("Hello, my name is Tom.", "hello"), "_____, my name is Tom.");
    }

    #[test]
    fn context_quiz_answer_comes_from_example_not_theme() {
        let conn = mem_db();
        let q = context_quiz_at(&conn, "t-1").unwrap();
        let opts = q["options"].as_array().unwrap();
        let answer = q["answer"].as_i64().unwrap() as usize;
        // 答案必须是挖空处的词，而不是词条的 theme（测试库里 theme 是 "test"）
        assert_eq!(opts[answer].as_str().unwrap(), "hello");
        assert_eq!(opts.len(), 4);
        assert!(q["prompt"].as_str().unwrap().contains("_____"));
        assert!(!q["prompt"].as_str().unwrap().contains("hello"));
    }

    #[test]
    fn context_quiz_rejects_example_without_target() {
        let conn = mem_db();
        conn.execute(
            "UPDATE vocab_items SET example='Nothing matches here.' WHERE id='t-1'", [],
        ).unwrap();
        assert!(context_quiz_at(&conn, "t-1").is_err());
    }
}
