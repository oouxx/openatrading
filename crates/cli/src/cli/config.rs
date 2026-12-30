//! CLI 配置入口：实现已收敛到 `openatrading_core::config`。

pub use openatrading_core::config::{
    cmd_init, validate_config, AppConfig, CronTomlConfig, DesktopTomlConfig, DiscordConfig,
    LarkConfig, McpServerTomlConfig, ServiceConfig, SlackConfig, SocialConfig, TelegramConfig,
};
