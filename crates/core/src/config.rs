//! 配置类型定义。
//!
//! 包含 Social 通知配置等跨 crate 共享的类型。

use anyhow::Result;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
pub struct SocialConfig {
    #[serde(default)]
    pub notify_channel: Option<String>,
    #[serde(default)]
    pub telegram: Option<TelegramConfig>,
    #[serde(default)]
    pub discord: Option<DiscordConfig>,
    #[serde(default)]
    pub slack: Option<SlackConfig>,
    #[serde(default)]
    pub lark: Option<LarkConfig>,
    #[serde(default = "default_true")]
    pub notify_on_collect: bool,
    #[serde(default = "default_true")]
    pub notify_on_news: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TelegramConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub bot_polling: bool,
    /// 边生成边编辑消息（流式）；关闭则生成完再一次性发送。
    #[serde(default = "default_true")]
    pub streaming: bool,
    pub bot_token: Option<String>,
    pub chat_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DiscordConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub bot_token: Option<String>,
    pub channel_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SlackConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub bot_token: Option<String>,
    pub channel: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LarkConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub app_id: Option<String>,
    pub app_secret: Option<String>,
    pub receive_id: Option<String>,
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub roles: Vec<crate::roles::RoleConfig>,
    pub service: ServiceConfig,
    pub cron: Option<CronTomlConfig>,
    pub social: Option<SocialConfig>,
    pub mcp_server: McpServerTomlConfig,
    /// 桌面端行为（`[desktop]`），对 GPUI 桌面端生效。
    pub desktop: Option<DesktopTomlConfig>,
}

/// 桌面端行为配置。
#[derive(Debug, Clone, Deserialize)]
pub struct DesktopTomlConfig {
    /// 关闭窗口后保持进程存活（托盘常驻），自动化任务与 agent 继续在后台运行。
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// 在桌面端启动 MCP server（复用 `[mcp_server].bind`）。默认关闭。
    #[serde(default)]
    pub mcp_server: bool,
    /// 在桌面端启动 Telegram 交互 bot（复用 `[social.telegram]` 凭据）。默认关闭。
    #[serde(default)]
    pub telegram_bot: bool,
}

impl Default for DesktopTomlConfig {
    fn default() -> Self {
        Self {
            close_to_tray: true,
            mcp_server: false,
            telegram_bot: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct McpServerTomlConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_mcp_bind")]
    pub bind: String,
}

impl Default for McpServerTomlConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            bind: default_mcp_bind(),
        }
    }
}

fn default_mcp_bind() -> String {
    "0.0.0.0:8082".to_string()
}

#[derive(Debug, Deserialize)]
struct RawConfig {
    #[serde(default)]
    roles: Vec<crate::roles::RoleConfig>,
    #[serde(default)]
    service: Option<ServiceConfig>,
    #[serde(default)]
    cron: Option<CronTomlConfig>,
    #[serde(default)]
    social: Option<SocialConfig>,
    #[serde(default)]
    mcp_server: Option<McpServerTomlConfig>,
    #[serde(default)]
    desktop: Option<DesktopTomlConfig>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServiceConfig {
    #[serde(default = "default_db_path")]
    pub db_path: String,
    #[serde(default = "default_web_bind")]
    pub web_bind: String,
    /// `/app?secret=...` 的入口密码（支持 `${ENV}`）；空 = 不做门槛。
    #[serde(default)]
    pub app_secret: Option<String>,
}

fn default_db_path() -> String {
    "data.db".to_string()
}

fn default_web_bind() -> String {
    "0.0.0.0:8080".to_string()
}

#[derive(Debug, Clone, Deserialize)]
pub struct CronTomlConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_collection_schedule")]
    pub collection_schedule: String,
    #[serde(default = "default_news_schedule")]
    pub news_schedule: String,
}

fn substitute_env(content: &str) -> String {
    shellexpand::full(content)
        .unwrap_or_else(|_| content.into())
        .into()
}

fn default_collection_schedule() -> String {
    "0 0 18 * * 1-5".to_string()
}
fn default_news_schedule() -> String {
    "0 */5 9-15 * * 1-5".to_string()
}

impl AppConfig {
    /// 三层作用域配置合并（类似 Claude 的 ~/.claude/ + .claude/ 模式）:
    /// 1. 内置默认值（struct defaults）
    /// 2. 用户配置: {atrading_home}/config.toml
    /// 3. 项目配置: cwd/.atrading/config.toml（覆盖用户配置，类似 Claude 的 .claude/）
    pub fn load() -> Result<Self> {
        let home = crate::atrading_home();
        crate::log::info!(?home, "Loading config from home");

        let mut merged = Self {
            roles: Vec::new(),
            service: ServiceConfig {
                db_path: default_db_path(),
                web_bind: default_web_bind(),
                app_secret: None,
            },
            cron: None,
            social: None,
            mcp_server: McpServerTomlConfig::default(),
            desktop: None,
        };

        // Load config from {atrading_home}/config.toml
        let home_cfg = home.join("config.toml");
        if let Some(cfg) = Self::load_from(&home_cfg) {
            merged.merge(cfg);
        }

        // Layer 3: Project-level config from cwd/.atrading/config.toml
        if let Ok(cwd) = std::env::current_dir() {
            let project_cfg_path = cwd.join(".atrading").join("config.toml");
            // OPENATRADING_HOME 指向项目根时 home 配置与项目配置是同一个文件，
            // 跳过重复加载与重复的未知字段告警。
            if project_cfg_path.exists() && project_cfg_path != home_cfg {
                crate::log::info!("Loading project config from {}", project_cfg_path.display());
                if let Some(cfg) = Self::load_from(&project_cfg_path) {
                    merged.merge(cfg);
                }
                validate_config(&project_cfg_path);
            }
        }

        // 配置校验：检查未知字段
        validate_config(&home.join("config.toml"));

        Ok(merged)
    }

    fn load_from(config_path: &Path) -> Option<Self> {
        let content = match std::fs::read_to_string(config_path) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => {
                eprintln!("跳过 {}: {e}", config_path.display());
                return None;
            }
        };
        let content = substitute_env(&content);
        let raw: RawConfig = match toml::from_str(&content) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("跳过 {} (解析错误): {e}", config_path.display());
                return None;
            }
        };
        Some(Self {
            roles: raw.roles,
            service: raw.service.unwrap_or_else(|| ServiceConfig {
                db_path: default_db_path(),
                web_bind: default_web_bind(),
                app_secret: None,
            }),
            cron: raw.cron,
            social: raw.social,
            mcp_server: raw.mcp_server.unwrap_or_default(),
            desktop: raw.desktop,
        })
    }

    fn merge(&mut self, other: Self) {
        // 项目配置通常只写 db_path / web_bind。`[service]` 是整段覆盖，
        // 但 `app_secret` 只在用户配置里写，别被项目配置顺手清掉。
        let app_secret = self.service.app_secret.take();
        self.service = other.service;
        if self.service.app_secret.is_none() {
            self.service.app_secret = app_secret;
        }
        if other.cron.is_some() {
            self.cron = other.cron;
        }
        if other.social.is_some() {
            self.social = other.social;
        }
        if other.desktop.is_some() {
            self.desktop = other.desktop;
        }
        for entry in other.roles {
            self.roles.retain(|e| e.name != entry.name);
            self.roles.push(entry);
        }
        self.mcp_server = other.mcp_server;
    }

    pub fn config_path() -> PathBuf {
        crate::atrading_home().join("config.toml")
    }

    /// Read LLM provider from config.
    pub fn social_notify_channel(&self) -> Option<&str> {
        self.social.as_ref()?.notify_channel.as_deref()
    }
    pub fn social_telegram(&self) -> Option<&TelegramConfig> {
        self.social.as_ref()?.telegram.as_ref()
    }
    pub fn social_discord(&self) -> Option<&DiscordConfig> {
        self.social.as_ref()?.discord.as_ref()
    }
    /// Write one key under `section` to config.toml.
    /// `section` is a dotted path, e.g. "service" or "social.telegram".
    /// Uses `toml_edit` for round-trip preserving comments and section style.
    pub fn set_value(section: &str, key: &str, value: &str) -> Result<()> {
        Self::edit(section, |table| {
            table.insert(key, value.into());
            Ok(())
        })
    }

    /// 写一个布尔值（`set_value` 只接受字符串，布尔值会被写成字符串）。
    pub fn set_bool(section: &str, key: &str, value: bool) -> Result<()> {
        Self::edit(section, |table| {
            table.insert(key, toml_edit::value(value));
            Ok(())
        })
    }

    /// 读取 → 修改 → 写回 config.toml，保留注释与段落结构。
    fn edit(section: &str, apply: impl FnOnce(&mut toml_edit::Table) -> Result<()>) -> Result<()> {
        let path = Self::config_path();
        let content = std::fs::read_to_string(&path).unwrap_or_default();
        let mut doc: toml_edit::DocumentMut = content.parse().unwrap_or_default();

        // Navigate/create sub-tables along the dotted section path
        let mut current = doc.as_table_mut();
        for part in section.split('.') {
            if !current.contains_table(part) {
                current.insert(part, toml_edit::table());
            }
            current = current
                .entry(part)
                .or_insert(toml_edit::table())
                .as_table_mut()
                .ok_or_else(|| anyhow::anyhow!("section {section} is not a table"))?;
        }

        apply(current)?;

        std::fs::write(&path, doc.to_string())?;
        Ok(())
    }
}

pub fn cmd_init() -> Result<()> {
    let created = crate::init::ensure_initialized()?;
    let atrading = crate::atrading_home();
    if created {
        eprintln!("✅ 已初始化 {}", atrading.display());
        eprintln!("   配置文件: {}", atrading.join("config.toml").display());
        eprintln!("   (可运行 `openatrading skills install` 安装 pi-rs 技能)");
    } else {
        eprintln!("{} 已存在，跳过初始化", atrading.display());
    }
    Ok(())
}

/// 校验配置文件中是否有未知字段。
pub fn validate_config(path: &Path) {
    let content = match std::fs::read_to_string(path) {
        Ok(c) => c,
        Err(_) => return,
    };

    let parsed: Result<toml::Value, _> = content.parse();
    let Ok(table) = parsed else { return };
    let Some(table) = table.as_table() else {
        return;
    };

    let known: std::collections::HashSet<&str> = [
        "roles",
        "service",
        "cron",
        "social",
        "mcp_server",
        "desktop",
    ]
    .into();

    for key in table.keys() {
        if !known.contains(key.as_str()) {
            eprintln!(
                "⚠ 配置文件中存在未知字段: {key}\n   {}\n   请检查拼写或删除该字段",
                path.display()
            );
        }
    }
}
