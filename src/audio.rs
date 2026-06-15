//! TTS 发音。Player 持有当前 mpv 子进程句柄,每次新播放前先终止上一个,
//! 避免翻页后上一条音频仍在播放造成重叠。
//!
//! mpv 支持一次传多个 URL 顺序播放,用来实现「单词→例句」连读。
//! 单词用有道 dictvoice(英/美音);例句用 Google translate_tts
//! (有道接口对整句返回 500,无法合成)。无网或 mpv 缺失时静默失败。

use std::process::{Child, Command, Stdio};

/// 由有道发音参数(如 "act&type=2")拼出音频 URL。
fn url_from_speech(speech: &str) -> Option<String> {
    if speech.trim().is_empty() {
        return None;
    }
    Some(format!("https://dict.youdao.com/dictvoice?audio={speech}"))
}

/// 按单词 + 口音类型构造 URL(词书未带 speech 字段时兜底)。
fn url_from_word(word: &str, accent: &str) -> String {
    let t = if accent == "uk" { 1 } else { 2 };
    format!("https://dict.youdao.com/dictvoice?audio={word}&type={t}")
}

fn word_url(word: &str, speech: &str, accent: &str) -> String {
    url_from_speech(speech).unwrap_or_else(|| url_from_word(word, accent))
}

/// 例句读音:Google translate_tts(支持整句)。
fn text_url(text: &str, accent: &str) -> String {
    let tl = if accent == "uk" { "en-GB" } else { "en-US" };
    format!(
        "https://translate.google.com/translate_tts?ie=UTF-8&q={}&tl={tl}&client=tw-ob",
        urlencode(text)
    )
}

/// 发音播放器:同一时刻只保留一个 mpv 进程。
pub struct Player {
    current: Option<Child>,
}

impl Player {
    pub fn new() -> Player {
        Player { current: None }
    }

    /// 终止当前正在播放的 mpv(如果有)。
    pub fn stop(&mut self) {
        if let Some(mut child) = self.current.take() {
            let _ = child.kill();
            let _ = child.wait(); // 回收,避免僵尸进程
        }
    }

    /// 先停掉上一条,再把若干音频按顺序排进新的 mpv 播放队列。
    fn spawn(&mut self, urls: &[String]) {
        self.stop();
        if urls.is_empty() {
            return;
        }
        let mut cmd = Command::new("mpv");
        cmd.args([
            "--no-video",
            "--really-quiet",
            "--no-terminal",
            "--user-agent=Mozilla/5.0",
        ]);
        for u in urls {
            cmd.arg(u);
        }
        if let Ok(child) = cmd.stdout(Stdio::null()).stderr(Stdio::null()).stdin(Stdio::null()).spawn() {
            self.current = Some(child);
        }
    }

    /// 只播单词读音(用于卡片正面)。
    pub fn play_word(&mut self, word: &str, speech: &str, accent: &str) {
        self.spawn(&[word_url(word, speech, accent)]);
    }

    /// 顺序连读:先单词,再例句(例句为空则只读单词)。
    pub fn play_word_and_text(&mut self, word: &str, speech: &str, text: &str, accent: &str) {
        let mut urls = vec![word_url(word, speech, accent)];
        if !text.trim().is_empty() {
            urls.push(text_url(text, accent));
        }
        self.spawn(&urls);
    }
}

/// mpv 是否可用。
pub fn available() -> bool {
    Command::new("mpv").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok()
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
