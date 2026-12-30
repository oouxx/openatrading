//! 编译时通道清单。
//!
//! 供 CLI 展示各通道的编译状态。

/// 通道编译时信息。
#[derive(Debug, Clone)]
pub struct ChannelEntry {
    /// 显示名称
    pub name: &'static str,
    /// 配置键名
    pub config_key: &'static str,
    /// 当前二进制是否编译了此通道
    pub compiled: bool,
}

/// 返回当前二进制中所有已知通道的编译状态。
pub fn compiled_channels() -> Vec<ChannelEntry> {
    vec![
        ChannelEntry {
            name: "Telegram",
            config_key: "telegram",
            compiled: cfg!(feature = "channel-telegram"),
        },
        ChannelEntry {
            name: "Discord",
            config_key: "discord",
            compiled: cfg!(feature = "channel-discord"),
        },
        ChannelEntry {
            name: "Slack",
            config_key: "slack",
            compiled: cfg!(feature = "channel-slack"),
        },
        ChannelEntry {
            name: "Lark",
            config_key: "lark",
            compiled: cfg!(feature = "channel-lark"),
        },
    ]
}
