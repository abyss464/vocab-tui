//! 应用状态机与业务逻辑。渲染在 ui 模块,事件循环在 main。
//! 单日学习采用 session 模块的扩展性提取调度;跨天复习用 srs 模块。

use crate::book::{self, BookEntry, Word};
use crate::config::{self, Config};
use crate::db::{self, Db};
use crate::session::{LearnItem, Outcome};
use crate::srs::{self, CardState};
use crate::{audio, llm};
use anyhow::Result;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

/// 同时「在学」的词数上限(工作记忆 7±2)。新词随空位逐步引入并与复习词交错。
const WORKING_SET: usize = 8;

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Screen {
    Menu,
    BookPicker,
    Study,
    Stats,
    Settings,
    Help,
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum CardPhase {
    /// 正面:只有单词 + 自动发音
    Front,
    /// 已展开英文例句(无中文)
    Revealed,
    /// 拼写测试(产出性回忆)
    Spelling,
    /// 已作答:展示完整答案(含中文)作为反馈
    Answered,
}

pub struct Session {
    pub book_name: String,
    pub words: HashMap<String, Word>,
    /// 今日所有待学词(复习 + 新词),按下标引用
    pub items: Vec<LearnItem>,
    /// 调度队列(队首为下一张);已过关的词被移出
    pub queue: VecDeque<usize>,
    /// 尚未引入工作集的词(复习/新词交错排列)
    pub pending_intro: VecDeque<usize>,
    pub current: Option<usize>,
    /// 当前卡作答前的快照,供「记错了」回滚
    pub snapshot: Option<LearnItem>,
    pub phase: CardPhase,
    pub peeked: bool,
    pub spelling_input: String,
    pub spelling_failed: bool,
    /// 拼写卡变体:Some(挖空例句)= 例句填空卡;None = 中文+读音填词卡
    pub cloze: Option<String>,
    /// 作答后待应用的再现间隔(None=已过关)
    pub pending_lag: Option<usize>,
    pub last_outcome: Option<Outcome>,
    pub planned_total: usize,
    pub graduated_count: usize,
    /// 本次会话是否全拼写(每词都过拼写卡)
    pub full_spell: bool,
    pub finished: bool,
}

pub struct App {
    pub cfg: Config,
    pub db: Db,
    pub screen: Screen,
    pub book_dir: PathBuf,
    pub books: Vec<BookEntry>,
    pub menu_idx: usize,
    pub picker_idx: usize,
    pub settings_idx: usize,
    pub settings_buf: Option<String>,
    pub session: Option<Session>,
    pub status_msg: String,
    pub explanation: Option<String>,
    pub explain_loading: bool,
    pub explain_rx: Option<Receiver<Result<String, String>>>,
    pub new_done: u32,
    pub rev_done: u32,
    pub audio_ok: bool,
    pub player: audio::Player,
    pub should_quit: bool,
}

pub const MENU_ITEMS: [&str; 6] = ["开始学习", "全拼写学习", "选择词书", "学习统计", "偏好设置", "帮助与快捷键"];
pub const SETTINGS_FIELDS: [&str; 9] = [
    "每日新词数",
    "每日复习数",
    "口音(us/uk)",
    "拼写模式(开/关)",
    "拼写范围(weak/all/new_weak)",
    "LLM base_url",
    "LLM api_key",
    "LLM model",
    "活动词书",
];

impl App {
    pub fn new() -> Result<App> {
        let cfg = config::load();
        let db = Db::open()?;
        // 词书目录:环境变量 > 当前目录 > 上级目录
        let mut book_dir = std::env::var("VOCAB_BOOK_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let mut books = book::scan_books(&book_dir).unwrap_or_default();
        if books.is_empty() {
            if let Some(parent) = book_dir.parent().map(PathBuf::from) {
                let pb = book::scan_books(&parent).unwrap_or_default();
                if !pb.is_empty() {
                    book_dir = parent;
                    books = pb;
                }
            }
        }
        let audio_ok = audio::available();
        Ok(App {
            cfg,
            db,
            screen: Screen::Menu,
            book_dir,
            books,
            menu_idx: 0,
            picker_idx: 0,
            settings_idx: 0,
            settings_buf: None,
            session: None,
            status_msg: String::new(),
            explanation: None,
            explain_loading: false,
            explain_rx: None,
            new_done: 0,
            rev_done: 0,
            audio_ok,
            player: audio::Player::new(),
            should_quit: false,
        })
    }

    pub fn active_book_name(&self) -> Option<String> {
        if self.cfg.active_book.is_empty() {
            return None;
        }
        PathBuf::from(&self.cfg.active_book)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
    }

    // ---------- 会话构建 ----------

    pub fn start_session(&mut self, full_spell: bool) {
        if self.cfg.active_book.is_empty() {
            self.status_msg = "请先在「选择词书」中选择词书并开启学习计划。".into();
            self.screen = Screen::BookPicker;
            return;
        }
        let path = PathBuf::from(&self.cfg.active_book);
        let words_vec = match book::load_book(&path) {
            Ok(w) => w,
            Err(e) => {
                self.status_msg = format!("加载词书失败: {e}");
                return;
            }
        };
        let book_name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("?").to_string();
        let (new_done, rev_done) = self.db.today_counts(&book_name);
        self.new_done = new_done;
        self.rev_done = rev_done;

        let today = db::today_day();
        let learned = self.db.learned_set(&book_name).unwrap_or_default();

        // 到期复习(待巩固优先),受今日剩余复习额度限制
        let rem_review = self.cfg.review_per_day.saturating_sub(rev_done);
        let mut items: Vec<LearnItem> = Vec::new();
        let mut review_idx: Vec<usize> = Vec::new();
        if rem_review > 0 {
            for w in self.db.due_reviews(&book_name, today, rem_review).unwrap_or_default() {
                let pre = self.db.get_card(&book_name, &w).map(|(s, _)| s).unwrap_or_default();
                review_idx.push(items.len());
                items.push(LearnItem::new(w, false, pre));
            }
        }
        // 新词(按原书顺序),受今日剩余新词额度限制
        let rem_new = self.cfg.new_per_day.saturating_sub(new_done);
        let mut new_idx: Vec<usize> = Vec::new();
        let mut added_new = 0u32;
        for w in &words_vec {
            if added_new >= rem_new {
                break;
            }
            if !learned.contains(&w.head) {
                new_idx.push(items.len());
                items.push(LearnItem::new(w.head.clone(), true, CardState::default()));
                added_new += 1;
            }
        }

        if items.is_empty() {
            self.status_msg = "今日学习计划已完成,暂无到期复习与新词。".into();
            return;
        }

        // 复习优先 + 0.7:0.3 加权引入(前半以复习为主)
        let pending_intro = weighted_merge(&review_idx, &new_idx);
        let planned_total = items.len();
        let words: HashMap<String, Word> = words_vec.into_iter().map(|w| (w.head.clone(), w)).collect();

        self.session = Some(Session {
            book_name,
            words,
            items,
            queue: VecDeque::new(),
            pending_intro,
            current: None,
            snapshot: None,
            phase: CardPhase::Front,
            peeked: false,
            spelling_input: String::new(),
            spelling_failed: false,
            cloze: None,
            pending_lag: None,
            last_outcome: None,
            planned_total,
            graduated_count: 0,
            full_spell,
            finished: false,
        });
        self.screen = Screen::Study;
        self.fill_working_set();
        self.next_card();
    }

    fn fill_working_set(&mut self) {
        if let Some(s) = self.session.as_mut() {
            while s.queue.len() < WORKING_SET {
                match s.pending_intro.pop_front() {
                    Some(idx) => s.queue.push_back(idx),
                    None => break,
                }
            }
        }
    }

    pub fn current_word(&self) -> Option<&Word> {
        let s = self.session.as_ref()?;
        let idx = s.current?;
        let head = &s.items.get(idx)?.word;
        s.words.get(head)
    }

    /// 该词本次是否走拼写关(认识卡后追加拼写卡)。
    /// 全拼写模式 → 所有词都过(认识卡 + 拼写卡,两倍卡量);否则按 spelling_mode + scope。
    fn spelling_on_for(&self, item: &LearnItem) -> bool {
        if self.session.as_ref().map(|s| s.full_spell).unwrap_or(false) {
            return true;
        }
        if !self.cfg.spelling_mode {
            return false;
        }
        match self.cfg.spelling_scope.as_str() {
            "all" => true,
            "new_weak" => item.pre.is_weak || item.was_new,
            _ => item.pre.is_weak, // weak:仅待巩固词
        }
    }

    fn next_card(&mut self) {
        let next = self.session.as_mut().and_then(|s| s.queue.pop_front());
        let Some(idx) = next else {
            if let Some(s) = self.session.as_mut() {
                s.finished = true;
                s.current = None;
            }
            return;
        };
        let spelling_on = self
            .session
            .as_ref()
            .map(|s| self.spelling_on_for(&s.items[idx]))
            .unwrap_or(false);
        let (head, speech, is_spell, snapshot, cloze) = {
            let s = self.session.as_ref().unwrap();
            let it = &s.items[idx];
            let head = it.word.clone();
            let w = s.words.get(&head);
            let speech = w.map(|w| self.speech_param(w)).unwrap_or_default();
            let is_spell = it.needs_spelling(spelling_on);
            // 拼写卡两种随机出:填词卡 / 例句挖空卡
            let cloze = if is_spell { pick_cloze(&head, w) } else { None };
            (head, speech, is_spell, it.clone(), cloze)
        };
        let accent = self.cfg.accent.clone();
        if let Some(s) = self.session.as_mut() {
            s.current = Some(idx);
            s.snapshot = Some(snapshot);
            s.phase = if is_spell { CardPhase::Spelling } else { CardPhase::Front };
            s.peeked = false;
            s.spelling_input.clear();
            s.spelling_failed = false;
            s.cloze = cloze;
            s.pending_lag = None;
            s.last_outcome = None;
        }
        self.player.play_word(&head, &speech, &accent);
    }

    fn speech_param(&self, w: &Word) -> String {
        if self.cfg.accent == "uk" {
            if !w.uk_speech.is_empty() { w.uk_speech.clone() } else { w.us_speech.clone() }
        } else {
            if !w.us_speech.is_empty() { w.us_speech.clone() } else { w.uk_speech.clone() }
        }
    }

    // ---------- 学习交互 ----------

    /// 顺序连读「单词 + 例句」。释义页和答案页都用它。
    fn play_word_and_example(&mut self) {
        let data = self.current_word().map(|w| {
            (
                w.head.clone(),
                self.speech_param(w),
                w.sentences.first().map(|s| s.en.clone()).unwrap_or_default(),
            )
        });
        let accent = self.cfg.accent.clone();
        if let Some((head, speech, example)) = data {
            self.player.play_word_and_text(&head, &speech, &example, &accent);
        }
    }

    /// 中键:释义 —— 展开英文例句,自动连读单词+例句,不出现任何中文。
    pub fn reveal(&mut self) {
        let was_front = self.session.as_ref().map(|s| s.phase == CardPhase::Front).unwrap_or(false);
        if let Some(s) = self.session.as_mut() {
            if s.phase == CardPhase::Front {
                s.phase = CardPhase::Revealed;
                s.peeked = true;
            }
        }
        if was_front {
            self.play_word_and_example();
        }
    }

    fn in_recognition_phase(&self) -> bool {
        matches!(
            self.session.as_ref().map(|s| s.phase),
            Some(CardPhase::Front) | Some(CardPhase::Revealed)
        )
    }

    /// 左键:不认识。
    pub fn mark_unknown(&mut self) {
        if self.in_recognition_phase() {
            self.answer_recognition(false);
        }
    }

    /// 右键:认识。
    pub fn mark_known(&mut self) {
        if self.in_recognition_phase() {
            self.answer_recognition(true);
        }
    }

    fn answer_recognition(&mut self, knew: bool) {
        let idx = match self.session.as_ref().and_then(|s| s.current) {
            Some(i) => i,
            None => return,
        };
        let spelling_on = self
            .session
            .as_ref()
            .map(|s| self.spelling_on_for(&s.items[idx]))
            .unwrap_or(false);
        let peeked = self.session.as_ref().map(|s| s.peeked).unwrap_or(false);
        if let Some(s) = self.session.as_mut() {
            let (outcome, lag) = s.items[idx].answer_recognition(knew, peeked, spelling_on);
            s.pending_lag = lag;
            s.last_outcome = Some(outcome);
            s.phase = CardPhase::Answered;
        }
        self.play_word_and_example();
    }

    pub fn spelling_input(&mut self, c: char) {
        if let Some(s) = self.session.as_mut() {
            if s.phase == CardPhase::Spelling {
                s.spelling_input.push(c);
            }
        }
    }
    pub fn spelling_backspace(&mut self) {
        if let Some(s) = self.session.as_mut() {
            if s.phase == CardPhase::Spelling {
                s.spelling_input.pop();
            }
        }
    }

    pub fn spelling_submit(&mut self) {
        let idx = match self.session.as_ref() {
            Some(s) if s.phase == CardPhase::Spelling => match s.current {
                Some(i) => i,
                None => return,
            },
            _ => return,
        };
        let (input, target) = {
            let s = self.session.as_ref().unwrap();
            (
                s.spelling_input.trim().to_lowercase(),
                s.items[idx].word.to_lowercase(),
            )
        };
        let correct = input == target && !input.is_empty();
        if let Some(s) = self.session.as_mut() {
            let (outcome, lag) = s.items[idx].answer_spelling(correct);
            s.pending_lag = lag;
            s.last_outcome = Some(outcome);
            s.spelling_failed = !correct;
            s.phase = CardPhase::Answered;
        }
        self.play_word_and_example();
    }

    /// 答案页「记错了」:把刚才误选的「认识」更正为不认识。
    /// 从作答前快照回滚,再按「不认识」重新处理,避免被当成已掌握。
    pub fn regrade_wrong(&mut self) {
        let answered = self.session.as_ref().map(|s| s.phase == CardPhase::Answered).unwrap_or(false);
        let already_wrong = matches!(
            self.session.as_ref().and_then(|s| s.last_outcome),
            Some(Outcome::Miss) | Some(Outcome::SpellFail)
        );
        if !answered || already_wrong {
            return;
        }
        let idx = match self.session.as_ref().and_then(|s| s.current) {
            Some(i) => i,
            None => return,
        };
        let spelling_on = self
            .session
            .as_ref()
            .map(|s| self.spelling_on_for(&s.items[idx]))
            .unwrap_or(false);
        let peeked = self.session.as_ref().map(|s| s.peeked).unwrap_or(false);
        if let Some(s) = self.session.as_mut() {
            if let Some(snap) = s.snapshot.clone() {
                s.items[idx] = snap; // 回滚到作答前
            }
            let (outcome, lag) = s.items[idx].answer_recognition(false, peeked, spelling_on);
            s.pending_lag = lag;
            s.last_outcome = Some(outcome);
            s.spelling_failed = false;
        }
        self.play_word_and_example();
    }

    /// 答案反馈页 → 应用调度并进入下一张。
    pub fn proceed(&mut self) {
        let answered = self.session.as_ref().map(|s| s.phase == CardPhase::Answered).unwrap_or(false);
        if !answered {
            return;
        }
        let idx = match self.session.as_ref().and_then(|s| s.current) {
            Some(i) => i,
            None => return,
        };
        let graduated = self.session.as_ref().map(|s| s.items[idx].graduated).unwrap_or(false);
        if graduated {
            self.finalize_graduation(idx);
        } else {
            // 按再现间隔插回队列(穿插)
            let lag = self.session.as_ref().and_then(|s| s.pending_lag).unwrap_or(2);
            if let Some(s) = self.session.as_mut() {
                let pos = lag.min(s.queue.len());
                s.queue.insert(pos, idx);
            }
        }
        self.fill_working_set();
        self.explanation = None;
        self.next_card();
    }

    /// 当日学会:按遗忘曲线安排跨天复习,落库 + 计数。
    fn finalize_graduation(&mut self, idx: usize) {
        let (book, word, was_new, pre, lapses, peeks) = {
            let s = self.session.as_ref().unwrap();
            let it = &s.items[idx];
            (s.book_name.clone(), it.word.clone(), it.was_new, it.pre.clone(), it.lapses_today, it.peeks_today)
        };
        let (st, interval) = srs::schedule_next(&pre, lapses, peeks);
        let due = db::today_day() + interval;
        let _ = self.db.upsert_card(&book, &word, &st, due);
        // 记录当天是否吃力(看释义/答错过),供统计还原「不记得的词」
        let grade = if lapses > 0 || peeks > 0 { "Hard" } else { "Easy" };
        let _ = self.db.log_review(&book, &word, grade, was_new);
        let (nd, rd) = self.db.today_counts(&book);
        self.new_done = nd;
        self.rev_done = rd;
        if let Some(s) = self.session.as_mut() {
            s.graduated_count += 1;
        }
    }

    pub fn replay_audio(&mut self) {
        let front = self.session.as_ref().map(|s| s.phase == CardPhase::Front).unwrap_or(true);
        if front {
            let data = self.current_word().map(|w| (w.head.clone(), self.speech_param(w)));
            let accent = self.cfg.accent.clone();
            if let Some((head, speech)) = data {
                self.player.play_word(&head, &speech, &accent);
            }
        } else {
            self.play_word_and_example();
        }
    }

    pub fn end_session(&mut self) {
        self.player.stop();
        self.session = None;
        self.explanation = None;
        self.screen = Screen::Menu;
    }

    // ---------- 词根讲解(异步) ----------

    pub fn request_explanation(&mut self) {
        let word = match self.current_word() {
            Some(w) => w.head.clone(),
            None => return,
        };
        if let Some(text) = self.db.get_explanation(&word) {
            self.explanation = Some(text);
            return;
        }
        if !self.cfg.llm_ready() {
            self.explanation = Some("尚未配置语言模型,请在「偏好设置」中填写 base_url / api_key / model。".into());
            return;
        }
        let (tx, rx) = mpsc::channel();
        let llm_cfg = self.cfg.llm.clone();
        let w = word.clone();
        std::thread::spawn(move || {
            let res = llm::explain_word(&llm_cfg, &w).map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
        self.explain_rx = Some(rx);
        self.explain_loading = true;
        self.explanation = Some("正在请求词根讲解,请稍候……".into());
    }

    /// 主循环每帧调用:接收异步讲解结果。
    pub fn poll_async(&mut self) {
        if let Some(rx) = &self.explain_rx {
            if let Ok(res) = rx.try_recv() {
                match res {
                    Ok(text) => {
                        if let Some(w) = self.current_word().map(|w| w.head.clone()) {
                            let _ = self.db.save_explanation(&w, &text);
                        }
                        self.explanation = Some(text);
                    }
                    Err(e) => self.explanation = Some(format!("讲解失败: {e}")),
                }
                self.explain_loading = false;
                self.explain_rx = None;
            }
        }
    }

    // ---------- 词书选择 / 设置 ----------

    pub fn pick_book(&mut self) {
        if let Some(b) = self.books.get(self.picker_idx) {
            self.cfg.active_book = b.path.to_string_lossy().to_string();
            let _ = config::save(&self.cfg);
            self.status_msg = format!("已开启学习计划:{}(共 {} 词)。", b.name, b.word_count);
            self.screen = Screen::Menu;
        }
    }

    pub fn save_config(&mut self) {
        let _ = config::save(&self.cfg);
    }
}

/// 复习占比目标:每天前半以复习为主。
const REVIEW_RATIO: f64 = 0.7;

/// 按比例加权合并复习词与新词:已产出的复习占比低于目标就先出复习,
/// 否则出新词;一方耗尽则全出另一方。复习词不足时自然过渡到新词。
fn weighted_merge(review: &[usize], new: &[usize]) -> VecDeque<usize> {
    let mut out = VecDeque::new();
    let (mut i, mut j) = (0, 0);
    let mut reviewed = 0usize;
    while i < review.len() || j < new.len() {
        let total = out.len();
        let want_review = (reviewed as f64) < REVIEW_RATIO * (total as f64 + 1.0);
        if i < review.len() && (want_review || j >= new.len()) {
            out.push_back(review[i]);
            i += 1;
            reviewed += 1;
        } else if j < new.len() {
            out.push_back(new[j]);
            j += 1;
        }
    }
    out
}

/// 大小写不敏感地把例句中的整词替换成空格线;非词边界/找不到则返回 None。
fn blank_word(sentence: &str, word: &str) -> Option<String> {
    let lower = sentence.to_lowercase();
    let lw = word.to_lowercase();
    if lw.is_empty() {
        return None;
    }
    let bytes = lower.as_bytes();
    let mut start = 0;
    while let Some(rel) = lower[start..].find(&lw) {
        let pos = start + rel;
        let end = pos + lw.len();
        let before_ok = pos == 0 || !bytes[pos - 1].is_ascii_alphabetic();
        let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphabetic();
        if before_ok && after_ok && sentence.is_char_boundary(pos) && sentence.is_char_boundary(end) {
            return Some(format!("{}______{}", &sentence[..pos], &sentence[end..]));
        }
        start = end;
    }
    None
}

/// 由单词哈希稳定地二选一:填词卡(None)/ 例句挖空卡(Some)。
/// 选挖空但该词不在任何例句里时回退为填词卡。
fn pick_cloze(word: &str, w: Option<&Word>) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    word.hash(&mut h);
    if h.finish() % 2 == 0 {
        return None; // 填词卡
    }
    let w = w?;
    w.sentences.iter().find_map(|s| blank_word(&s.en, word))
}

/// 暴露给 UI 的便捷访问。
impl App {
    pub fn session_progress(&self) -> (usize, usize) {
        self.session.as_ref().map(|s| (s.graduated_count, s.planned_total)).unwrap_or((0, 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weighted_merge_front_loads_reviews_and_drains() {
        let review: Vec<usize> = (0..7).collect();
        let new: Vec<usize> = (100..103).collect();
        let merged: Vec<usize> = weighted_merge(&review, &new).into_iter().collect();
        // 所有元素都在,不丢不重
        assert_eq!(merged.len(), review.len() + new.len());
        // 前半部分以复习为主(复习占比 >= 0.6)
        let half = merged.len() / 2;
        let rev_in_first_half = merged[..half].iter().filter(|x| **x < 100).count();
        assert!(rev_in_first_half * 10 >= half * 6, "前半应以复习为主");
    }

    #[test]
    fn weighted_merge_handles_empty_sides() {
        assert_eq!(weighted_merge(&[], &[1, 2]).len(), 2);
        assert_eq!(weighted_merge(&[1, 2], &[]).len(), 2);
        assert!(weighted_merge(&[], &[]).is_empty());
    }

    #[test]
    fn blank_word_replaces_whole_word_case_insensitive() {
        let s = blank_word("Our flight was Cancelled.", "cancelled").unwrap();
        assert!(s.contains("______"));
        assert!(!s.to_lowercase().contains("cancelled"));
        // 非整词不替换(scan 在 scanner 里不应命中 scan 边界外)
        assert!(blank_word("I can scan it.", "an").is_none());
    }
}
