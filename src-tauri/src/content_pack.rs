//! 预置内容包读取层：默认内容源，零网络零 AI 依赖。
//! 内容来自只读者库 pack（由 scripts/gen_content_pack.py 生成），
//! 所有句子原文来自审定词库，保证无病句。
use crate::content::{OutputEvaluation, ReadingPassage, ReadingSentence};
use crate::db;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
struct PassagePayload {
    sentences: Vec<PackSentence>,
    #[serde(default)]
    notes: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PackSentence {
    text: String,
    #[serde(default)]
    cn: String,
    #[serde(default)]
    definition: String,
    #[serde(default)]
    words: Vec<String>,
}

/// 按主题从内容包取一篇短文；无匹配时回退随机；包不存在返回 None（由调用方降级到本地词库拼句）。
pub fn reading_from_pack(conn: &Connection, theme: Option<&str>) -> Option<ReadingPassage> {
    if !db::has_content_pack(conn) { return None; }
    // 主题匹配；无匹配时回退随机一篇。统一用 query_map 收集，避免分支类型不一致。
    let themed: Vec<(String, String)> = if let Some(t) = theme {
        let mut stmt = conn.prepare(
            "SELECT title, sentences FROM pack.passages WHERE theme LIKE ?1 ORDER BY RANDOM() LIMIT 1"
        ).ok()?;
        let rows = stmt.query_map(rusqlite::params![format!("%{}%", t.trim())], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        }).ok()?;
        rows.filter_map(|r| r.ok()).collect()
    } else {
        vec![]
    };
    let (title, payload) = if let Some(v) = themed.into_iter().next() {
        v
    } else {
        let mut stmt = conn.prepare(
            "SELECT title, sentences FROM pack.passages ORDER BY RANDOM() LIMIT 1"
        ).ok()?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        }).ok()?;
        let fallback: Vec<(String, String)> = rows.filter_map(|r| r.ok()).collect();
        fallback.into_iter().next()?
    };
    let parsed: PassagePayload = serde_json::from_str(&payload).ok()?;
    let sentences = parsed.sentences.into_iter().map(|s| ReadingSentence {
        text: s.text,
        words: s.words,
        cn: s.cn,
    }).collect();
    Some(ReadingPassage {
        title, sentences, source: "pack".to_string(), notice: None,
    })
}

/// 从内容包取语境题：严格按 item_id 取预置题，取不到返回 None 由调用方回退。
/// 不做随机回退——否则题目挖空的是别的词，与训练页显示的「目标词」对不上。
#[derive(Debug, Serialize)]
pub struct PackQuiz {
    pub front: String,
    pub example: String,
    pub prompt: String,
    pub options: Vec<String>,
    pub answer: usize,
    pub meaning: String,
    pub explanation: String,
    pub source: String,
    /// cloze=例句挖空 / usage=完整例句选词块 / meaning=中文释义选词块
    pub kind: String,
}

pub fn context_quiz_from_pack(conn: &Connection, item_id: &str) -> Option<PackQuiz> {
    if !db::has_content_pack(conn) { return None; }
    let (prompt, options_json, answer, explanation, kind): (String, String, i64, String, String) = conn.query_row(
        "SELECT q.prompt, q.options, q.answer, q.explanation, q.kind
         FROM pack.context_quizzes q
         WHERE q.item_id=?1 ORDER BY RANDOM() LIMIT 1",
        rusqlite::params![item_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    ).ok()?;
    let options: Vec<String> = serde_json::from_str(&options_json).ok()?;
    let answer = answer as usize;
    // 正确答案词块就是答案选项本身，比解析 explanation 前缀更可靠。
    let front = options.get(answer)?.clone();
    Some(PackQuiz {
        front: front.clone(),
        example: prompt.clone(),
        prompt,
        options,
        answer,
        meaning: meaning_from_explanation(&explanation),
        explanation,
        source: "pack".to_string(),
        kind,
    })
}

/// explanation 形如「hello：你好。例句：你好，我叫汤姆。」，取冒号后第一句作为词义。
fn meaning_from_explanation(explanation: &str) -> String {
    explanation.split('：').nth(1)
        .unwrap_or("")
        .split('。').next()
        .unwrap_or("")
        .trim().to_string()
}

/// 规则评分：融合内容包中的拼写/语法/地道表达模式，给出可解释的本地评分。
/// 不宣称语义理解，仅统计目标词块、检测常见问题、识别地道表达。
pub fn evaluate_with_pack(conn: &Connection, sentence: &str) -> OutputEvaluation {
    let mut base = crate::content::evaluate_local(conn, sentence).unwrap_or_else(|_| OutputEvaluation {
        total: 0, relevance: 0, vocabulary: 0, fluency: 0,
        feedback: String::new(), used_words: vec![], source: "local".to_string(), notice: None,
    });
    if !db::has_content_pack(conn) { return base; }
    let lower = sentence.to_lowercase();
    let mut issues: Vec<String> = Vec::new();
    let mut good: Vec<String> = Vec::new();

    if let Ok(mut stmt) = conn.prepare(
        "SELECT kind, pattern, advice FROM pack.scoring_patterns WHERE kind IN ('spell','grammar')"
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        }) {
            for row in rows.filter_map(|r| r.ok()) {
                if lower.contains(&row.1.to_lowercase()) {
                    issues.push(row.2);
                }
                if issues.len() >= 3 { break; }
            }
        }
    }
    if let Ok(mut stmt) = conn.prepare(
        "SELECT pattern, advice FROM pack.scoring_patterns WHERE kind='formula'"
    ) {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        }) {
            for row in rows.filter_map(|r| r.ok()) {
                if lower.contains(&row.0.to_lowercase()) {
                    good.push(row.1);
                }
                if good.len() >= 3 { break; }
            }
        }
    }

    // 在词块评分基础上扣分/加分，保持 0-100
    let penalty = (issues.len() as i32 * 5).min(20);
    let bonus = (good.len() as i32 * 4).min(12);
    let adj = |v: i32| (v - penalty + bonus).clamp(0, 100);
    base.relevance = adj(base.relevance);
    base.vocabulary = adj(base.vocabulary);
    base.fluency = adj(base.fluency);
    base.total = (base.relevance + base.vocabulary + base.fluency) / 3;

    let mut feedback = base.feedback;
    if !issues.is_empty() {
        feedback.push_str(" 需要注意：");
        feedback.push_str(&issues.join("；"));
        feedback.push('。');
    }
    if !good.is_empty() {
        feedback.push_str(" 地道表达用得好：");
        feedback.push_str(&good.join("；"));
        feedback.push('。');
    }
    feedback.push_str("（本地规则评分，配置 AI 后可获语义级反馈）");
    base.feedback = feedback;
    base.source = "pack".to_string();
    base
}

#[cfg(test)]
mod pack_tests {
    use super::*;

    /// 用真实生成的 content_pack.db 挂载到内存库，验证读取链路。
    fn conn_with_pack() -> Option<Connection> {
        let pack = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources").join("content_pack.db");
        if !pack.exists() { return None; }
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE user_reviews(item_id TEXT PRIMARY KEY, mastery INTEGER DEFAULT 0)").unwrap();
        let escaped = pack.to_string_lossy().replace('\'', "''");
        c.execute_batch(&format!("ATTACH DATABASE '{}' AS pack", escaped)).unwrap();
        Some(c)
    }

    #[test]
    fn pack_reading_returns_passage() {
        let Some(c) = conn_with_pack() else { return; };
        let p = reading_from_pack(&c, Some("交通")).expect("should read a passage");
        assert_eq!(p.source, "pack");
        assert!(p.sentences.len() >= 3);
        assert!(p.sentences.iter().all(|s| !s.text.is_empty()));
    }

    #[test]
    fn pack_reading_theme_fallback() {
        let Some(c) = conn_with_pack() else { return; };
        // 不存在的主题应回退到随机一篇，不报错
        let p = reading_from_pack(&c, Some("zzz-no-such-theme-xyz")).expect("fallback passage");
        assert_eq!(p.source, "pack");
        assert!(!p.sentences.is_empty());
    }

    #[test]
    fn pack_quiz_has_four_options() {
        let Some(c) = conn_with_pack() else { return; };
        let q = context_quiz_from_pack(&c, "A1-0001").expect("quiz by real id");
        assert_eq!(q.options.len(), 4);
        assert!(q.answer < q.options.len());
        assert_eq!(q.source, "pack");
        // PackQuiz 与 ContextQuiz 字段对齐，前端无需区分两种题型
        assert_eq!(q.front, q.options[q.answer]);
        assert_eq!(q.example, q.prompt);
        assert!(!q.meaning.is_empty(), "释义应从 explanation 提取");
        assert_eq!(q.kind, "cloze");
    }

    #[test]
    fn pack_quiz_all_three_kinds_available() {
        let Some(c) = conn_with_pack() else { return; };
        // 挖空 / 例句选词 / 释义选词三种题型都能按 item_id 取到
        for kind in ["cloze", "usage", "meaning"] {
            let id: String = c.query_row(
                "SELECT item_id FROM pack.context_quizzes WHERE kind=?1 LIMIT 1",
                rusqlite::params![kind], |r| r.get(0),
            ).expect("kind should exist in pack");
            let q = context_quiz_from_pack(&c, &id).expect("quiz by item id");
            assert_eq!(q.kind, kind);
            assert_eq!(q.options.len(), 4);
            assert_eq!(q.front, q.options[q.answer]);
        }
    }

    #[test]
    fn pack_quiz_covers_every_seed_item() {
        let Some(c) = conn_with_pack() else { return; };
        // 2968 个词条各 14 题，一个都不能漏（曾因干扰项不足漏掉 5 个）
        let words: i64 = c.query_row(
            "SELECT COUNT(DISTINCT item_id) FROM pack.context_quizzes", [], |r| r.get(0),
        ).unwrap();
        let total: i64 = c.query_row(
            "SELECT COUNT(*) FROM pack.context_quizzes", [], |r| r.get(0),
        ).unwrap();
        assert_eq!(words, 2968, "应覆盖全部词条");
        assert_eq!(total, 2968 * 14, "每词应有 14 道题");
    }

    #[test]
    fn pack_quiz_missing_id_returns_none() {
        let Some(c) = conn_with_pack() else { return; };
        // 取不到该词预置题时返回 None，由训练页回退动态题；
        // 不能随机返回别的词的题，否则目标词与挖空句对不上。
        assert!(context_quiz_from_pack(&c, "missing-id").is_none());
    }

    #[test]
    fn pack_quiz_matches_real_item_id() {
        let Some(c) = conn_with_pack() else { return; };
        // A1-0001(hello) 应有 14 道预置题；item_id 必须与主库 vocab_items.id 同规则
        let q = context_quiz_from_pack(&c, "A1-0001").expect("quiz by real item id");
        assert_eq!(q.front, "hello");
        assert_eq!(q.options.len(), 4);
        assert!(q.options[q.answer] == "hello");
        assert!(q.explanation.contains("hello"));
        let n: i64 = c.query_row(
            "SELECT COUNT(*) FROM pack.context_quizzes WHERE item_id='A1-0001'", [], |r| r.get(0),
        ).unwrap_or(0);
        assert!(n >= 10, "A1-0001 应有足量预置题，实际 {n}");
    }

    #[test]
    fn pack_eval_detects_spelling_pattern() {
        let Some(c) = conn_with_pack() else { return; };
        let ev = evaluate_with_pack(&c, "I recieve the apartment and it is teh best. In my opinion, it makes sense.");
        assert_eq!(ev.source, "pack");
        assert!(ev.feedback.contains("需要注意") || ev.feedback.contains("地道表达"));
    }
}
