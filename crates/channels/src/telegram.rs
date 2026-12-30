//! Telegram 单向通知发送（`NotificationSender`）。
//!
//! 双向交互由 `core::social::telegram_bot::TelegramBot` 负责。

use crate::NotificationSender;
use anyhow::{Context, Result};
use async_trait::async_trait;
use std::sync::Arc;

pub struct TelegramChannel {
    bot_token: String,
    chat_id: String,
    client: Arc<reqwest::Client>,
}

impl TelegramChannel {
    pub fn new(bot_token: String, chat_id: String) -> Self {
        Self {
            bot_token,
            chat_id,
            client: Arc::new(reqwest::Client::new()),
        }
    }
}

#[async_trait]
impl NotificationSender for TelegramChannel {
    async fn send_text(&self, text: &str) -> Result<()> {
        let url = format!("https://api.telegram.org/bot{}/sendMessage", self.bot_token);
        let stripped = text.replace(['*', '_'], "");
        let resp = self
            .client
            .post(&url)
            .json(&serde_json::json!({
                "chat_id": self.chat_id,
                "text": stripped,
            }))
            .send()
            .await
            .context("telegram sendMessage request failed")?;

        let status = resp.status();
        if status.is_client_error() || status.is_server_error() {
            let body = resp.text().await.unwrap_or_default();
            anyhow::bail!("telegram sendMessage returned {status}: {body}");
        }
        Ok(())
    }
}
