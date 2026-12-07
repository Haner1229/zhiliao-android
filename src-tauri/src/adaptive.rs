//! 难度自适应：根据用户整体阶段与词条评级，动态调整新词比例、干扰项难度、发音语速。
//! 全部为纯函数，便于单测；调用方从数据库取 mastery/stage 后传入。

use crate::rating::Rating;

/// 每篇阅读允许的新词数量：阶段越低越保守（A1=1，A2=2，B1=3，B2=4）。
pub fn new_word_budget(stage: i32) -> i32 {
    match stage {
        1 => 1,
        2 => 2,
        3 => 3,
        _ => 4,
    }
}

/// 发音语速：陌生词最慢 0.8，认识 0.9，理解及以上 1.0。
pub fn speech_rate(mastery: i32) -> f64 {
    match Rating::from_i32(mastery) {
        Rating::Strange => 0.8,
        Rating::Familiar => 0.9,
        _ => 1.0,
    }
}

/// 干扰项难度档：低评级用「远干扰」（跨主题），高评级用「近干扰」（同主题内相似词）。
/// 返回 true 表示需要近干扰。
pub fn needs_close_distractor(mastery: i32) -> bool {
    matches!(Rating::from_i32(mastery), Rating::Understood | Rating::Proficient)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_word_budget_increases_with_stage() {
        assert_eq!(new_word_budget(1), 1);
        assert_eq!(new_word_budget(2), 2);
        assert_eq!(new_word_budget(3), 3);
        assert_eq!(new_word_budget(4), 4);
        assert!(new_word_budget(1) < new_word_budget(4));
    }

    #[test]
    fn speech_rate_slower_for_weak_words() {
        assert!(speech_rate(0) < speech_rate(1));
        assert!(speech_rate(1) < speech_rate(2));
        assert_eq!(speech_rate(2), 1.0);
        assert_eq!(speech_rate(3), 1.0);
    }

    #[test]
    fn distractor_difficulty_follows_mastery() {
        assert!(!needs_close_distractor(0));
        assert!(!needs_close_distractor(1));
        assert!(needs_close_distractor(2));
        assert!(needs_close_distractor(3));
    }
}
