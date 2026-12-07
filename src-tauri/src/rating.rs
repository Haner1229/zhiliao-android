//! 评级判定引擎：证据分 + 三门槛 + 防抖 + 遗忘降级
//! 规则来源：UI设计稿/评级判定方法.md
//! 用户二元输入只设定 queue_status，不写 mastery。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rating {
    Strange = 0,   // 陌生
    Familiar = 1,  // 认识
    Understood = 2,// 理解
    Proficient = 3,// 熟练
}

impl Rating {
    pub fn from_i32(v: i32) -> Self {
        match v { 1 => Rating::Familiar, 2 => Rating::Understood, 3 => Rating::Proficient, _ => Rating::Strange }
    }
    pub fn label(&self) -> &'static str {
        match self { Rating::Strange => "陌生", Rating::Familiar => "认识", Rating::Understood => "理解", Rating::Proficient => "熟练" }
    }
}

/// 一次行为事件对证据分的增减
#[derive(Debug, Clone, Copy)]
pub enum Event {
    BinaryFamiliar,   // 选"认识"：+10（自评权重刻意压低）
    ClozeCorrect,     // 填空正确：+25
    DefMatchCorrect,  // 英文释义匹配：+15
    ContextCorrect,   // 语境判断：+20
    OutputUsed,       // 输出模式成功使用：+30
    ReviewCorrect,    // 到期复习成功：+8
    Forgot,           // 忘记：-35，立即降级
}

impl Event {
    pub fn score(&self) -> i32 {
        match self {
            Event::BinaryFamiliar => 10,
            Event::ClozeCorrect => 25,
            Event::DefMatchCorrect => 15,
            Event::ContextCorrect => 20,
            Event::OutputUsed => 30,
            Event::ReviewCorrect => 8,
            Event::Forgot => -35,
        }
    }
    pub fn key(&self) -> &'static str {
        match self {
            Event::BinaryFamiliar => "binary_familiar",
            Event::ClozeCorrect => "cloze_correct",
            Event::DefMatchCorrect => "def_match_correct",
            Event::ContextCorrect => "context_correct",
            Event::OutputUsed => "output_used",
            Event::ReviewCorrect => "review_correct",
            Event::Forgot => "forgot",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RatingInput {
    pub evidence_score: i32,
    pub stability_days: f64,
    pub correct_sessions: i32,      // 跨不同日期的正确提取次数
    pub has_output_record: bool,
    pub last_correct_date: Option<String>,
    pub today: String,
    pub pending_upgrade: i32,       // 连续达标次数（防抖）
}

/// 计算目标评级。
/// 三门槛：证据分(25/50/75) + 稳定性(1/3/14天) + 行为证据。
/// 升级需连续 2 次达标；遗忘立即降级（由调用方清零 pending_upgrade）。
pub fn target_rating(input: &RatingInput) -> Rating {
    let evidence = input.evidence_score;
    let s = input.stability_days;
    let sessions = input.correct_sessions;

    // 熟练：证据 ≥75 且 S ≥14天 且跨间隔正确提取 且有输出记录
    let proficient = evidence >= 75 && s >= 14.0 && sessions >= 3 && input.has_output_record;
    // 理解：证据 ≥50 且 S ≥3天 且 ≥2 次跨日期正确提取
    let understood = evidence >= 50 && s >= 3.0 && sessions >= 2;
    // 认识：证据 ≥25 且 S ≥1天 且 ≥1 次正确提取
    let familiar = evidence >= 25 && s >= 1.0 && sessions >= 1;

    if proficient { Rating::Proficient }
    else if understood { Rating::Understood }
    else if familiar { Rating::Familiar }
    else { Rating::Strange }
}

/// 返回 (目标评级, 新的 pending_upgrade, 是否发生升降级)
/// 升级需连续 2 次达标；降级立即生效。
pub fn recompute(input: &RatingInput, current: Rating) -> (Rating, i32, bool) {
    let target = target_rating(input);
    if target == current {
        return (current, 0, false);
    }
    if target as i32 > current as i32 {
        // 升级：连续 2 次达标
        let pending = input.pending_upgrade + 1;
        if pending >= 2 {
            (target, 0, true)
        } else {
            (current, pending, false)
        }
    } else {
        // 降级：立即生效，不清零历史（history 由调用方保留）
        (target, 0, true)
    }
}

/// 评级对应的出现节奏描述（用于 inspector 可读依据）
pub fn cadence_hint(r: Rating) -> &'static str {
    match r {
        Rating::Strange => "当天首学，当天再见 1 次",
        Rating::Familiar => "10 分钟 → 1 天 → 3 天",
        Rating::Understood => "5 天 → 12 天 → 28 天",
        Rating::Proficient => "60 天以上，低频复查",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn base() -> RatingInput {
        RatingInput {
            evidence_score: 0, stability_days: 0.0, correct_sessions: 0,
            has_output_record: false, last_correct_date: None,
            today: "2026-12-05".into(), pending_upgrade: 0,
        }
    }
    #[test]
    fn first_contact_stays_strange() {
        let mut i = base(); i.evidence_score = 10; // 选了"认识"
        assert_eq!(target_rating(&i), Rating::Strange);
    }
    #[test]
    fn familiar_thresholds() {
        let mut i = base();
        i.evidence_score = 25; i.stability_days = 1.0; i.correct_sessions = 1;
        assert_eq!(target_rating(&i), Rating::Familiar);
    }
    #[test]
    fn understood_needs_cross_date() {
        let mut i = base();
        i.evidence_score = 55; i.stability_days = 3.5; i.correct_sessions = 2;
        assert_eq!(target_rating(&i), Rating::Understood);
        i.correct_sessions = 1; // 只有 1 次提取，不满足理解的跨日期要求
        assert_ne!(target_rating(&i), Rating::Understood);
    }
    #[test]
    fn proficient_needs_output() {
        let mut i = base();
        i.evidence_score = 80; i.stability_days = 20.0; i.correct_sessions = 4;
        assert_eq!(target_rating(&i), Rating::Understood, "无输出记录最高只能到理解");
        i.has_output_record = true;
        assert_eq!(target_rating(&i), Rating::Proficient);
    }
    #[test]
    fn upgrade_needs_two_consecutive() {
        let i = base();
        let (r1, _, ch1) = recompute(&i, Rating::Strange); // target=陌生，不变
        assert_eq!(r1, Rating::Strange); assert!(!ch1);
        let mut j = base(); j.evidence_score = 30; j.stability_days = 2.0; j.correct_sessions = 1;
        let (r2, p2, ch2) = recompute(&j, Rating::Strange);
        assert_eq!(r2, Rating::Strange); assert_eq!(p2, 1); assert!(!ch2);
        // 模拟第二次达标（pending_upgrade 由数据库持久化后读回）
        let (r3, _, ch3) = recompute(&RatingInput{ pending_upgrade: 2, ..j }, Rating::Strange);
        assert_eq!(r3, Rating::Familiar); assert!(ch3);
    }
    #[test]
    fn forget_downgrades_immediately() {
        let i = base(); // target=陌生
        let (r, _, ch) = recompute(&i, Rating::Understood);
        assert_eq!(r, Rating::Strange); assert!(ch);
    }
}
