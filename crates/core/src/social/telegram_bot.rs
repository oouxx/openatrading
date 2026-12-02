use anyhow::Result;
use pi_coding_agent::core::agent_session::PromptOptions;
use pi_coding_agent::core::model_registry::ModelRegistry;
use pi_coding_agent::core::settings_manager::SettingsManager;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::Mutex;

use crate::context::AppContext;
use crate::llm::SessionHandle;
use crate::social::current_model_display;
use crate::social::telegram_render;

/// 流式刷新的最小间隔：Telegram 对同一消息的 edit 有频率限制，1.2s 足够顺滑。
const STREAM_EDIT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(1200);
/// 检查节拍：事件到达后最多再等这么久才触发一次 edit。
const STREAM_TICK: std::time::Duration = std::time::Duration::from_millis(250);
/// 流式预览的 UTF-16 上限（低于 4096，留出标签余量）。
const STREAM_PREVIEW_UTF16: usize = 3900;

pub struct TelegramBotConfig {
    pub bot_token: String,
    pub chat_id: String,
    /// 边生成边编辑消息；关闭则等整轮结束再发。
    pub streaming: bool,
}

pub struct TelegramBot {
    bot_token: String,
    chat_id: String,
    ctx: AppContext,
    /// 是否流式编辑消息。
    streaming: bool,
    /// 当前对话的 pi-rs 会话 id；`None` = 下一条消息新建。
    ///
    /// 会话内容由 pi-rs 自己持久化（`$PI_RS_HOME/agent/sessions/*.jsonl`），
    /// 这里只记「现在在跟哪条会话聊」：`/new` 会让它归位。
    session_id: Arc<Mutex<Option<String>>>,
    client: reqwest::Client,
}

#[derive(Deserialize)]
struct Update {
    update_id: i64,
    message: Option<TgMessage>,
    callback_query: Option<TgCallbackQuery>,
}

#[derive(Deserialize)]
struct TgCallbackQuery {
    id: String,
    #[serde(default)]
    data: Option<String>,
    #[serde(default)]
    message: Option<TgCallbackMessage>,
}

#[derive(Deserialize)]
struct TgCallbackMessage {
    message_id: i64,
    chat: TgChat,
}

#[derive(Deserialize)]
struct TgMessage {
    chat: TgChat,
    text: Option<String>,
}

#[derive(Deserialize)]
struct TgChat {
    id: i64,
}

#[derive(Deserialize)]
struct GetUpdatesResponse {
    ok: bool,
    error_code: Option<i64>,
    description: Option<String>,
    result: Option<Vec<Update>>,
}

#[derive(Deserialize)]
struct SendMessageResponse {
    #[serde(default)]
    ok: bool,
    error_code: Option<i64>,
    description: Option<String>,
    result: Option<TgMessageObj>,
}

#[derive(Deserialize)]
struct TgMessageObj {
    message_id: i64,
}

// ── /model 交互菜单（Inline Keyboard） ──────────

const MODEL_BUTTONS_PER_ROW: usize = 2;
const MAX_MODELS_SHOWN: usize = 60;

/// 转义 legacy Markdown 的下划线（未配对的 `_` 会导致 Telegram 400）。
fn md_sanitize(s: &str) -> String {
    s.replace('_', "\\_")
}

#[derive(Clone)]
struct InlineButton {
    text: String,
    callback_data: String,
}

fn to_rows(buttons: Vec<InlineButton>, per_row: usize) -> Vec<Vec<InlineButton>> {
    buttons
        .chunks(per_row)
        .map(<[InlineButton]>::to_vec)
        .collect()
}

fn keyboard_json(rows: &[Vec<InlineButton>]) -> serde_json::Value {
    let grid: Vec<Vec<serde_json::Value>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|b| {
                    serde_json::json!({
                        "text": b.text.clone(),
                        "callback_data": b.callback_data.clone(),
                    })
                })
                .collect()
        })
        .collect();
    serde_json::json!({ "inline_keyboard": grid })
}

/// 确定性模型目录：按 provider 分组排序，model 按 id 排序去重。
/// callback_data 用下标回查，渲染与回调使用同一构建逻辑，保证下标一致。
fn model_catalog() -> Vec<(String, Vec<(String, String)>)> {
    // `/model` 可能在第一条消息之前就被调用，先确保内建 provider / 模型目录已注册
    // （幂等：清空后重新注册），否则菜单里只有测试 provider。
    pi_coding_agent::pi_agent_core::pi_ai::providers::register_builtins::register_built_in_api_providers();
    let registry = ModelRegistry::new(ModelRegistry::builtin_models_list());
    let mut grouped: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for m in registry.get_models() {
        let entry = grouped.entry(m.provider.clone()).or_default();
        if entry.iter().all(|(_, id)| id != &m.id) {
            entry.push((m.name.clone(), m.id.clone()));
        }
    }
    for list in grouped.values_mut() {
        list.sort_by(|a, b| a.1.cmp(&b.1));
    }
    grouped.into_iter().collect()
}

fn provider_buttons() -> Vec<InlineButton> {
    model_catalog()
        .iter()
        .enumerate()
        .map(|(i, (provider, _))| InlineButton {
            text: provider.clone(),
            callback_data: format!("mp:{i}"),
        })
        .collect()
}

/// 构建某供应商的模型选择菜单：返回（消息文本，键盘行）。
fn model_menu_rows(
    p_idx: usize,
    provider: &str,
    models: &[(String, String)],
) -> (String, Vec<Vec<InlineButton>>) {
    // 当前模型显示为 `provider/model_id`，用于在当前项上加 ✅
    let current_id = current_model_display()
        .split_once('/')
        .map(|(_, id)| id.to_string());

    let shown = models.len().min(MAX_MODELS_SHOWN);
    let buttons: Vec<InlineButton> = models[..shown]
        .iter()
        .enumerate()
        .map(|(i, (name, id))| {
            let mark = if current_id.as_deref() == Some(id.as_str()) {
                "✅ "
            } else {
                ""
            };
            InlineButton {
                text: format!("{mark}{name}"),
                callback_data: format!("ms:{p_idx}:{i}"),
            }
        })
        .collect();

    let mut rows = to_rows(buttons, MODEL_BUTTONS_PER_ROW);
    rows.push(vec![InlineButton {
        text: "« 返回供应商".to_string(),
        callback_data: "mr".to_string(),
    }]);

    let truncated = if models.len() > MAX_MODELS_SHOWN {
        format!("\n\n_(仅显示前 {MAX_MODELS_SHOWN} 个)_")
    } else {
        String::new()
    };
    let text = format!(
        "供应商: *{}*\n当前模型: *{}*\n\n选择模型:{truncated}",
        md_sanitize(provider),
        md_sanitize(&current_model_display())
    );
    (text, rows)
}

impl TelegramBot {
    pub fn new(config: TelegramBotConfig, ctx: AppContext) -> Self {
        Self {
            bot_token: config.bot_token,
            chat_id: config.chat_id,
            streaming: config.streaming,
            ctx,
            session_id: Arc::new(Mutex::new(None)),
            client: reqwest::Client::new(),
        }
    }

    pub async fn register_commands(&self) -> Result<()> {
        let url = format!(
            "https://api.telegram.org/bot{}/setMyCommands",
            self.bot_token
        );
        let resp = self
            .client
            .post(&url)
            .json(&serde_json::json!({
                "commands": [
                    {
                        "command": "model",
                        "description": "查看并切换模型（弹出选择菜单）"
                    },
                    {
                        "command": "new",
                        "description": "开始新对话"
                    }
                ]
            }))
            .send()
            .await?;

        if resp.status().is_success() {
            crate::log::info!("[telegram-bot] registered commands: /model /new");
        } else {
            let body = resp.text().await.unwrap_or_default();
            crate::log::warn!("[telegram-bot] failed to register commands: {body}");
        }
        Ok(())
    }

    /// 无限轮询（gateway 宿主使用，进程退出才停止）。
    pub async fn start_polling(&self) -> Result<()> {
        // 保持发送端存活，轮询循环不会因为通道关闭而提前退出。
        let (_tx, rx) = tokio::sync::watch::channel(false);
        self.poll_loop(rx).await
    }

    /// 可由宿主随时停止的轮询（桌面端设置开关）。
    pub async fn start_polling_with_shutdown(
        &self,
        shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Result<()> {
        self.poll_loop(shutdown).await
    }

    async fn poll_loop(&self, mut shutdown: tokio::sync::watch::Receiver<bool>) -> Result<()> {
        self.register_commands().await?;

        let mut offset: i64 = 0;

        crate::log::info!("[telegram-bot] polling started");

        loop {
            let url = format!(
                "https://api.telegram.org/bot{}/getUpdates?offset={}&timeout=30",
                self.bot_token, offset
            );

            // 长轮询最多挂 30s，select 让停止信号不必等上游返回。
            let resp = tokio::select! {
                _ = shutdown.changed() => {
                    crate::log::info!("[telegram-bot] polling stopped");
                    return Ok(());
                }
                resp = self.client.get(&url).send() => resp,
            };

            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    crate::log::error!("[telegram-bot] getUpdates error: {e}");
                    if wait_or_stop(&mut shutdown, 5).await {
                        return Ok(());
                    }
                    continue;
                }
            };

            let text = match resp.text().await {
                Ok(t) => t,
                Err(e) => {
                    crate::log::error!("[telegram-bot] read response body error: {e}");
                    if wait_or_stop(&mut shutdown, 5).await {
                        return Ok(());
                    }
                    continue;
                }
            };

            let body: GetUpdatesResponse = match serde_json::from_str(&text) {
                Ok(b) => b,
                Err(e) => {
                    crate::log::error!(
                        "[telegram-bot] parse error: {e}, body: {}",
                        &text[..text.len().min(500)]
                    );
                    if wait_or_stop(&mut shutdown, 5).await {
                        return Ok(());
                    }
                    continue;
                }
            };

            if !body.ok {
                let desc = body.description.as_deref().unwrap_or("unknown");
                let code = body
                    .error_code
                    .map_or_else(|| "-".into(), |c| c.to_string());
                crate::log::error!("[telegram-bot] getUpdates returned error {code}: {desc}");
                let backoff = if body.error_code == Some(409) {
                    crate::log::warn!(
                        "[telegram-bot] multiple bot instances detected, backing off for 30s"
                    );
                    30
                } else {
                    5
                };
                if wait_or_stop(&mut shutdown, backoff).await {
                    return Ok(());
                }
                continue;
            }

            if let Some(updates) = body.result {
                for update in updates {
                    offset = update.update_id + 1;

                    // 按钮点击：必须 answerCallbackQuery，否则客户端转圈
                    if let Some(cb) = update.callback_query {
                        let in_chat = cb
                            .message
                            .as_ref()
                            .map(|m| m.chat.id.to_string() == self.chat_id)
                            .unwrap_or(false);
                        if !in_chat {
                            let _ = self.answer_callback(&cb.id, None).await;
                            continue;
                        }
                        if let Err(e) = self.handle_callback(&cb).await {
                            crate::log::error!("[telegram-bot] handle_callback error: {e}");
                        }
                        continue;
                    }

                    if let Some(msg) = update.message {
                        if let Some(text) = msg.text {
                            if msg.chat.id.to_string() != self.chat_id {
                                continue;
                            }

                            if let Err(e) = self.handle_message(&text).await {
                                crate::log::error!("[telegram-bot] handle_message error: {e}");
                            }
                        }
                    }
                }
            }
        }
    }

    async fn handle_message(&self, text: &str) -> Result<()> {
        let trimmed = text.trim();

        // 普通消息：在当前对话里直接问；没有对话就建一条。
        if !trimmed.starts_with('/') {
            let msg_id = self.send_message("🤔 正在思考...").await?;
            if let Err(e) = self.ask(trimmed, msg_id).await {
                self.edit_message(msg_id, &format!("❌ 处理失败: {e}"))
                    .await?;
            }
            return Ok(());
        }

        let cmd = trimmed.split_whitespace().next().unwrap_or(trimmed);

        match cmd {
            "/new" => {
                if let Some(id) = self.session_id.lock().await.take() {
                    self.ctx.pool.close_session(&id).await;
                }
                self.send_message("🆕 已开始新对话（上一段对话保留在会话列表）")
                    .await?;
            }
            "/model" => {
                let text = format!(
                    "当前模型: *{}*\n\n选择模型供应商:",
                    md_sanitize(&current_model_display())
                );
                let rows = to_rows(provider_buttons(), 2);
                self.send_message_with_keyboard(&text, &rows).await?;
            }
            _ => {
                self.send_message(
                    "未知命令。直接发送消息即可与 agent 对话。\n可用命令:\n/new — 开始新对话\n/model — 查看/切换模型（弹出菜单）",
                )
                .await?;
            }
        }

        Ok(())
    }

    /// 当前对话的会话：内存里有就用，没有就新建。
    ///
    /// 池里的 actor 被驱逐时按 id 从磁盘续上（pi-rs 的 session 持久化）。
    async fn session(&self) -> Result<SessionHandle> {
        if let Some(id) = self.session_id.lock().await.clone() {
            match self.ctx.pool.get_or_resume(&id).await {
                Ok(handle) => return Ok(handle),
                Err(e) => crate::log::warn!("[telegram-bot] resume {id} failed: {e}"),
            }
        }

        let cwd = std::env::current_dir()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let id = self
            .ctx
            .pool
            .create_session(&cwd)
            .await
            .map_err(anyhow::Error::msg)?;
        let handle = self
            .ctx
            .pool
            .get_session(&id)
            .await
            .ok_or_else(|| anyhow::anyhow!("session not found after create"))?;
        *self.session_id.lock().await = Some(id);
        Ok(handle)
    }

    /// 把当前对话切到指定模型；没有对话时什么都不做（新对话会读默认值）。
    ///
    /// 先切对话再写默认值：`set_model` 会校验该模型有没有可用凭据，失败时
    /// 不该把全局默认也指过去。
    async fn switch_live_model(&self, provider: &str, model_id: &str) -> Result<(), String> {
        let Some(id) = self.session_id.lock().await.clone() else {
            return Ok(());
        };
        let handle = match self.ctx.pool.get_or_resume(&id).await {
            Ok(handle) => handle,
            Err(e) => {
                crate::log::warn!("[telegram-bot] resume {id} for model switch failed: {e}");
                return Ok(());
            }
        };
        handle.set_model(provider, model_id).await
    }

    /// 在当前对话里提问，把答复编辑进占位消息。
    ///
    /// 流式：边生成边用纯文本刷新同一条消息（半截 markdown 常常解析失败），
    /// 整轮结束后再用 HTML 渲染一次终稿；非流式：等整轮结束直接发终稿。
    /// 两种情况长答复都按 4096 上限拆成多条。
    async fn ask(&self, question: &str, msg_id: i64) -> Result<()> {
        let handle = self.session().await?;
        let answer = if self.streaming {
            self.ask_streaming(&handle, question, msg_id).await?
        } else {
            handle
                .prompt(question, PromptOptions::default())
                .await
                .map_err(anyhow::Error::msg)?;
            handle
                .last_assistant_text()
                .await
                .unwrap_or_else(|| "（本轮没有输出）".to_string())
        };

        let mut chunks = telegram_render::split(&answer).into_iter();
        if let Some(first) = chunks.next() {
            self.edit_rich(msg_id, &first).await?;
        }
        for chunk in chunks {
            self.send_rich(&chunk).await?;
        }
        Ok(())
    }

    /// 流式提问：订阅会话事件，按节流刷新占位消息，返回整轮的文本。
    async fn ask_streaming(
        &self,
        handle: &SessionHandle,
        question: &str,
        msg_id: i64,
    ) -> Result<String> {
        let (_tx, mut events) = handle.subscribe().await;

        let mut prompt_task = {
            let handle = handle.clone();
            let question = question.to_string();
            tokio::spawn(async move { handle.prompt(&question, PromptOptions::default()).await })
        };

        let mut text = String::new();
        let mut last_sent = String::new();
        let mut last_edit = std::time::Instant::now();
        let mut events_open = true;
        let mut ticker = tokio::time::interval(STREAM_TICK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;

        let outcome = loop {
            tokio::select! {
                result = &mut prompt_task => break result,
                _ = ticker.tick() => {
                    let due = last_edit.elapsed() >= STREAM_EDIT_INTERVAL;
                    if due && !text.is_empty() && text != last_sent {
                        // 流式期间不带 parse_mode：半截 markdown 会让 Telegram 解析失败。
                        if self
                            .post_edit(msg_id, &streaming_preview(&text), None)
                            .await
                            .is_ok()
                        {
                            last_sent.clone_from(&text);
                            last_edit = std::time::Instant::now();
                        }
                    }
                }
                event = events.recv(), if events_open => match event {
                    Some(payload) => {
                        if let Some(delta) = text_delta(&payload) {
                            text.push_str(&delta);
                        }
                    }
                    None => events_open = false,
                },
            }
        };

        match outcome {
            Ok(result) => result.map_err(anyhow::Error::msg)?,
            Err(error) => return Err(anyhow::anyhow!("prompt task failed: {error}")),
        }

        // 收尾：把队列里剩下的增量吃完，再以会话里的最终文本为准。
        while let Ok(payload) = events.try_recv() {
            if let Some(delta) = text_delta(&payload) {
                text.push_str(&delta);
            }
        }
        if text.trim().is_empty() {
            text = handle
                .last_assistant_text()
                .await
                .unwrap_or_else(|| "（本轮没有输出）".to_string());
        }
        Ok(text)
    }

    // ── /model 交互菜单 ───────────────────────────

    async fn send_message_with_keyboard(
        &self,
        text: &str,
        rows: &[Vec<InlineButton>],
    ) -> Result<i64> {
        let url = format!("https://api.telegram.org/bot{}/sendMessage", self.bot_token);
        let resp = self
            .client
            .post(&url)
            .json(&serde_json::json!({
                "chat_id": self.chat_id,
                "text": text,
                "parse_mode": "Markdown",
                "reply_markup": keyboard_json(rows),
            }))
            .send()
            .await?;

        let body: SendMessageResponse = resp.json().await.unwrap_or(SendMessageResponse {
            ok: false,
            error_code: None,
            description: None,
            result: None,
        });

        Ok(body.result.map_or(-1, |r| r.message_id))
    }

    async fn edit_message_with_keyboard(
        &self,
        message_id: i64,
        text: &str,
        rows: &[Vec<InlineButton>],
    ) -> Result<()> {
        let url = format!(
            "https://api.telegram.org/bot{}/editMessageText",
            self.bot_token
        );
        self.client
            .post(&url)
            .json(&serde_json::json!({
                "chat_id": self.chat_id,
                "message_id": message_id,
                "text": text,
                "parse_mode": "Markdown",
                "reply_markup": keyboard_json(rows),
            }))
            .send()
            .await?;
        Ok(())
    }

    /// 应答按钮点击（未应答时客户端持续转圈，text 以 toast 显示）。
    async fn answer_callback(&self, callback_query_id: &str, text: Option<&str>) -> Result<()> {
        let url = format!(
            "https://api.telegram.org/bot{}/answerCallbackQuery",
            self.bot_token
        );
        let mut payload = serde_json::json!({ "callback_query_id": callback_query_id });
        if let Some(t) = text {
            payload["text"] = serde_json::Value::String(t.to_string());
        }
        self.client.post(&url).json(&payload).send().await?;
        Ok(())
    }

    /// 处理按钮点击：`mr` 返回供应商列表 / `mp:<pi>` 选供应商 / `ms:<pi>:<mi>` 设为当前模型。
    async fn handle_callback(&self, cb: &TgCallbackQuery) -> Result<()> {
        let Some(msg) = cb.message.as_ref() else {
            let _ = self.answer_callback(&cb.id, None).await;
            return Ok(());
        };
        let msg_id = msg.message_id;
        let data = cb.data.as_deref().unwrap_or_default();
        let parts: Vec<&str> = data.split(':').collect();

        match parts.as_slice() {
            // 返回供应商列表
            ["mr"] => {
                let text = format!(
                    "当前模型: *{}*\n\n选择模型供应商:",
                    md_sanitize(&current_model_display())
                );
                let rows = to_rows(provider_buttons(), MODEL_BUTTONS_PER_ROW);
                let _ = self.edit_message_with_keyboard(msg_id, &text, &rows).await;
                let _ = self.answer_callback(&cb.id, None).await;
            }
            // 选中供应商 → 列出其模型
            ["mp", idx] => {
                let catalog = model_catalog();
                let entry = idx
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| catalog.get(i).map(|e| (i, e)));
                match entry {
                    Some((i, (provider, models))) => {
                        let (text, rows) = model_menu_rows(i, provider, models);
                        let _ = self.edit_message_with_keyboard(msg_id, &text, &rows).await;
                        let _ = self.answer_callback(&cb.id, None).await;
                    }
                    None => {
                        let _ = self
                            .answer_callback(&cb.id, Some("菜单已更新，请重新发送 /model"))
                            .await;
                    }
                }
            }
            // 选中模型 → 写入默认配置并确认
            ["ms", p, m] => {
                let catalog = model_catalog();
                let selection = p.parse::<usize>().ok().and_then(|pi| {
                    catalog.get(pi).and_then(|(_, models)| {
                        m.parse::<usize>()
                            .ok()
                            .and_then(|mi| models.get(mi).map(|(_, id)| (pi, id.clone())))
                    })
                });

                if let Some((pi, model_id)) = selection {
                    let provider = catalog[pi].0.clone();
                    match self.switch_live_model(&provider, &model_id).await {
                        Ok(()) => {
                            let cwd = std::env::current_dir()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string();
                            SettingsManager::create(&cwd, None)
                                .set_default_model_and_provider(&provider, &model_id);
                            crate::log::info!(
                                "[telegram-bot] model switched to {provider}/{model_id}"
                            );
                            let _ = self
                                .edit_message(
                                    msg_id,
                                    &format!(
                                        "✅ 当前模型已切换为: *{}*",
                                        md_sanitize(&format!("{provider}/{model_id}"))
                                    ),
                                )
                                .await;
                            let _ = self.answer_callback(&cb.id, Some("✅ 已切换模型")).await;
                        }
                        Err(e) => {
                            crate::log::warn!(
                                "[telegram-bot] switch model to {provider}/{model_id} failed: {e}"
                            );
                            let _ = self
                                .edit_message(msg_id, &format!("❌ 切换失败: {}", md_sanitize(&e)))
                                .await;
                            let _ = self.answer_callback(&cb.id, Some("❌ 切换失败")).await;
                        }
                    }
                } else {
                    let _ = self
                        .answer_callback(&cb.id, Some("菜单已过期，请重新发送 /model"))
                        .await;
                }
            }
            _ => {
                let _ = self.answer_callback(&cb.id, None).await;
            }
        }

        Ok(())
    }

    /// 普通文本消息（状态、帮助、错误）：不带 parse_mode，原样显示。
    async fn send_message(&self, text: &str) -> Result<i64> {
        self.post_send(text, None).await
    }

    /// 把一段模型输出发成消息：GFM → Telegram HTML，解析失败退回纯文本。
    async fn send_rich(&self, markdown: &str) -> Result<i64> {
        let html = telegram_render::to_html(markdown);
        match self.post_send(&html, Some("HTML")).await {
            Ok(id) => Ok(id),
            Err(error) => {
                crate::log::warn!("[telegram-bot] HTML 发送失败（{error}），回退纯文本");
                self.post_send(markdown, None).await
            }
        }
    }

    /// 把一段模型输出编辑进已有消息（同样是 HTML，失败回退纯文本）。
    async fn edit_rich(&self, message_id: i64, markdown: &str) -> Result<()> {
        let html = telegram_render::to_html(markdown);
        match self.post_edit(message_id, &html, Some("HTML")).await {
            Ok(()) => Ok(()),
            Err(error) => {
                crate::log::warn!("[telegram-bot] HTML 编辑失败（{error}），回退纯文本");
                self.post_edit(message_id, markdown, None).await
            }
        }
    }

    /// 普通文本编辑（状态、错误）。
    async fn edit_message(&self, message_id: i64, text: &str) -> Result<()> {
        self.post_edit(message_id, text, None).await
    }

    async fn post_send(&self, text: &str, parse_mode: Option<&str>) -> Result<i64> {
        let url = format!("https://api.telegram.org/bot{}/sendMessage", self.bot_token);
        let mut payload = serde_json::json!({
            "chat_id": self.chat_id,
            "text": text,
        });
        if let Some(mode) = parse_mode {
            payload["parse_mode"] = serde_json::Value::String(mode.to_string());
        }

        let body: SendMessageResponse = self
            .client
            .post(&url)
            .json(&payload)
            .send()
            .await?
            .json()
            .await
            .unwrap_or(SendMessageResponse {
                ok: false,
                error_code: None,
                description: None,
                result: None,
            });

        if !body.ok {
            let code = body.error_code.unwrap_or_default();
            let description = body.description.unwrap_or_default();
            anyhow::bail!("sendMessage 失败（{code}）: {description}");
        }
        Ok(body.result.map_or(-1, |r| r.message_id))
    }

    async fn post_edit(&self, message_id: i64, text: &str, parse_mode: Option<&str>) -> Result<()> {
        let url = format!(
            "https://api.telegram.org/bot{}/editMessageText",
            self.bot_token
        );
        let mut payload = serde_json::json!({
            "chat_id": self.chat_id,
            "message_id": message_id,
            "text": text,
        });
        if let Some(mode) = parse_mode {
            payload["parse_mode"] = serde_json::Value::String(mode.to_string());
        }

        let body: SendMessageResponse = self
            .client
            .post(&url)
            .json(&payload)
            .send()
            .await?
            .json()
            .await
            .unwrap_or(SendMessageResponse {
                ok: false,
                error_code: None,
                description: None,
                result: None,
            });

        // 内容没变时 Telegram 返回 400 "message is not modified"，不是错误。
        if !body.ok {
            let code = body.error_code.unwrap_or_default();
            let description = body.description.unwrap_or_default();
            if description.contains("message is not modified") {
                return Ok(());
            }
            anyhow::bail!("editMessageText 失败（{code}）: {description}");
        }
        Ok(())
    }
}

/// 从会话事件里取一段流式文本（`message_update` → `text_delta`）。
fn text_delta(payload: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(payload).ok()?;
    let update = value.get("assistant_message_event")?;
    if update.get("type")?.as_str()? != "text_delta" {
        return None;
    }
    Some(update.get("delta")?.as_str()?.to_string())
}

/// 流式预览：超长时保留尾部（最新生成的内容），前加省略号。
fn streaming_preview(text: &str) -> String {
    if telegram_render::utf16_len(text) <= STREAM_PREVIEW_UTF16 {
        return text.to_string();
    }
    let mut budget = STREAM_PREVIEW_UTF16 - 1; // 省略号占 1 个 UTF-16
    let mut start = text.len();
    for (index, ch) in text.char_indices().rev() {
        let units = ch.len_utf16();
        if units > budget {
            break;
        }
        budget -= units;
        start = index;
    }
    format!("…{}", &text[start..])
}

/// 退避等待；期间收到停止信号立即返回 `true`（调用方应结束轮询）。
async fn wait_or_stop(shutdown: &mut tokio::sync::watch::Receiver<bool>, secs: u64) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(std::time::Duration::from_secs(secs)) => false,
        _ = shutdown.changed() => true,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// 流式增量只认 `message_update` 里的 `text_delta`。
    #[test]
    fn text_delta_reads_only_text_streams() {
        let envelope = r#"{"schema_version":1,"seq":7,"kind":"session","type":"message_update",
            "assistant_message_event":{"type":"text_delta","content_index":0,"delta":"你好"}}"#;
        assert_eq!(text_delta(envelope).as_deref(), Some("你好"));

        let thinking = r#"{"kind":"session","type":"message_update",
            "assistant_message_event":{"type":"thinking_delta","delta":"想"}}"#;
        assert_eq!(text_delta(thinking), None);

        let tool = r#"{"kind":"session","type":"tool_execution_start","tool_name":"bash"}"#;
        assert_eq!(text_delta(tool), None);
        assert_eq!(text_delta("not json"), None);
    }

    /// 流式预览超长时保留尾部（最新内容），且不超过上限。
    #[test]
    fn streaming_preview_keeps_tail_within_limit() {
        assert_eq!(streaming_preview("短文本"), "短文本");

        let long = format!("开头{}结尾", "字".repeat(5000));
        let preview = streaming_preview(&long);
        assert!(preview.starts_with('…'));
        assert!(preview.ends_with("结尾"));
        assert!(telegram_render::utf16_len(&preview) <= STREAM_PREVIEW_UTF16);

        // emoji 占 2 个 UTF-16，不能切坏
        let emoji = "🙂".repeat(3000);
        let preview = streaming_preview(&emoji);
        assert!(telegram_render::utf16_len(&preview) <= STREAM_PREVIEW_UTF16);
        assert!(preview.ends_with('🙂'));
    }

    #[test]
    fn test_model_menu_markdown_sanitize() {
        assert_eq!(md_sanitize("deepseek_v3"), "deepseek\\_v3");
        assert_eq!(md_sanitize("glm-5.3-flash:cloud"), "glm-5.3-flash:cloud");
        assert_eq!(md_sanitize("未设置"), "未设置");
    }

    #[test]
    fn test_model_catalog_sorted_grouped_deduped() {
        // callback 用下标回查，依赖目录的确定性：provider 严格递增、
        // 每个 provider 内 model id 严格递增且无重复。
        let catalog = model_catalog();
        assert!(!catalog.is_empty(), "catalog should not be empty");

        for i in 0..catalog.len() {
            if i > 0 {
                assert!(
                    catalog[i - 1].0 < catalog[i].0,
                    "providers must be unique & sorted"
                );
            }
            let (_, models) = &catalog[i];
            assert!(!models.is_empty(), "provider {i} has no models");
            for j in 0..models.len() {
                if j > 0 {
                    assert!(
                        models[j - 1].1 < models[j].1,
                        "model ids must be unique & sorted within provider"
                    );
                }
            }
            // 同一渲染构建两次（渲染 + 回调）结果必须完全一致
            let catalog2 = model_catalog();
            assert_eq!(&catalog, &catalog2, "catalog must be deterministic");
        }
    }

    #[test]
    fn test_model_menu_rows_back_button_and_cap() {
        let provider = "test".to_string();
        let models: Vec<(String, String)> = (0..70)
            .map(|i| (format!("model-{i}"), format!("id-{i:03}")))
            .collect();
        let (text, rows) = model_menu_rows(0, &provider, &models);

        // 60 个模型 + 1 行返回按钮
        let model_rows = rows.len() - 1;
        assert_eq!(rows.last().unwrap().len(), 1);
        assert_eq!(rows.last().unwrap()[0].callback_data, "mr");
        let total_model_buttons: usize = rows[..model_rows].iter().map(|r| r.len()).sum();
        assert_eq!(total_model_buttons, MAX_MODELS_SHOWN);
        assert!(text.contains("仅显示前"));
    }

    #[test]
    fn test_model_menu_rows_small_list_no_backmark() {
        let models = vec![("GLM".to_string(), "glm-5.3-flash:cloud".to_string())];
        let (text, rows) = model_menu_rows(0, "ollama", &models);
        assert!(!text.contains("仅显示前"));
        assert_eq!(rows.len(), 2); // 1 行模型 + 1 行返回
        assert_eq!(rows[0][0].callback_data, "ms:0:0");
    }

    /// 关闭桌面端开关时，退避等待必须立即结束，而不是等满完整时长。
    #[tokio::test]
    async fn wait_or_stop_returns_on_shutdown_signal() {
        let (tx, mut rx) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            let _ = tx.send(true);
        });
        assert!(wait_or_stop(&mut rx, 5).await, "停止信号应打断退避等待");
    }

    #[tokio::test]
    async fn wait_or_stop_times_out_without_signal() {
        let (_tx, mut rx) = tokio::sync::watch::channel(false);
        assert!(!wait_or_stop(&mut rx, 0).await, "无停止信号时应正常超时");
    }
}
