//! 跨天间隔重复(遗忘曲线)。当日会话内的学习调度见 session 模块;
//! 这里只负责:一个词「当日学会」之后,根据今天的吃力程度安排下一次复习是几天后。
//! 依据 Ebbinghaus 遗忘曲线 / SM-2:间隔随成功复习次数扩展,今天越吃力间隔越短。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    New,
    Learning,
    Review,
    Known,
}

impl Status {
    pub fn as_str(&self) -> &'static str {
        match self {
            Status::New => "New",
            Status::Learning => "Learning",
            Status::Review => "Review",
            Status::Known => "Known",
        }
    }
    pub fn from_str(s: &str) -> Status {
        match s {
            "Learning" => Status::Learning,
            "Review" => Status::Review,
            "Known" => Status::Known,
            _ => Status::New,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CardState {
    pub ease: f64,
    pub interval_days: f64,
    /// 跨天成功复习次数
    pub reps: i64,
    /// 累计真错次数
    pub lapses: i64,
    pub status: Status,
    pub is_weak: bool,
}

impl Default for CardState {
    fn default() -> Self {
        CardState {
            ease: 2.4,
            interval_days: 0.0,
            reps: 0,
            lapses: 0,
            status: Status::New,
            is_weak: false,
        }
    }
}

/// 间隔达到此天数即视为长期掌握(统计用)。
const MATURE_DAYS: f64 = 21.0;

/// 当日学会后安排下一次复习。`struggle` = 今天的(真错 + 看释义)次数。
/// 返回更新后的卡片状态及「几天后到期」。
pub fn schedule_next(pre: &CardState, lapses_today: u32, peeks_today: u32) -> (CardState, i64) {
    let mut st = pre.clone();
    let struggle = lapses_today + peeks_today;

    // ease:顺利则微升,吃力则按吃力程度下调(下限 1.3)
    if struggle == 0 {
        st.ease = (st.ease + 0.05).min(2.8);
    } else {
        st.ease = (st.ease - 0.15 * struggle as f64).max(1.3);
    }

    st.reps += 1;
    // 首次复习固定第二天(刚学的词次日必复),之后再按 ease 扩展。
    let interval = if st.reps <= 1 {
        1.0
    } else if st.reps == 2 {
        if struggle == 0 { 3.0 } else { 2.0 }
    } else {
        (st.interval_days.max(1.0) * st.ease).round()
    };

    st.interval_days = interval;
    st.lapses += lapses_today as i64;
    st.is_weak = struggle > 0; // 今天吃力 → 跨天仍标记待巩固,优先复习且走拼写关
    st.status = if interval >= MATURE_DAYS { Status::Known } else { Status::Review };
    (st, interval as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_review_is_next_day() {
        // 刚学的词(reps 0)首次复习固定第二天
        let (_, i) = schedule_next(&CardState::default(), 0, 0);
        assert_eq!(i, 1);
        let (_, i2) = schedule_next(&CardState::default(), 1, 0);
        assert_eq!(i2, 1, "吃力的词也是次日复习");
    }

    #[test]
    fn clean_second_review_longer_than_struggled() {
        // 第二次复习起,顺利的词间隔更长
        let mut pre = CardState::default();
        pre.reps = 1;
        let (clean, ic) = schedule_next(&pre, 0, 0);
        let (hard, ih) = schedule_next(&pre, 2, 1);
        assert!(ic > ih, "顺利的词跨天间隔应更长");
        assert!(!clean.is_weak);
        assert!(hard.is_weak, "今天吃力的词跨天仍标记待巩固");
        assert!(hard.ease < clean.ease);
    }
}
