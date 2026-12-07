//! 阅读短文生成与输出评分：本地词库驱动，AI 可选增强。
//! 降级原则：无 AI 服务商、断网、Key 失效时，全部功能用本地词库可用。
use crate::ai_router::{self, AiCallConfig, AiError};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct ReadingPassage {
    pub title: String,
    pub sentences: Vec<ReadingSentence>,
    pub source: String, // "local" | "ai"
    /// AI 尝试失败时的中文原因；前端据此提示用户，而不是静默降级。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReadingSentence {
    pub text: String,
    pub words: Vec<String>, // 命中的词块（可点词查询）
    #[serde(default)]
    pub cn: String, // 逐句中文译文；前端默认隐藏，避免混在原文中间
}

/// 本地生成阅读短文：从已学词库（理解以上）挑例句，拼成连贯段落。
/// 只用 mastered/understood 的词，新词不超过 max_new。
/// 主题支持模糊匹配（中英文均可），匹配不到时回退到全部词条，不再直接报 no_content。
pub fn generate_reading_local(conn: &Connection, theme: Option<&str>, max_new: i32) -> Result<ReadingPassage, String> {
    let rows = query_reading_rows(conn, theme)?;
    let rows = if rows.is_empty() && theme.is_some() {
        query_reading_rows(conn, None)?
    } else { rows };
    if rows.is_empty() { return Err("词库中还没有带例句的词条，先去学习几个词吧".to_string()); }
    let mut sentences = Vec::new();
    let mut new_used = 0;
    for (front, example, mastery) in rows {
        if mastery == 0 {
            if new_used >= max_new { continue; }
            new_used += 1;
        }
        // 把例句里的目标词记为可查询
        let words = if example.to_lowercase().contains(&front.to_lowercase()) { vec![front] } else { vec![] };
        sentences.push(ReadingSentence { text: example, words: words.clone(), cn: String::new() });
        if sentences.len() >= 6 { break; }
    }
    if sentences.is_empty() {
        // 若全部命中新词配额上限，至少给出一篇示范，不让用户看到空白页
        let fallback = query_reading_rows(conn, None)?;
        if let Some((front, example, _)) = fallback.into_iter().next() {
            let words = if example.to_lowercase().contains(&front.to_lowercase()) { vec![front] } else { vec![] };
            sentences.push(ReadingSentence { text: example, words: words.clone(), cn: String::new() });
        }
    }
    if sentences.is_empty() { return Err("词库中还没有带例句的词条，先去学习几个词吧".to_string()); }
    Ok(ReadingPassage {
        title: theme.map(|t| format!("读一段 · {}", t)).unwrap_or_else(|| "今日短文".to_string()),
        sentences, source: "local".to_string(), notice: None,
    })
}

fn query_reading_rows(conn: &Connection, theme: Option<&str>) -> Result<Vec<(String, String, i32)>, String> {
    let (sql, pattern) = if let Some(t) = theme {
        // 主题可能来自左侧输入框：英文单词、中文词、短语都做包含匹配。
        ("SELECT v.front, v.example, COALESCE(r.mastery,0) AS mastery
          FROM vocab_items v LEFT JOIN user_reviews r ON r.item_id=v.id
          WHERE v.example IS NOT NULL AND v.example!=''
            AND (v.theme LIKE ?1 OR v.front LIKE ?1 OR v.back LIKE ?1 OR v.example LIKE ?1)
          ORDER BY mastery DESC, RANDOM() LIMIT 8",
         Some(format!("%{}%", t.trim())))
    } else {
        ("SELECT v.front, v.example, COALESCE(r.mastery,0) AS mastery
          FROM vocab_items v LEFT JOIN user_reviews r ON r.item_id=v.id
          WHERE v.example IS NOT NULL AND v.example!=''
          ORDER BY mastery DESC, RANDOM() LIMIT 8", None)
    };
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let p: Vec<rusqlite::types::Value> = match pattern {
        Some(s) => vec![rusqlite::types::Value::Text(s)],
        None => vec![],
    };
    let rows = stmt.query_map(rusqlite::params_from_iter(p.iter()), |r| {
        Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?, r.get::<_,i32>(2)?))
    }).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for row in rows {
        if let Ok(r) = row { out.push(r); }
    }
    Ok(out)
}

/// AI 生成短文（可选增强）。prompt 约束：只用已掌握词 + ≤3 新词。
/// 接收配置快照，调用方保证不在持锁期间执行。
pub fn generate_reading_ai(cfg: &AiCallConfig, theme: &str, mastered_words: &[String]) -> Result<ReadingPassage, AiError> {
    let list = mastered_words.iter().take(40).cloned().collect::<Vec<_>>().join(", ");
    let topic = theme.trim();
    let topic_hint = if topic.is_empty() { "daily life".to_string() } else { topic.to_string() };
    let prompt = format!(
        "Write a short English paragraph (5-7 sentences) for a beginner learner about this topic: {topic}.\n\
         If the topic is a single Chinese word, understand what it means and describe REAL daily-life situations where people use it.\n\
         Never explain, define or translate the topic word itself — show it in use through a scene.\n\
         {word_hint}\n\
         Put a space after each period between sentences. Keep every sentence under 15 words.\n\
         Output JSON only: {{\"title\": string, \"sentences\": [string]}}",
        topic = topic_hint,
        word_hint = if list.is_empty() {
            "Use simple common words a beginner knows.".to_string()
        } else {
            format!("Reuse as many of these learned words and phrases as possible: {}. You may use at most 3 other common words.", list)
        }
    );
    let raw = ai_router::chat_remote(cfg, &prompt, true)?.content;
    let v = ai_router::extract_json(&raw).map_err(AiError::Parse)?;
    let title = v["title"].as_str().unwrap_or("今日短文").to_string();
    let sentences: Vec<String> = v["sentences"].as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    if sentences.is_empty() { return Err(AiError::Parse("没有拿到任何句子".into())); }
    let rs = sentences.into_iter().map(|t| ReadingSentence { text: t, words: vec![], cn: String::new() }).collect();
    Ok(ReadingPassage { title, sentences: rs, source: "ai".to_string(), notice: None })
}

/// 用词库回填短文里可查询的词块。
/// AI 生成的句子不知道词库有哪些词，前端高亮依赖 `words` 字段；
/// 这里按长度降序匹配，长词组优先，避免 "hello" 与 "say hello" 互相嵌套。
pub fn annotate_words(conn: &Connection, passage: &mut ReadingPassage) {
    let mut fronts: Vec<String> = conn.prepare(
        "SELECT front FROM vocab_items WHERE LENGTH(front)>=2 ORDER BY LENGTH(front) DESC LIMIT 3000"
    ).map(|mut s| {
        s.query_map([], |r| r.get::<_, String>(0))
            .map(|rows| rows.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    }).unwrap_or_default();
    // 长词优先，保证 "say hello" 先于 "hello" 被选中
    fronts.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));
    for sent in &mut passage.sentences {
        let lower = sent.text.to_lowercase();
        let mut hits: Vec<String> = Vec::new();
        for w in &fronts {
            let wl = w.to_lowercase();
            // 词边界：避免 "so" 命中 "also"、"one" 命中 "someone" 这种碎片高亮
            if contains_whole_word(&lower, &wl)
                && !hits.iter().any(|h| h.contains(&wl) || wl.contains(h)) {
                hits.push(w.clone());
            }
            if hits.len() >= 12 { break; }
        }
        sent.words = hits;
    }
}

fn contains_whole_word(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > bytes.len() { return false; }
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut start = 0;
    while start + n.len() <= bytes.len() {
        let idx = bytes[start..].windows(n.len()).position(|w| w == n);
        match idx {
            Some(i) => {
                let pos = start + i;
                let left = pos == 0 || !is_word(bytes[pos - 1]);
                let right = pos + n.len() == bytes.len() || !is_word(bytes[pos + n.len()]);
                if left && right { return true; }
                start = pos + 1;
            }
            None => break,
        }
    }
    false
}

#[derive(Debug, Serialize)]
pub struct OutputEvaluation {
    pub total: i32,
    pub relevance: i32,
    pub vocabulary: i32,
    pub fluency: i32,
    pub feedback: String,
    pub used_words: Vec<String>,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

/// 本地评分：统计用户句子里用到的词块数（从词库匹配），给出诚实的启发式评分。
/// 不装作理解语义——只评"用到了多少目标词块"，语义评分交给 AI。
pub fn evaluate_local(conn: &Connection, sentence: &str) -> Result<OutputEvaluation, String> {
    let lower = sentence.to_lowercase();
    let words: Vec<String> = conn.prepare("SELECT front FROM vocab_items ORDER BY LENGTH(front) DESC LIMIT 800")
        .map_err(|e| e.to_string())?
        .query_map([], |r| r.get::<_,String>(0)).map_err(|e| e.to_string())?
        .filter_map(|r| r.ok()).collect();
    let mut used = Vec::new();
    for w in &words {
        let wl = w.to_lowercase();
        if wl.len() >= 3 && lower.contains(&wl) && !used.iter().any(|u: &String| u.contains(&wl) || wl.contains(u)) {
            used.push(w.clone());
        }
        if used.len() >= 8 { break; }
    }
    let vocab = (used.len() as i32 * 12).min(100);
    let word_count = lower.split_whitespace().count() as i32;
    let fluency = if word_count >= 5 && word_count <= 40 { 70 } else if word_count >= 3 { 50 } else { 25 };
    let relevance = if word_count >= 4 { 65 } else { 35 };
    let total = (relevance + vocab + fluency) / 3;
    let feedback = if used.is_empty() {
        "没有检测到词库中的目标词块。试着用你学过的表达来回答问题。".to_string()
    } else {
        format!("用到了 {} 个词库词块：{}。语义与语法评分将在配置 AI 服务后开放。", used.len(), used.join(", "))
    };
    Ok(OutputEvaluation { total, relevance, vocabulary:vocab, fluency, feedback, used_words:used, source:"local".to_string(), notice: None })
}

/// AI 评分（可选增强）：三维评分 + 反馈 + 提取词块，JSON schema 约束。
pub fn evaluate_ai(cfg: &AiCallConfig, situation: &str, sentence: &str) -> Result<OutputEvaluation, AiError> {
    let prompt = format!(
        "Evaluate this English learner's response.\nSituation: {situation}\nResponse: \"{sentence}\"\n\
         Score 0-100 on: relevance to situation, vocabulary use, fluency.\n\
         Give brief encouraging feedback in Chinese. List the good English phrases used.\n\
         Output JSON only: {{\"relevance\":int,\"vocabulary\":int,\"fluency\":int,\"feedback\":string,\"used_words\":[string]}}",
        situation=situation, sentence=sentence
    );
    let raw = ai_router::chat_remote(cfg, &prompt, true)?.content;
    let v = ai_router::extract_json(&raw).map_err(AiError::Parse)?;
    let relevance = v["relevance"].as_i64().unwrap_or(0) as i32;
    let vocabulary = v["vocabulary"].as_i64().unwrap_or(0) as i32;
    let fluency = v["fluency"].as_i64().unwrap_or(0) as i32;
    let used_words: Vec<String> = v["used_words"].as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect()).unwrap_or_default();
    Ok(OutputEvaluation {
        total: (relevance + vocabulary + fluency) / 3, relevance, vocabulary, fluency,
        feedback: v["feedback"].as_str().unwrap_or("").to_string(),
        used_words, source:"ai".to_string(), notice: None,
    })
}

/// 句子银行：把用户的正确输出入库，按 FSRS 间隔复习。
pub fn save_sentence(conn: &Connection, sentence: &str, situation: &str, used: &[String]) -> Result<String, String> {
    let id = uuid::Uuid::new_v4().to_string();
    let ids = serde_json::to_string(used).unwrap_or_else(|_| "[]".to_string());
    conn.execute(
        "INSERT INTO sentence_bank(id,text,source_item_ids,scene_prompt,due_date) VALUES(?1,?2,?3,?4,datetime('now','+1 day'))",
        params![id, sentence, ids, situation],
    ).map_err(|e| e.to_string())?;
    Ok(id)
}

/// 句子银行到期复习：取到期句子。
pub fn due_sentences(conn: &Connection, limit: i32) -> Result<Vec<(String,String,String)>, String> {
    let mut stmt = conn.prepare(
        "SELECT id,text,scene_prompt FROM sentence_bank WHERE due_date<=datetime('now') ORDER BY due_date LIMIT ?1"
    ).map_err(|e| e.to_string())?;
    let rows = stmt.query_map(params![limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in rows { out.push(r.map_err(|e| e.to_string())?); }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem_db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        let schema = std::fs::read_to_string("src/schema_test.sql").unwrap();
        c.execute_batch(&schema).unwrap();
        c.execute("INSERT INTO vocab_items(id,front,back,stage,type,theme,example,example_cn) VALUES
            ('t1','apartment','公寓','A1','word','住所','I live in a big apartment.','我住在大公寓。'),
            ('t2','subway','地铁','A1','word','交通','I take the subway to work.','我坐地铁上班。'),
            ('t3','figure out','弄清楚','B1','phrase','沟通','I need to figure out the answer.','我需要弄清楚答案。')", []).unwrap();
        c
    }

    #[test]
    fn local_reading_uses_vocab_examples() {
        let c = mem_db();
        let p = generate_reading_local(&c, None, 3).unwrap();
        assert!(!p.sentences.is_empty());
        assert_eq!(p.source, "local");
        assert!(p.sentences.iter().any(|s| s.text.contains("apartment") || s.text.contains("subway")));
    }

    #[test]
    fn local_reading_theme_filter() {
        let c = mem_db();
        let p = generate_reading_local(&c, Some("交通"), 3).unwrap();
        assert!(p.sentences.iter().all(|s| s.text.contains("subway")));
    }

    #[test]
    fn local_reading_theme_fuzzy_match_and_fallback() {
        let c = mem_db();
        // 中文主题的一部分也能命中
        let p = generate_reading_local(&c, Some("住"), 3).unwrap();
        assert!(p.sentences.iter().any(|s| s.text.contains("apartment")));
        // 输入任意英文单词，词库无匹配时应回退到全部词条而不是报错
        let p2 = generate_reading_local(&c, Some("food"), 3).unwrap();
        assert!(!p2.sentences.is_empty());
        assert!(p2.title.contains("food"));
    }

    #[test]
    fn annotate_words_marks_ai_sentences_clickable() {
        let c = mem_db();
        let mut p = ReadingPassage {
            title: "t".into(),
            sentences: vec![ReadingSentence {
                text: "I take the subway to my apartment".into(), words: vec![], cn: String::new(),
            }],
            source: "ai".into(), notice: None,
        };
        annotate_words(&c, &mut p);
        assert!(p.sentences[0].words.iter().any(|w| w == "subway"));
        assert!(p.sentences[0].words.iter().any(|w| w == "apartment"));
    }

    #[test]
    fn local_eval_counts_used_words() {
        let c = mem_db();
        let ev = evaluate_local(&c, "I take the subway to my apartment every day").unwrap();
        assert_eq!(ev.source, "local");
        assert!(ev.used_words.iter().any(|w| w == "subway"));
        assert!(ev.vocabulary > 0);
    }

    #[test]
    fn local_eval_empty_sentence_low_score() {
        let c = mem_db();
        let ev = evaluate_local(&c, "hi").unwrap();
        assert!(ev.total < 50);
        assert!(ev.used_words.is_empty());
    }

    #[test]
    fn sentence_bank_roundtrip() {
        let c = mem_db();
        let id = save_sentence(&c, "I take the subway", "出行", &vec!["subway".into()]).unwrap();
        // 刚存入的句子 due_date=+1天，不应立即到期（间隔重复的正确行为）
        assert!(due_sentences(&c, 10).unwrap().is_empty());
        // 把到期日改到现在，验证能取回
        c.execute("UPDATE sentence_bank SET due_date=datetime('now') WHERE id=?1", params![&id]).unwrap();
        let due = due_sentences(&c, 10).unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].0, id);
        assert_eq!(due[0].1, "I take the subway");
    }
}
