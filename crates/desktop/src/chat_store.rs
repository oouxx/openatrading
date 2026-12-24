//! 会话状态中心：会话列表、每会话转写、流式事件与命令发送。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use gpui::Context;
use openatrading_core::utils::attachments::{FileAttachment, ImageAttachment};
use serde_json::Value;

use crate::backend::{Backend, ChatCommands};
use crate::chat_model::{
    append_user_turn_with_attachments, apply_event, parse_history, ChatSession, Role, Turn,
    TurnStatus,
};

static NEW_SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, Default)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    pub command_type: String,
}

pub struct ChatStore {
    pub backend: Arc<Backend>,
    pub sessions: Vec<ChatSession>,
    pub loading_sessions: bool,
    pub sessions_error: Option<String>,
    pub active: Option<String>,
    pub turns: HashMap<String, Vec<Turn>>,
    pub streaming: HashSet<String>,
    pub history_loaded: HashSet<String>,
    pub subscribed: HashSet<String>,
    pub commands: Vec<SlashCommand>,
    chats: HashMap<String, ChatCommands>,
    reconnects: HashMap<String, u32>,
}

impl ChatStore {
    pub fn new(cx: &mut Context<Self>, backend: Arc<Backend>) -> Self {
        let mut store = Self {
            backend,
            sessions: Vec::new(),
            loading_sessions: true,
            sessions_error: None,
            active: None,
            turns: HashMap::new(),
            streaming: HashSet::new(),
            history_loaded: HashSet::new(),
            subscribed: HashSet::new(),
            commands: Vec::new(),
            chats: HashMap::new(),
            reconnects: HashMap::new(),
        };
        store.reload_sessions(cx);
        store.load_commands(cx);
        store
    }

    pub fn reload_sessions(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        self.loading_sessions = self.sessions.is_empty();
        cx.spawn(async move |this, cx| {
            let res = backend.list_sessions().await;
            let _ = this.update(cx, |store, cx| {
                store.loading_sessions = false;
                match res {
                    Ok(value) => {
                        let mut list: Vec<ChatSession> =
                            serde_json::from_value(value).unwrap_or_default();
                        // 保留尚未落盘的乐观新会话（正在发送第一条消息或刚执行完会话级命令时）
                        for session in &store.sessions {
                            let missing = !list.iter().any(|s| s.id == session.id);
                            let keep = store.streaming.contains(&session.id)
                                || store.active.as_deref() == Some(session.id.as_str())
                                || store
                                    .turns
                                    .get(&session.id)
                                    .map(|turns| !turns.is_empty())
                                    .unwrap_or(false);
                            if missing && keep {
                                list.insert(0, session.clone());
                            }
                        }
                        store.sessions = list;
                        store.sessions_error = None;
                    }
                    Err(e) => store.sessions_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_commands(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let Ok(value) = backend.list_commands().await else {
                return;
            };
            let commands: Vec<SlashCommand> = value
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let name = item.get("name")?.as_str()?.to_string();
                            Some(SlashCommand {
                                name,
                                description: item
                                    .get("description")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                                command_type: item
                                    .get("command_type")
                                    .or_else(|| item.get("commandType"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let _ = this.update(cx, |store, cx| {
                store.commands = commands;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn active_session(&self) -> Option<&ChatSession> {
        let active = self.active.as_ref()?;
        self.sessions.iter().find(|s| &s.id == active)
    }

    pub fn active_turns(&self) -> &[Turn] {
        self.active
            .as_ref()
            .and_then(|id| self.turns.get(id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn is_active_streaming(&self) -> bool {
        self.active
            .as_ref()
            .map(|id| self.streaming.contains(id))
            .unwrap_or(false)
    }

    pub fn session_title(&self, id: &str) -> String {
        self.sessions
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.title())
            .unwrap_or_else(|| id.to_string())
    }

    pub fn select_session(&mut self, id: String, cx: &mut Context<Self>) {
        self.active = Some(id.clone());
        self.reconnects.remove(&id);
        self.ensure_live(&id, cx);
        self.load_history(&id, cx);
        cx.notify();
    }

    pub fn new_thread(&mut self, cx: &mut Context<Self>) {
        self.active = None;
        cx.notify();
    }

    fn generate_session_id() -> String {
        let millis = chrono::Utc::now().timestamp_millis();
        let seq = NEW_SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
        let rand = (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0))
            % 1_679_616;
        format!("sess_{millis}_{rand:x}{seq:x}")
    }

    fn load_history(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.history_loaded.contains(session_id) {
            return;
        }
        self.history_loaded.insert(session_id.to_string());
        let backend = self.backend.clone();
        let sid = session_id.to_string();
        cx.spawn(async move |this, cx| {
            let res = backend.session_messages(sid.clone()).await;
            let _ = this.update(cx, |store, cx| {
                match res {
                    Ok(value) => {
                        let can_replace = store
                            .turns
                            .get(&sid)
                            .map(|turns| turns.is_empty())
                            .unwrap_or(true)
                            && !store.streaming.contains(&sid);
                        if can_replace {
                            store.turns.insert(sid.clone(), parse_history(&value));
                        }
                    }
                    Err(_) => {
                        store.history_loaded.remove(&sid);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_live(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.subscribed.contains(session_id) {
            return;
        }
        self.subscribed.insert(session_id.to_string());
        let handle = self.backend.connect_chat(session_id.to_string());
        let (mut events, commands) = handle.split();
        self.chats.insert(session_id.to_string(), commands);
        let sid = session_id.to_string();
        cx.spawn(async move |this, cx| {
            while let Some(event) = events.recv().await {
                let ty = event
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let failed_notice = ty == "notice"
                    && event
                        .get("is_error")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                if ty == "resync_required" {
                    let sid_for = sid.clone();
                    let _ = this.update(cx, |store, cx| {
                        store.turns.insert(sid_for.clone(), Vec::new());
                        store.streaming.remove(&sid_for);
                        store.history_loaded.remove(&sid_for);
                        store.load_history(&sid_for, cx);
                        cx.notify();
                    });
                    continue;
                }
                let sid_for = sid.clone();
                let ty_for = ty.clone();
                let _ = this.update(cx, |store, cx| {
                    if !failed_notice {
                        store.reconnects.remove(&sid_for);
                    }
                    let terminal = {
                        let turns = store.turns.entry(sid_for.clone()).or_default();
                        apply_event(turns, &event)
                    };
                    if terminal {
                        store.streaming.remove(&sid_for);
                        store.reload_sessions(cx);
                    } else if matches!(
                        ty_for.as_str(),
                        "agent_start"
                            | "turn_start"
                            | "message_update"
                            | "tool_execution_start"
                            | "tool_execution_update"
                            | "tool_execution_end"
                            | "auto_retry_start"
                    ) {
                        store.streaming.insert(sid_for.clone());
                    }
                    cx.notify();
                });
            }
            // 连接任务退出：清理标记；当前会话仍选中时稍后自动重连，
            // 避免一次断开就把界面留在“已选会话但发不出消息”的状态。
            let sid_for = sid.clone();
            let _ = this.update(cx, |store, cx| {
                store.streaming.remove(&sid_for);
                store.subscribed.remove(&sid_for);
                store.chats.remove(&sid_for);
                if store.active.as_deref() == Some(sid_for.as_str()) {
                    let attempt = store.reconnects.get(&sid_for).copied().unwrap_or(0);
                    if attempt < 3 {
                        store.reconnects.insert(sid_for.clone(), attempt + 1);
                        let weak = cx.weak_entity();
                        let retry_sid = sid_for.clone();
                        cx.spawn(async move |_, cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_secs(2 * u64::from(attempt + 1)))
                                .await;
                            let _ = weak.update(cx, |store, cx| {
                                if store.active.as_deref() == Some(retry_sid.as_str())
                                    && !store.subscribed.contains(&retry_sid)
                                {
                                    store.ensure_live(&retry_sid, cx);
                                }
                            });
                        })
                        .detach();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 发送一条消息（支持以 `/` 开头的会话级命令与技能斜杠命令）。
    pub fn send_prompt(&mut self, text: String, cx: &mut Context<Self>) -> Result<(), String> {
        self.send_prompt_with_attachments(text, Vec::new(), Vec::new(), cx)
    }

    /// 发送一条带图片 / 文件附件的消息。
    pub fn send_prompt_with_attachments(
        &mut self,
        text: String,
        images: Vec<ImageAttachment>,
        files: Vec<FileAttachment>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let text = text.trim().to_string();
        if text.is_empty() && images.is_empty() && files.is_empty() {
            return Ok(());
        }
        let sid = match self.active.clone() {
            Some(id) => id,
            None => {
                let id = Self::generate_session_id();
                self.active = Some(id.clone());
                self.sessions.insert(
                    0,
                    ChatSession {
                        id: id.clone(),
                        name: String::new(),
                        created: String::new(),
                        modified: String::new(),
                        message_count: 0,
                        status: "streaming".into(),
                        path: String::new(),
                        cwd: String::new(),
                        first_message: Some(if text.is_empty() {
                            images
                                .first()
                                .and_then(|image| image.name.clone())
                                .or_else(|| files.first().and_then(|file| file.name.clone()))
                                .unwrap_or_else(|| "附件".to_string())
                        } else {
                            text.clone()
                        }),
                        parent_session_path: None,
                    },
                );
                self.ensure_live(&id, cx);
                id
            }
        };
        self.history_loaded.insert(sid.clone());
        let turns = self.turns.entry(sid.clone()).or_default();
        append_user_turn_with_attachments(turns, &text, &images, &files);
        let commands = self
            .chats
            .get(&sid)
            .ok_or_else(|| "会话连接尚未就绪，请稍后重试".to_string())?;
        if let Err(e) = commands.send_prompt_with_attachments(&text, images, files) {
            if let Some(turns) = self.turns.get_mut(&sid) {
                if turns.last().map(|t| t.role == Role::User).unwrap_or(false) {
                    turns.pop();
                }
            }
            return Err(e);
        }
        self.streaming.insert(sid);
        cx.notify();
        Ok(())
    }

    pub fn stop_active(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.active.clone() {
            if let Some(commands) = self.chats.get(&id) {
                commands.interrupt();
            }
            self.streaming.remove(&id);
            cx.notify();
        }
    }

    pub fn respond_permission(
        &mut self,
        session_id: &str,
        request_id: &str,
        approved: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(commands) = self.chats.get(session_id) {
            commands.respond_permission(request_id, approved);
        }
        if let Some(turns) = self.turns.get_mut(session_id) {
            for turn in turns.iter_mut() {
                for block in turn.blocks.iter_mut() {
                    if let crate::chat_model::Block::PermissionRequest { id, resolved, .. } = block
                    {
                        if id == request_id {
                            *resolved = true;
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    pub fn delete_session(&mut self, id: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let sid = id.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.delete_session(sid.clone()).await;
            let _ = this.update(cx, |store, cx| {
                match res {
                    Ok(_) => {
                        store.sessions.retain(|s| s.id != sid);
                        store.turns.remove(&sid);
                        store.streaming.remove(&sid);
                        store.history_loaded.remove(&sid);
                        store.subscribed.remove(&sid);
                        store.chats.remove(&sid);
                        store.reconnects.remove(&sid);
                        if store.active.as_deref() == Some(sid.as_str()) {
                            store.active = None;
                        }
                        store.sessions_error = None;
                    }
                    Err(e) => store.sessions_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 供测试/调试：当前正在流式的会话 id 列表。
    #[allow(dead_code)]
    pub fn streaming_ids(&self) -> Vec<String> {
        self.streaming.iter().cloned().collect()
    }
}

/// 供渲染层读取激活会话是否在流式中。
pub fn turns_in_progress(turns: &[Turn]) -> bool {
    turns.iter().any(|t| t.status == TurnStatus::InProgress)
}
