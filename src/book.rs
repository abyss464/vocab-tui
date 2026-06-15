//! 词书加载与解析。词书是逐行 JSON(JSONL),每行一个单词对象,
//! 结构来自 kajweb/dict(有道格式)。这里用 serde_json::Value 做容错提取,
//! 任何缺失字段都不会导致整本书加载失败。

use anyhow::{Context, Result};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Word {
    pub rank: i64,
    pub head: String,
    pub us_phone: String,
    pub uk_phone: String,
    /// 有道发音参数,如 "act&type=2"(美音)。拼成完整 URL 见 audio 模块。
    pub us_speech: String,
    pub uk_speech: String,
    pub trans: Vec<Trans>,
    pub sentences: Vec<Pair>,
    pub phrases: Vec<Pair>,
}

#[derive(Debug, Clone)]
pub struct Trans {
    pub pos: String,
    pub cn: String,
}

/// 英文 + 中文 的成对内容(例句 / 词组)。
#[derive(Debug, Clone)]
pub struct Pair {
    pub en: String,
    pub cn: String,
}

/// 已扫描到的词书条目(用于菜单展示)。
#[derive(Debug, Clone)]
pub struct BookEntry {
    pub name: String,
    pub path: PathBuf,
    pub word_count: usize,
}

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

fn parse_word(line: &str) -> Option<Word> {
    let v: Value = serde_json::from_str(line).ok()?;
    let head = v.get("headWord").and_then(Value::as_str)?.trim().to_string();
    if head.is_empty() {
        return None;
    }
    let rank = v.get("wordRank").and_then(Value::as_i64).unwrap_or(0);
    let c = v.pointer("/content/word/content").cloned().unwrap_or(Value::Null);

    let mut trans = Vec::new();
    if let Some(arr) = c.get("trans").and_then(Value::as_array) {
        for t in arr {
            let cn = s(t, "tranCn");
            if cn.is_empty() {
                continue;
            }
            trans.push(Trans { pos: s(t, "pos"), cn });
        }
    }

    let mut sentences = Vec::new();
    if let Some(arr) = c.pointer("/sentence/sentences").and_then(Value::as_array) {
        for it in arr {
            sentences.push(Pair { en: s(it, "sContent"), cn: s(it, "sCn") });
        }
    }

    let mut phrases = Vec::new();
    if let Some(arr) = c.pointer("/phrase/phrases").and_then(Value::as_array) {
        for it in arr {
            phrases.push(Pair { en: s(it, "pContent"), cn: s(it, "pCn") });
        }
    }

    Some(Word {
        rank,
        head,
        us_phone: s(&c, "usphone"),
        uk_phone: s(&c, "ukphone"),
        us_speech: s(&c, "usspeech"),
        uk_speech: s(&c, "ukspeech"),
        trans,
        sentences,
        phrases,
    })
}

/// 加载整本词书,按 wordRank 排序(原书顺序)。
pub fn load_book(path: &Path) -> Result<Vec<Word>> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("读取词书失败: {}", path.display()))?;
    let mut words: Vec<Word> = text.lines().filter_map(parse_word).collect();
    words.sort_by_key(|w| w.rank);
    Ok(words)
}

/// 只统计词数(用于菜单),不构建完整对象。
fn quick_count(path: &Path) -> usize {
    fs::read_to_string(path)
        .map(|t| t.lines().filter(|l| l.contains("\"headWord\"")).count())
        .unwrap_or(0)
}

/// 扫描目录下所有 .json 词书。排除程序自身产物(progress 等),
/// 只把含 headWord 的 JSONL 当作词书。
pub fn scan_books(dir: &Path) -> Result<Vec<BookEntry>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        // 抽样首行确认是词书
        let is_book = fs::File::open(&path)
            .ok()
            .and_then(|f| {
                use std::io::Read;
                let mut buf = [0u8; 256];
                let mut f = f;
                f.read(&mut buf).ok().map(|n| String::from_utf8_lossy(&buf[..n]).contains("headWord"))
            })
            .unwrap_or(false);
        if !is_book {
            continue;
        }
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("?").to_string();
        out.push(BookEntry { name, word_count: quick_count(&path), path });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_cet6_book() {
        // 词书在 crate 上级目录
        let path = std::path::Path::new("../CET6词书.json");
        if !path.exists() {
            eprintln!("跳过:未找到 {}", path.display());
            return;
        }
        let words = load_book(path).expect("加载词书");
        assert!(words.len() > 2000, "CET6 应有两千多词,实际 {}", words.len());
        // 抽查字段完整性:至少有词有中文释义和例句
        assert!(words.iter().any(|w| !w.trans.is_empty()), "应有中文释义");
        assert!(words.iter().any(|w| !w.sentences.is_empty()), "应有例句");
        assert!(words.iter().any(|w| !w.us_speech.is_empty()), "应有发音参数");
        // 排序:按 rank 升序
        assert!(words.windows(2).all(|w| w[0].rank <= w[1].rank));
    }
}
