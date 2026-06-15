//! 词根讲解:调用任意 OpenAI 兼容服务商(可配置 base_url / api_key / model)。
//! 不写死任何厂商。结果由调用方缓存进 DB。

use crate::config::LlmConfig;
use anyhow::{anyhow, Result};
use serde_json::json;
use std::time::Duration;

fn endpoint(base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    // 允许用户填到 /v1 或直接根地址
    if base.ends_with("/chat/completions") {
        base.to_string()
    } else if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    }
}

/// 同步请求词根/词源讲解。耗时操作,调用方应放后台线程。
pub fn explain_word(cfg: &LlmConfig, word: &str) -> Result<String> {
    if cfg.base_url.is_empty() || cfg.api_key.is_empty() || cfg.model.is_empty() {
        return Err(anyhow!("LLM 未配置"));
    }
    let prompt = format!(
        "请作为词源学专家,用简洁准确的中文讲解英文单词「{word}」。\
         严格按以下编号小节输出,每节简明扼要、避免空话:\n\
         1. 词根词缀拆解:把单词拆成词根/前后缀,逐部分给出含义。\n\
         2. 词源演变:从最早来源(希腊/拉丁/古英语等)到现代词义的演变脉络。\n\
         3. 同词根衍生:列 4-6 个同词根的单词或短语,各附极简释义(体现词根如何贯通)。\n\
         4. 实际用法:1-2 个地道搭配或例句(英文 + 中文),点明常见语境。\n\
         5. 领域联想:结合「计算机/IT」与「生物/医学」两个领域,\
         联想该词根或单词相关的专业术语(如有),帮助跨领域记忆;若某领域确无关联可省略。\n\
         6. 助记:一个便于记忆的联想、画面或口诀。\n\
         总长控制在 400 字以内。\n\
         重要:输出纯文本,不要使用任何 Markdown 标记(不要出现 #、*、**、`、- 等符号),\
         小节用「1. 标题:」这样的纯文本编号,小节之间用空行分隔。"
    );
    let body = json!({
        "model": cfg.model,
        "messages": [
            {"role": "system", "content": "你是严谨而简洁的英语词源讲解助手,擅长把词根与计算机、生物等领域术语关联起来帮助记忆。只输出纯文本,绝不使用 Markdown。"},
            {"role": "user", "content": prompt}
        ],
        "temperature": 0.4,
        "max_tokens": 900,
        "thinking_budget": 0
    });

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;
    let resp = client
        .post(endpoint(&cfg.base_url))
        .bearer_auth(&cfg.api_key)
        .json(&body)
        .send()?;
    let status = resp.status();
    let val: serde_json::Value = resp.json()?;
    if !status.is_success() {
        return Err(anyhow!("API 错误 {}: {}", status, val));
    }
    let text = val
        .pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("响应无 content 字段: {val}"))?;
    Ok(text.trim().to_string())
}
