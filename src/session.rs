//! 单日会话内的学习调度:扩展性提取练习 + 掌握标准(criterion learning)。
//!
//! 每个词在会话内反复被测试,成功一次,下次出现就隔更远(扩展间隔);
//! 失败或看了释义则熟悉度清零、很快再现。一个词「当日学会」需要:
//!   - 在扩展间隔下连续成功提取 REC_TARGET 次(释义回忆),并且
//!   - (若开启拼写关)通过一次拼写测试(产出性回忆)。
//! 间隔单位是「隔几张卡」,不是天数。

use crate::srs::CardState;

/// 不会的新词:需连续成功提取的目标次数(扎实巩固)。
pub const NEW_TARGET: u32 = 3;
/// 成功次数 → 下次出现前需间隔的卡片数(扩展间隔)。
const LAGS: [usize; 5] = [2, 3, 5, 9, 14];
/// 失败 / 看释义后,很快再现的间隔。
const FAIL_LAG: usize = 2;

fn lag_for(successes: u32) -> usize {
    LAGS[(successes as usize).min(LAGS.len() - 1)]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// 成功提取,熟悉度提升(尚未过关)
    Advance,
    /// 不认识,熟悉度清零
    Miss,
    /// 看了释义,视为未掌握,熟悉度清零
    Peek,
    /// 当日学会(释义 + 可能的拼写均达标)
    Graduated,
    /// 拼写正确 → 当日学会
    SpellOk,
    /// 拼写错误,需重新巩固
    SpellFail,
}

#[derive(Debug, Clone)]
pub struct LearnItem {
    pub word: String,
    /// 连续成功提取次数(失败/看释义清零)
    pub successes: u32,
    /// 是否已通过拼写测试
    pub spelled: bool,
    pub lapses_today: u32,
    pub peeks_today: u32,
    /// 是否为生词(此前无卡片)
    pub was_new: bool,
    /// 今天之前的跨天状态
    pub pre: CardState,
    pub graduated: bool,
}

impl LearnItem {
    pub fn new(word: String, was_new: bool, pre: CardState) -> LearnItem {
        LearnItem {
            word,
            successes: 0,
            spelled: false,
            lapses_today: 0,
            peeks_today: 0,
            was_new,
            pre,
            graduated: false,
        }
    }

    /// 过关所需的连续干净成功次数(动态)。
    /// - **一次过**(当天从没看释义、没答错):只需 1 次干净答对即通过 ——
    ///   无论新词旧词,第一次就答出来说明本就认识,不必反复巩固。
    /// - **没一次过**:需要多刷。不会的新词扎实巩固 NEW_TARGET 次;
    ///   复习词按当天看释义/答错的次数递增要求。
    pub fn required(&self) -> u32 {
        if self.lapses_today == 0 && self.peeks_today == 0 {
            1
        } else if self.was_new {
            NEW_TARGET
        } else {
            1 + self.lapses_today + self.peeks_today
        }
    }

    fn reached_target(&self) -> bool {
        self.successes >= self.required()
    }

    /// 本次出现是否应作为拼写测试(达到释义目标且开启拼写关但还没拼对)。
    pub fn needs_spelling(&self, spelling_on: bool) -> bool {
        spelling_on && self.reached_target() && !self.spelled
    }

    /// 释义回忆作答。knew=是否点了认识,peeked=作答前是否看过释义。
    /// 返回 (结果, 下次间隔卡数);间隔为 None 表示当日学会。
    pub fn answer_recognition(&mut self, knew: bool, peeked: bool, spelling_on: bool) -> (Outcome, Option<usize>) {
        if !knew {
            self.successes = 0;
            self.lapses_today += 1;
            (Outcome::Miss, Some(FAIL_LAG))
        } else if peeked {
            // 看了释义 = 没真正提取到,熟悉度清零(权重≈不认识),但不计真错
            self.successes = 0;
            self.peeks_today += 1;
            (Outcome::Peek, Some(FAIL_LAG))
        } else {
            self.successes += 1;
            if self.reached_target() && !self.needs_spelling(spelling_on) {
                self.graduated = true;
                (Outcome::Graduated, None)
            } else {
                (Outcome::Advance, Some(lag_for(self.successes)))
            }
        }
    }

    /// 拼写测试作答。
    pub fn answer_spelling(&mut self, correct: bool) -> (Outcome, Option<usize>) {
        if correct {
            self.spelled = true;
            self.graduated = true;
            (Outcome::SpellOk, None)
        } else {
            // 拼错:计一次错(抬高要求),回退到需再认识一次后重拼
            self.spelled = false;
            self.lapses_today += 1;
            self.successes = self.required().saturating_sub(1);
            (Outcome::SpellFail, Some(FAIL_LAG))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::srs::CardState;

    fn item() -> LearnItem {
        LearnItem::new("test".into(), true, CardState::default()) // 新词
    }
    fn review_item() -> LearnItem {
        LearnItem::new("test".into(), false, CardState::default()) // 复习词
    }

    #[test]
    fn new_word_first_try_passes_immediately() {
        // 新词第一次就答对(没看释义)→ 本就认识,当场通过
        let mut it = item();
        let (o, lag) = it.answer_recognition(true, false, false);
        assert_eq!(o, Outcome::Graduated);
        assert!(lag.is_none());
        assert!(it.graduated);
    }

    #[test]
    fn unknown_new_word_needs_three_clean_after_miss() {
        // 不会的新词(先答错)→ 需要扎实巩固 NEW_TARGET 次
        let mut it = item();
        let (o, _) = it.answer_recognition(false, false, false);
        assert_eq!(o, Outcome::Miss);
        assert_eq!(it.required(), NEW_TARGET);
        for _ in 0..(NEW_TARGET - 1) {
            let (o, _) = it.answer_recognition(true, false, false);
            assert_eq!(o, Outcome::Advance);
        }
        let (o, lag) = it.answer_recognition(true, false, false);
        assert_eq!(o, Outcome::Graduated);
        assert!(lag.is_none());
    }

    #[test]
    fn review_word_first_try_passes_immediately() {
        // 复习词一次过 → 当场通过,不反复
        let mut it = review_item();
        let (o, lag) = it.answer_recognition(true, false, false);
        assert_eq!(o, Outcome::Graduated);
        assert!(lag.is_none());
        assert!(it.graduated);
    }

    #[test]
    fn review_word_peek_needs_more_reps() {
        // 复习词看了释义 → 不是一次过,要求升高,需多刷
        let mut it = review_item();
        let (o, _) = it.answer_recognition(true, true, false); // 看释义
        assert_eq!(o, Outcome::Peek);
        assert_eq!(it.required(), 2);
        let (o1, _) = it.answer_recognition(true, false, false);
        assert_eq!(o1, Outcome::Advance);
        let (o2, lag) = it.answer_recognition(true, false, false);
        assert_eq!(o2, Outcome::Graduated);
        assert!(lag.is_none());
    }

    #[test]
    fn peek_resets_like_miss() {
        // 首次就看释义 → 不算一次过,熟悉度清零、计一次 peek、不过关
        let mut it = item();
        let (o, lag) = it.answer_recognition(true, true, false);
        assert_eq!(o, Outcome::Peek);
        assert_eq!(it.successes, 0, "看释义后熟悉度清零");
        assert_eq!(lag, Some(FAIL_LAG));
        assert_eq!(it.peeks_today, 1);
        assert!(!it.graduated);
    }

    #[test]
    fn miss_resets_streak_and_counts_lapse() {
        let mut it = item();
        it.answer_recognition(true, false, false);
        it.answer_recognition(true, false, false);
        let (o, _) = it.answer_recognition(false, false, false);
        assert_eq!(o, Outcome::Miss);
        assert_eq!(it.successes, 0);
        assert_eq!(it.lapses_today, 1);
    }

    #[test]
    fn intervals_expand_with_success() {
        // 成功次数越多,间隔越大(扩展性提取)
        assert!(lag_for(1) < lag_for(2));
        assert!(lag_for(2) < lag_for(3));
    }

    #[test]
    fn spelling_gate_required_when_on() {
        let mut it = item();
        // 攒满释义目标,但开启拼写关 → 不直接过关
        for _ in 0..NEW_TARGET {
            let (o, _) = it.answer_recognition(true, false, true);
            assert_ne!(o, Outcome::Graduated);
        }
        assert!(it.needs_spelling(true), "应进入拼写关");
        assert!(!it.graduated);
        // 拼对才过关
        let (o, _) = it.answer_spelling(true);
        assert_eq!(o, Outcome::SpellOk);
        assert!(it.graduated);
    }

    #[test]
    fn wrong_spelling_does_not_graduate() {
        let mut it = item();
        for _ in 0..NEW_TARGET {
            it.answer_recognition(true, false, true);
        }
        let (o, lag) = it.answer_spelling(false);
        assert_eq!(o, Outcome::SpellFail);
        assert!(!it.graduated);
        assert!(lag.is_some());
    }
}
