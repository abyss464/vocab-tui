//! 配置(TOML)。包含每日计划、口音、拼写模式、LLM 服务商设置。
//! 配置随时可改、即时生效,不影响已存进度。

use anyhow::Result;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 每日新词数
    pub new_per_day: u32,
    /// 每日复习数
    pub review_per_day: u32,
    /// 活动词书的绝对路径(空 = 未选)
    pub active_book: String,
    /// 口音:"us" 美音 / "uk" 英音
    pub accent: String,
    /// 拼写模式开关(在认识后追加拼写关)
    pub spelling_mode: bool,
    /// 拼写范围:"weak" 仅薄弱词 / "all" 全部 / "new_weak" 新词+薄弱
    pub spelling_scope: String,
    pub llm: LlmConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    /// OpenAI 兼容端点,如 https://api.openai.com/v1 。留空则词根讲解功能禁用。
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            new_per_day: 15,
            review_per_day: 50,
            active_book: String::new(),
            accent: "us".into(),
            spelling_mode: false,
            spelling_scope: "weak".into(),
            llm: LlmConfig::default(),
        }
    }
}

impl Default for LlmConfig {
    fn default() -> Self {
        // 默认留空待用户填写,程序不预设任何服务商。
        LlmConfig { base_url: String::new(), api_key: String::new(), model: String::new() }
    }
}

impl Config {
    pub fn llm_ready(&self) -> bool {
        !self.llm.base_url.is_empty() && !self.llm.api_key.is_empty() && !self.llm.model.is_empty()
    }
}

pub fn config_path() -> PathBuf {
    if let Some(pd) = ProjectDirs::from("", "", "vocab-tui") {
        return pd.config_dir().join("config.toml");
    }
    PathBuf::from("vocab-tui-config.toml")
}

pub fn load() -> Config {
    let path = config_path();
    match fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).unwrap_or_default(),
        Err(_) => {
            let cfg = Config::default();
            let _ = save(&cfg);
            cfg
        }
    }
}

pub fn save(cfg: &Config) -> Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, toml::to_string_pretty(cfg)?)?;
    Ok(())
}
