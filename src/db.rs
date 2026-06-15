//! 进度持久化(SQLite)。存学习卡片状态、复习流水、词根讲解缓存。
//! 进度库独立于词书与配置,换词书/改计划都不丢数据。

use crate::srs::{CardState, Status};
use anyhow::Result;
use chrono::{Datelike, Local, NaiveDate};
use directories::ProjectDirs;
use rusqlite::{params, Connection};
use std::collections::HashSet;
use std::path::PathBuf;

pub struct Db {
    conn: Connection,
}

/// 单日学习明细(供统计页)。
pub struct DayStat {
    pub day: String,
    pub new_learned: u32,
    pub reviewed: u32,
    /// 当天「不记得」(看释义/答错过)的新词
    pub hard_new: Vec<String>,
    /// 当天「不记得」的旧词(复习词)
    pub hard_old: Vec<String>,
}

/// 今天的「纪元日序」(用于 due_day 比较)。
pub fn today_day() -> i64 {
    Local::now().date_naive().num_days_from_ce() as i64
}

fn today_str() -> String {
    Local::now().date_naive().to_string() // YYYY-MM-DD
}

pub fn db_path() -> PathBuf {
    if let Some(pd) = ProjectDirs::from("", "", "vocab-tui") {
        return pd.data_dir().join("progress.db");
    }
    PathBuf::from("vocab-tui-progress.db")
}

impl Db {
    pub fn open() -> Result<Db> {
        let path = db_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&path)?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS cards (
                book        TEXT NOT NULL,
                word        TEXT NOT NULL,
                status      TEXT NOT NULL DEFAULT 'New',
                ease        REAL NOT NULL DEFAULT 2.5,
                interval_days REAL NOT NULL DEFAULT 0,
                due_day     INTEGER NOT NULL DEFAULT 0,
                reps        INTEGER NOT NULL DEFAULT 0,
                lapses      INTEGER NOT NULL DEFAULT 0,
                is_weak     INTEGER NOT NULL DEFAULT 0,
                first_seen  TEXT NOT NULL,
                last_seen   TEXT NOT NULL,
                PRIMARY KEY (book, word)
            );
            CREATE TABLE IF NOT EXISTS reviews (
                id      INTEGER PRIMARY KEY AUTOINCREMENT,
                book    TEXT NOT NULL,
                word    TEXT NOT NULL,
                grade   TEXT NOT NULL,
                was_new INTEGER NOT NULL DEFAULT 0,
                day     TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS explanations (
                word TEXT PRIMARY KEY,
                text TEXT NOT NULL,
                day  TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_due ON cards(book, due_day);
            "#,
        )?;
        Ok(Db { conn })
    }

    pub fn get_card(&self, book: &str, word: &str) -> Option<(CardState, i64)> {
        self.conn
            .query_row(
                "SELECT status,ease,interval_days,due_day,reps,lapses,is_weak FROM cards WHERE book=?1 AND word=?2",
                params![book, word],
                |r| {
                    let status: String = r.get(0)?;
                    Ok((
                        CardState {
                            status: Status::from_str(&status),
                            ease: r.get(1)?,
                            interval_days: r.get(2)?,
                            reps: r.get(4)?,
                            lapses: r.get(5)?,
                            is_weak: r.get::<_, i64>(6)? != 0,
                        },
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .ok()
    }

    pub fn upsert_card(&self, book: &str, word: &str, st: &CardState, due_day: i64) -> Result<()> {
        let now = today_str();
        self.conn.execute(
            r#"INSERT INTO cards (book,word,status,ease,interval_days,due_day,reps,lapses,is_weak,first_seen,last_seen)
               VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10)
               ON CONFLICT(book,word) DO UPDATE SET
                 status=?3, ease=?4, interval_days=?5, due_day=?6, reps=?7, lapses=?8, is_weak=?9, last_seen=?10"#,
            params![
                book, word, st.status.as_str(), st.ease, st.interval_days, due_day,
                st.reps, st.lapses, st.is_weak as i64, now
            ],
        )?;
        Ok(())
    }

    pub fn log_review(&self, book: &str, word: &str, grade: &str, was_new: bool) -> Result<()> {
        self.conn.execute(
            "INSERT INTO reviews (book,word,grade,was_new,day) VALUES (?1,?2,?3,?4,?5)",
            params![book, word, grade, was_new as i64, today_str()],
        )?;
        Ok(())
    }

    /// 本书已建立卡片的所有单词(用于区分新词)。
    pub fn learned_set(&self, book: &str) -> Result<HashSet<String>> {
        let mut stmt = self.conn.prepare("SELECT word FROM cards WHERE book=?1")?;
        let rows = stmt.query_map(params![book], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// 到期的复习词(薄弱优先)。
    pub fn due_reviews(&self, book: &str, today: i64, limit: u32) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT word FROM cards WHERE book=?1 AND status!='New' AND due_day<=?2 \
             ORDER BY is_weak DESC, due_day ASC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![book, today, limit], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// 今日已完成的新词数 / 复习数(按 reviews 流水统计)。
    pub fn today_counts(&self, book: &str) -> (u32, u32) {
        let day = today_str();
        let new_done: u32 = self
            .conn
            .query_row(
                "SELECT COUNT(DISTINCT word) FROM reviews WHERE book=?1 AND day=?2 AND was_new=1",
                params![book, day],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let rev_done: u32 = self
            .conn
            .query_row(
                "SELECT COUNT(DISTINCT word) FROM reviews WHERE book=?1 AND day=?2 AND was_new=0",
                params![book, day],
                |r| r.get(0),
            )
            .unwrap_or(0);
        (new_done, rev_done)
    }

    pub fn count(&self, book: &str, where_clause: &str) -> u32 {
        let sql = format!("SELECT COUNT(*) FROM cards WHERE book=?1 AND {where_clause}");
        self.conn.query_row(&sql, params![book], |r| r.get(0)).unwrap_or(0)
    }

    pub fn weak_count(&self, book: &str) -> u32 {
        self.count(book, "is_weak=1")
    }
    pub fn known_count(&self, book: &str) -> u32 {
        self.count(book, "status='Known'")
    }
    pub fn seen_count(&self, book: &str) -> u32 {
        self.count(book, "1=1")
    }

    /// 连续学习天数(以有复习记录的自然日计)。
    pub fn streak(&self) -> u32 {
        let mut days: Vec<String> = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare("SELECT DISTINCT day FROM reviews ORDER BY day DESC") {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                days = rows.filter_map(|r| r.ok()).collect();
            }
        }
        let mut streak = 0u32;
        let mut cursor = Local::now().date_naive();
        for d in days {
            if let Ok(date) = d.parse::<NaiveDate>() {
                if date == cursor {
                    streak += 1;
                    cursor = cursor.pred_opt().unwrap_or(cursor);
                } else if date == cursor.pred_opt().unwrap_or(cursor) {
                    // 今天还没学,但昨天学了:从昨天起算
                    streak += 1;
                    cursor = date.pred_opt().unwrap_or(date);
                } else {
                    break;
                }
            }
        }
        streak
    }

    /// 某书最近若干个有记录的自然日(降序)。
    pub fn recent_days(&self, book: &str, limit: u32) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT DISTINCT day FROM reviews WHERE book=?1 ORDER BY day DESC LIMIT ?2")
        {
            if let Ok(rows) = stmt.query_map(params![book, limit], |r| r.get::<_, String>(0)) {
                out = rows.filter_map(|r| r.ok()).collect();
            }
        }
        out
    }

    fn day_words(&self, book: &str, day: &str, was_new: i64, hard_only: bool) -> Vec<String> {
        let sql = if hard_only {
            "SELECT DISTINCT word FROM reviews WHERE book=?1 AND day=?2 AND was_new=?3 AND grade='Hard'"
        } else {
            "SELECT DISTINCT word FROM reviews WHERE book=?1 AND day=?2 AND was_new=?3"
        };
        let mut out = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(sql) {
            if let Ok(rows) = stmt.query_map(params![book, day, was_new], |r| r.get::<_, String>(0)) {
                out = rows.filter_map(|r| r.ok()).collect();
            }
        }
        out
    }

    /// 每日明细:学了多少新词/复习词,以及当天「不记得」(吃力)的新词/旧词。
    pub fn daily_stats(&self, book: &str, days: u32) -> Vec<DayStat> {
        self.recent_days(book, days)
            .into_iter()
            .map(|day| {
                let new_learned = self.day_words(book, &day, 1, false).len() as u32;
                let reviewed = self.day_words(book, &day, 0, false).len() as u32;
                let hard_new = self.day_words(book, &day, 1, true);
                let hard_old = self.day_words(book, &day, 0, true);
                DayStat { day, new_learned, reviewed, hard_new, hard_old }
            })
            .collect()
    }

    /// 词汇量曲线:按日升序的「累计已学新词数」。
    pub fn vocab_curve(&self, book: &str) -> Vec<(String, u64)> {
        let mut per_day: Vec<(String, u64)> = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT day, COUNT(DISTINCT word) FROM reviews WHERE book=?1 AND was_new=1 GROUP BY day ORDER BY day ASC",
        ) {
            if let Ok(rows) = stmt.query_map(params![book], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64))) {
                per_day = rows.filter_map(|r| r.ok()).collect();
            }
        }
        let mut acc = 0u64;
        per_day
            .into_iter()
            .map(|(day, n)| {
                acc += n;
                (day, acc)
            })
            .collect()
    }

    pub fn get_explanation(&self, word: &str) -> Option<String> {
        self.conn
            .query_row("SELECT text FROM explanations WHERE word=?1", params![word], |r| r.get(0))
            .ok()
    }

    pub fn save_explanation(&self, word: &str, text: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO explanations (word,text,day) VALUES (?1,?2,?3) \
             ON CONFLICT(word) DO UPDATE SET text=?2, day=?3",
            params![word, text, today_str()],
        )?;
        Ok(())
    }
}
