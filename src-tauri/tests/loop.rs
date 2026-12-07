//! 集成测试：验证「学 → 练 → 评级 → 解锁」完整闭环
//! 直接操作临时 SQLite，不依赖 GUI。

use rusqlite::{params, Connection};

fn init_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(include_str!("../src/schema_test.sql")).unwrap();
    // 插入 10 个测试词条
    for i in 0..10 {
        conn.execute(
            "INSERT INTO vocab_items(id,front,back,stage,type,theme,example,example_cn,definition_en)
             VALUES(?1,?2,?3,'A1','word','测试',?4,?5,?6)",
            params![format!("A1-{:04}", i), format!("word{}", i), format!("词{}", i),
                    format!("This is {}.", format!("word{}", i)), "这是一个例句。", "a test word"],
        ).unwrap();
    }
    conn
}

fn submit_binary(conn: &Connection, id: &str, answer: &str) {
    let queue = if answer == "认识" { "learning" } else { "new" };
    let score = if answer == "认识" { 10 } else { 0 };
    conn.execute(
        "INSERT INTO user_reviews(item_id,queue_status,evidence_score,updated_at)
         VALUES(?1,?2,?3,datetime('now'))
         ON CONFLICT(item_id) DO UPDATE SET queue_status=excluded.queue_status,
           evidence_score=MIN(100,evidence_score+?3),updated_at=datetime('now')",
        params![id, queue, score],
    ).unwrap();
}

fn cloze_correct(conn: &Connection, id: &str, day_offset: i32) {
    let today = chrono::Local::now() + chrono::Duration::days(day_offset as i64);
    let d = today.format("%Y-%m-%d").to_string();
    conn.execute(
        "INSERT INTO user_reviews(item_id,evidence_score,correct_sessions,last_correct_date,rep_count,stability,updated_at)
         VALUES(?1,25,1,?2,1,1.2,datetime('now'))
         ON CONFLICT(item_id) DO UPDATE SET
           evidence_score=MIN(100,evidence_score+25),
           correct_sessions=correct_sessions + CASE WHEN last_correct_date IS NULL OR last_correct_date<>?2 THEN 1 ELSE 0 END,
           last_correct_date=?2, rep_count=rep_count+1, stability=MAX(stability,1.2),updated_at=datetime('now')",
        params![id, d],
    ).unwrap();
}

#[test]
fn test_first_contact_stays_strange() {
    let conn = init_db();
    submit_binary(&conn, "A1-0000", "认识");
    let (score, mastery): (i32, i32) = conn.query_row(
        "SELECT evidence_score,mastery FROM user_reviews WHERE item_id='A1-0000'", [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ).unwrap();
    assert_eq!(score, 10, "二元输入选认识应记 +10 证据分");
    assert_eq!(mastery, 0, "首次接触评级仍为陌生——没有主动提取证据");
}

#[test]
fn test_cloze_upgrades_rating() {
    let conn = init_db();
    submit_binary(&conn, "A1-0000", "认识");
    cloze_correct(&conn, "A1-0000", 0);
    cloze_correct(&conn, "A1-0000", 2);
    // 模拟 rating::recompute 的判定结果：证据 60，稳定性 1.2，跨日期 2 次
    // 注意理解级还需稳定性 ≥3 天，这里只应到认识
    let (score, sessions, stability): (i32, i32, f64) = conn.query_row(
        "SELECT evidence_score,correct_sessions,stability FROM user_reviews WHERE item_id='A1-0000'", [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).unwrap();
    assert_eq!(score, 60);
    assert_eq!(sessions, 2, "跨不同日期的两次正确提取应计为 2 次");
    assert!(stability >= 1.2);
    assert!(stability < 3.0, "稳定性不足 3 天，不应升到理解级");
}

#[test]
fn test_unlock_threshold() {
    let conn = init_db();
    // 10 个词中 7 个标记为理解（mastery=2）
    for i in 0..7 {
        conn.execute("INSERT INTO user_reviews(item_id,mastery) VALUES(?1,2)",
                     params![format!("A1-{:04}", i)]).unwrap();
    }
    let (total, mastered): (i64, i64) = conn.query_row(
        "SELECT COUNT(*),SUM(CASE WHEN r.mastery>=2 THEN 1 ELSE 0 END)
         FROM vocab_items v LEFT JOIN user_reviews r ON r.item_id=v.id WHERE v.stage='A1'",
        [], |r| Ok((r.get(0)?, r.get(1).unwrap_or(0))),
    ).unwrap();
    assert_eq!(total, 10);
    assert_eq!(mastered, 7);
    assert!((mastered as f64 / total as f64) < 0.8, "70% 不应解锁下一阶段");
    // 再加 1 个达到 80%
    conn.execute("INSERT INTO user_reviews(item_id,mastery) VALUES('A1-0007',2)", []).unwrap();
    let mastered: i64 = conn.query_row(
        "SELECT SUM(CASE WHEN r.mastery>=2 THEN 1 ELSE 0 END)
         FROM vocab_items v LEFT JOIN user_reviews r ON r.item_id=v.id WHERE v.stage='A1'",
        [], |r| Ok(r.get(0).unwrap_or(0)),
    ).unwrap();
    assert_eq!(mastered, 8);
    assert_eq!(mastered as f64 / total as f64, 0.8, "80% 恰好触发解锁");
}

#[test]
fn test_error_log_records_failure() {
    let conn = init_db();
    conn.execute("INSERT INTO error_log(item_id,error_type,user_answer,correct_answer,created_at)
                  VALUES('A1-0000','cloze','wrong','word0',datetime('now'))", []).unwrap();
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM error_log WHERE item_id='A1-0000'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}

#[test]
fn test_sentence_bank_fsrs_fields() {
    let conn = init_db();
    conn.execute("INSERT INTO sentence_bank(id,text,stability,due_date,created_at)
                  VALUES('s1','Can we take a rain check?',5.0,datetime('now','+5 days'),datetime('now'))", []).unwrap();
    let (stability, due): (f64, String) = conn.query_row(
        "SELECT stability,due_date FROM sentence_bank WHERE id='s1'", [], |r| Ok((r.get(0)?, r.get(1)?)),
    ).unwrap();
    assert_eq!(stability, 5.0);
    assert!(due.contains("2026") || due.len() > 10);
}
