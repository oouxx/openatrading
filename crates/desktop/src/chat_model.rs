//! 会话与转写数据模型 + 事件 reducer（对齐 Web 前端 `agents/reducer.ts`）。

use std::sync::atomic::{AtomicU64, Ordering};

use openatrading_core::utils::attachments::{FileAttachment, ImageAttachment};
use serde::{Deserialize, Serialize};
use serde_json::Value;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ChatSession {
    #[serde(deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(deserialize_with = "null_as_default")]
    pub created: String,
    #[serde(deserialize_with = "null_as_default")]
    pub modified: String,
    pub message_count: u64,
    #[serde(deserialize_with = "null_as_default")]
    pub status: String,
    #[serde(deserialize_with = "null_as_default")]
    pub path: String,
    #[serde(deserialize_with = "null_as_default")]
    pub cwd: String,
    pub first_message: Option<String>,
    pub parent_session_path: Option<String>,
}

impl ChatSession {
    pub fn title(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.clone();
        }
        if let Some(first) = self.first_message.as_ref().filter(|s| !s.trim().is_empty()) {
            return first
                .lines()
                .next()
                .unwrap_or(first)
                .chars()
                .take(36)
                .collect();
        }
        self.id.clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnStatus {
    InProgress,
    Complete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Streaming,
    Running,
    Done,
    Error,
}

#[derive(Clone, Debug)]
pub struct ToolCallBlock {
    pub id: String,
    pub name: String,
    pub input: String,
    pub status: ToolStatus,
    pub result: Option<String>,
    pub partial_result: Option<String>,
}

#[derive(Clone, Debug)]
pub struct NoticeBlock {
    pub id: String,
    pub kind: String,
    pub detail: String,
    pub is_error: bool,
    pub status: String,
    pub attempt: Option<u64>,
    pub max_attempts: Option<u64>,
}

#[derive(Clone, Debug)]
pub enum Block {
    Text {
        id: String,
        content: String,
        streaming: bool,
    },
    Thinking {
        id: String,
        content: String,
        streaming: bool,
    },
    ToolCall(ToolCallBlock),
    SystemNotice(NoticeBlock),
    File {
        name: String,
        size: u64,
    },
    Image {
        mime_type: String,
        data: Option<String>,
        path: Option<String>,
    },
    PermissionRequest {
        id: String,
        tool_name: String,
        tool_input: Value,
        resolved: bool,
    },
}

#[derive(Clone, Debug)]
pub struct Turn {
    pub id: u64,
    pub role: Role,
    pub status: TurnStatus,
    pub blocks: Vec<Block>,
    pub is_error: bool,
}

impl Turn {
    fn new(role: Role, status: TurnStatus) -> Self {
        Self {
            id: next_id(),
            role,
            status,
            blocks: Vec::new(),
            is_error: false,
        }
    }
}

fn value_to_string(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn parse_arguments(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn start_turn_if_idle(turns: &mut Vec<Turn>) {
    let is_idle = turns
        .last()
        .map(|t| t.status == TurnStatus::Complete || t.role == Role::User)
        .unwrap_or(true);
    if is_idle {
        turns.push(Turn::new(Role::Assistant, TurnStatus::InProgress));
    }
}

fn ensure_active_turn(turns: &mut Vec<Turn>) -> &mut Turn {
    let need_new = turns.last().map_or(true, |t| {
        t.status == TurnStatus::Complete || t.role == Role::User
    });
    if need_new {
        turns.push(Turn::new(Role::Assistant, TurnStatus::InProgress));
    }
    // 上面保证至少有一轮，取最后一个。
    let last = turns.len() - 1;
    &mut turns[last]
}

fn append_delta(turns: &mut Vec<Turn>, is_thinking: bool, delta: &str) {
    if delta.is_empty() {
        return;
    }
    let turn = ensure_active_turn(turns);
    let found = turn.blocks.iter().rposition(|b| {
        matches!(
            (b, is_thinking),
            (Block::Text { .. }, false) | (Block::Thinking { .. }, true)
        )
    });
    if let Some(idx) = found {
        let streaming = match &mut turn.blocks[idx] {
            Block::Text {
                content, streaming, ..
            } if !is_thinking => {
                content.push_str(delta);
                Some(*streaming)
            }
            Block::Thinking {
                content, streaming, ..
            } if is_thinking => {
                content.push_str(delta);
                Some(*streaming)
            }
            _ => None,
        };
        if streaming == Some(true) {
            return;
        }
        // Existing finalized block: open a fresh streaming block after it.
        turn.blocks.push(new_text_block(is_thinking, delta, true));
    } else {
        turn.blocks.push(new_text_block(is_thinking, delta, true));
    }
}

fn new_text_block(is_thinking: bool, content: &str, streaming: bool) -> Block {
    let id = format!("blk-{}", next_id());
    if is_thinking {
        Block::Thinking {
            id,
            content: content.to_string(),
            streaming,
        }
    } else {
        Block::Text {
            id,
            content: content.to_string(),
            streaming,
        }
    }
}

fn finalize_block(turns: &mut [Turn], is_thinking: bool, content: &str) {
    let Some(turn) = turns.last_mut() else { return };
    if turn.status == TurnStatus::Complete || turn.role == Role::User {
        return;
    }
    let found = turn.blocks.iter().rposition(|b| {
        matches!(
            (b, is_thinking),
            (Block::Text { .. }, false) | (Block::Thinking { .. }, true)
        )
    });
    if let Some(idx) = found {
        match &mut turn.blocks[idx] {
            Block::Text {
                content: c,
                streaming,
                ..
            } if !is_thinking => {
                if !content.is_empty() {
                    *c = content.to_string();
                }
                *streaming = false;
            }
            Block::Thinking {
                content: c,
                streaming,
                ..
            } if is_thinking => {
                if !content.is_empty() {
                    *c = content.to_string();
                }
                *streaming = false;
            }
            _ => {}
        }
        return;
    }
    if !content.is_empty() {
        turn.blocks
            .push(new_text_block(is_thinking, content, false));
    }
}

fn append_toolcall_delta(turns: &mut Vec<Turn>, delta: &str) {
    if delta.is_empty() {
        return;
    }
    let turn = ensure_active_turn(turns);
    let found = turn
        .blocks
        .iter()
        .rposition(|b| matches!(b, Block::ToolCall(_)));
    if let Some(idx) = found {
        if let Block::ToolCall(tc) = &mut turn.blocks[idx] {
            if tc.status == ToolStatus::Streaming || tc.status == ToolStatus::Running {
                tc.input.push_str(delta);
                tc.status = ToolStatus::Streaming;
                return;
            }
        }
    }
    turn.blocks.push(Block::ToolCall(ToolCallBlock {
        id: format!("blk-{}", next_id()),
        name: String::new(),
        input: delta.to_string(),
        status: ToolStatus::Streaming,
        result: None,
        partial_result: None,
    }));
}

fn finalize_toolcall(turns: &mut [Turn], id: &str, name: &str, args: &str) {
    let Some(turn) = turns.last_mut() else { return };
    if turn.status == TurnStatus::Complete || turn.role == Role::User {
        return;
    }
    if let Some(Block::ToolCall(tc)) = turn
        .blocks
        .iter_mut()
        .find(|b| matches!(b, Block::ToolCall(t) if t.id == id))
    {
        if !name.is_empty() {
            tc.name = name.to_string();
        }
        if !args.is_empty() {
            tc.input = args.to_string();
        }
        tc.status = ToolStatus::Running;
        return;
    }
    if let Some(Block::ToolCall(tc)) = turn
        .blocks
        .iter_mut()
        .find(|b| matches!(b, Block::ToolCall(t) if t.name.is_empty() && t.id.starts_with("blk-")))
    {
        tc.id = id.to_string();
        tc.name = name.to_string();
        if !args.is_empty() {
            tc.input = args.to_string();
        }
        tc.status = ToolStatus::Running;
        return;
    }
    turn.blocks.push(Block::ToolCall(ToolCallBlock {
        id: id.to_string(),
        name: name.to_string(),
        input: args.to_string(),
        status: ToolStatus::Running,
        result: None,
        partial_result: None,
    }));
}

fn add_tool_call(turns: &mut Vec<Turn>, id: &str, name: &str, input: &str) {
    let turn = ensure_active_turn(turns);
    if let Some(Block::ToolCall(tc)) = turn
        .blocks
        .iter_mut()
        .find(|b| matches!(b, Block::ToolCall(t) if t.id == id))
    {
        if !name.is_empty() {
            tc.name = name.to_string();
        }
        if !input.is_empty() {
            tc.input = input.to_string();
        }
        tc.status = ToolStatus::Running;
        return;
    }
    if let Some(Block::ToolCall(tc)) = turn
        .blocks
        .iter_mut()
        .find(|b| matches!(b, Block::ToolCall(t) if t.name.is_empty() && t.id.starts_with("blk-")))
    {
        tc.id = id.to_string();
        tc.name = name.to_string();
        if !input.is_empty() {
            tc.input = input.to_string();
        }
        tc.status = ToolStatus::Running;
        return;
    }
    turn.blocks.push(Block::ToolCall(ToolCallBlock {
        id: id.to_string(),
        name: name.to_string(),
        input: input.to_string(),
        status: ToolStatus::Running,
        result: None,
        partial_result: None,
    }));
}

fn update_tool_call<F: FnOnce(&mut ToolCallBlock)>(turns: &mut [Turn], id: &str, f: F) {
    let Some(turn) = turns.last_mut() else { return };
    if turn.status == TurnStatus::Complete || turn.role == Role::User {
        return;
    }
    for block in turn.blocks.iter_mut() {
        if let Block::ToolCall(tc) = block {
            if tc.id == id {
                f(tc);
                return;
            }
        }
    }
}

fn mark_all_complete(turns: &mut [Turn]) {
    let Some(turn) = turns.last_mut() else { return };
    if turn.status == TurnStatus::Complete || turn.role == Role::User {
        return;
    }
    turn.status = TurnStatus::Complete;
    for block in turn.blocks.iter_mut() {
        match block {
            Block::Text { streaming, .. } | Block::Thinking { streaming, .. } => *streaming = false,
            Block::ToolCall(tc)
                if tc.status == ToolStatus::Streaming || tc.status == ToolStatus::Running =>
            {
                tc.status = ToolStatus::Done
            }
            _ => {}
        }
    }
}

fn append_system_notice(
    turns: &mut Vec<Turn>,
    kind: &str,
    detail: &str,
    is_error: bool,
    status: &str,
    attempt: Option<u64>,
    max_attempts: Option<u64>,
) {
    let turn = ensure_active_turn(turns);
    turn.blocks.push(Block::SystemNotice(NoticeBlock {
        id: format!("blk-{}", next_id()),
        kind: kind.to_string(),
        detail: detail.to_string(),
        is_error,
        status: status.to_string(),
        attempt,
        max_attempts,
    }));
}

fn update_notice<F: FnOnce(&mut NoticeBlock)>(turns: &mut [Turn], kind: &str, f: F) {
    let Some(turn) = turns.last_mut() else { return };
    for block in turn.blocks.iter_mut().rev() {
        if let Block::SystemNotice(n) = block {
            if n.kind == kind {
                f(n);
                return;
            }
        }
    }
}

/// 把一条服务端事件应用到转写列表。返回 `true` 表示这是终止事件（本轮结束）。
pub fn apply_event(turns: &mut Vec<Turn>, event: &Value) -> bool {
    if event.get("kind").and_then(Value::as_str) != Some("session") {
        return false;
    }
    let ty = event.get("type").and_then(Value::as_str).unwrap_or("");
    match ty {
        "agent_start" => {
            start_turn_if_idle(turns);
            false
        }
        "agent_end" => {
            if event.get("will_retry").and_then(Value::as_bool) == Some(true) {
                if let Some(last) = turns.last_mut() {
                    if last.role == Role::Assistant {
                        last.status = TurnStatus::Complete;
                        last.is_error = true;
                    }
                }
                false
            } else {
                mark_all_complete(turns);
                true
            }
        }
        "message_update" => {
            let Some(sub) = event.get("assistant_message_event") else {
                return false;
            };
            let sub_type = sub.get("type").and_then(Value::as_str).unwrap_or("");
            match sub_type {
                "text_delta" => append_delta(
                    turns,
                    false,
                    sub.get("delta").and_then(Value::as_str).unwrap_or(""),
                ),
                "text_end" => finalize_block(
                    turns,
                    false,
                    sub.get("content").and_then(Value::as_str).unwrap_or(""),
                ),
                "thinking_delta" => append_delta(
                    turns,
                    true,
                    sub.get("delta").and_then(Value::as_str).unwrap_or(""),
                ),
                "thinking_end" => finalize_block(
                    turns,
                    true,
                    sub.get("content").and_then(Value::as_str).unwrap_or(""),
                ),
                "toolcall_delta" => append_toolcall_delta(
                    turns,
                    sub.get("delta").and_then(Value::as_str).unwrap_or(""),
                ),
                "toolcall_end" => {
                    if let Some(tc) = sub.get("toolCall") {
                        let id = tc.get("id").and_then(Value::as_str).unwrap_or("");
                        let name = tc.get("name").and_then(Value::as_str).unwrap_or("");
                        let args = parse_arguments(tc.get("arguments"));
                        finalize_toolcall(turns, id, name, &args);
                    }
                }
                "error" => {
                    let msg = sub
                        .pointer("/error/errorMessage")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error");
                    append_system_notice(turns, "notice", msg, true, "error", None, None);
                }
                "done" => {
                    if let Some(err) = sub
                        .pointer("/message/errorMessage")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        append_system_notice(turns, "notice", err, true, "error", None, None);
                    } else if let Some(content) = sub
                        .get("content")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        finalize_block(turns, false, content);
                    }
                }
                _ => {}
            }
            false
        }
        "tool_execution_start" => {
            let id = event
                .get("tool_call_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            let name = event.get("tool_name").and_then(Value::as_str).unwrap_or("");
            let input = value_to_string(event.get("args"));
            add_tool_call(turns, id, name, &input);
            false
        }
        "tool_execution_update" => {
            let id = event
                .get("tool_call_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            let partial = value_to_string(event.get("partial_result"));
            update_tool_call(turns, id, |tc| {
                tc.partial_result = Some(partial);
                tc.status = ToolStatus::Running;
            });
            false
        }
        "tool_execution_end" => {
            let id = event
                .get("tool_call_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            let result = value_to_string(event.get("result"));
            let is_error = event
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            update_tool_call(turns, id, |tc| {
                tc.result = Some(result);
                tc.status = if is_error {
                    ToolStatus::Error
                } else {
                    ToolStatus::Done
                };
            });
            false
        }
        "turn_start" => {
            start_turn_if_idle(turns);
            false
        }
        "turn_end" => {
            mark_all_complete(turns);
            false
        }
        "agent_settled" => {
            mark_all_complete(turns);
            false
        }
        "compaction_start" => {
            let reason = event.get("reason").and_then(Value::as_str).unwrap_or("");
            append_system_notice(turns, "compaction", reason, false, "active", None, None);
            false
        }
        "compaction_end" => {
            let reason = event.get("reason").and_then(Value::as_str).unwrap_or("");
            let err = event
                .get("error_message")
                .and_then(Value::as_str)
                .unwrap_or("");
            update_notice(turns, "compaction", |n| {
                n.status = if err.is_empty() { "done" } else { "error" }.into();
                if !reason.is_empty() {
                    n.detail = reason.to_string();
                }
                n.is_error = !err.is_empty();
            });
            false
        }
        "auto_retry_start" => {
            let msg = event
                .get("error_message")
                .and_then(Value::as_str)
                .unwrap_or("");
            append_system_notice(
                turns,
                "retry",
                msg,
                false,
                "active",
                event.get("attempt").and_then(Value::as_u64),
                event.get("max_attempts").and_then(Value::as_u64),
            );
            false
        }
        "auto_retry_end" => {
            let success = event
                .get("success")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let final_error = event
                .get("final_error")
                .and_then(Value::as_str)
                .unwrap_or("");
            update_notice(turns, "retry", |n| {
                n.status = if success { "done" } else { "error" }.into();
                if !final_error.is_empty() {
                    n.detail = final_error.to_string();
                }
                n.is_error = !success;
            });
            false
        }
        "permission_request" => {
            let turn = ensure_active_turn(turns);
            turn.blocks.push(Block::PermissionRequest {
                id: event
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                tool_name: event
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                tool_input: event.get("tool_input").cloned().unwrap_or(Value::Null),
                resolved: false,
            });
            false
        }
        "notice" => {
            let text = event.get("text").and_then(Value::as_str).unwrap_or("");
            let is_error = event
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !text.is_empty() {
                append_system_notice(
                    turns,
                    "notice",
                    text,
                    is_error,
                    if is_error { "error" } else { "done" },
                    None,
                    None,
                );
            }
            mark_all_complete(turns);
            true
        }
        _ => false,
    }
}

/// 乐观追加一条带附件的用户回合，便于发送后立即在对话里看到附件。
pub fn append_user_turn_with_attachments(
    turns: &mut Vec<Turn>,
    text: &str,
    images: &[ImageAttachment],
    files: &[FileAttachment],
) -> u64 {
    let mut turn = Turn::new(Role::User, TurnStatus::Complete);
    for image in images {
        turn.blocks.push(Block::Image {
            mime_type: image
                .mime_type
                .clone()
                .unwrap_or_else(|| "image/*".to_string()),
            data: image.data.clone(),
            path: image.path.clone(),
        });
    }
    for file in files {
        let name = file
            .name
            .clone()
            .or_else(|| {
                file.path
                    .as_deref()
                    .and_then(|p| std::path::Path::new(p).file_name())
                    .map(|n| n.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| "文件".to_string());
        let size = file
            .path
            .as_deref()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        turn.blocks.push(Block::File { name, size });
    }
    if !text.is_empty() {
        turn.blocks.push(Block::Text {
            id: format!("blk-{}", next_id()),
            content: text.to_string(),
            streaming: false,
        });
    }
    let id = turn.id;
    turns.push(turn);
    id
}

/// 把 `GET /api/ai/sessions/:id/messages` 的历史消息转换成完整回合。
pub fn history_to_turns(messages: &[Value]) -> Vec<Turn> {
    let mut turns = Vec::new();
    for msg in messages {
        let role = msg
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("assistant");
        let mut turn = Turn::new(
            if role == "user" {
                Role::User
            } else {
                Role::Assistant
            },
            TurnStatus::Complete,
        );
        let blocks = msg.get("blocks").and_then(Value::as_array);
        if let Some(blocks) = blocks {
            for b in blocks {
                let ty = b.get("type").and_then(Value::as_str).unwrap_or("");
                match ty {
                    "text" => {
                        let text = b.get("text").and_then(Value::as_str).unwrap_or("");
                        turn.blocks.push(new_text_block(false, text, false));
                    }
                    "thinking" => {
                        let text = b.get("text").and_then(Value::as_str).unwrap_or("");
                        turn.blocks.push(new_text_block(true, text, false));
                    }
                    "tool_use" => {
                        let id = b
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let name = b
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let input = parse_arguments(b.get("input"));
                        let result = b.get("result").and_then(Value::as_str).map(str::to_string);
                        let is_error = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                        turn.blocks.push(Block::ToolCall(ToolCallBlock {
                            id,
                            name,
                            input,
                            status: if is_error {
                                ToolStatus::Error
                            } else {
                                ToolStatus::Done
                            },
                            result,
                            partial_result: None,
                        }));
                    }
                    "image" => {
                        turn.blocks.push(Block::Image {
                            mime_type: b
                                .get("mimeType")
                                .and_then(Value::as_str)
                                .unwrap_or("image/png")
                                .to_string(),
                            data: b.get("data").and_then(Value::as_str).map(str::to_string),
                            path: b.get("path").and_then(Value::as_str).map(str::to_string),
                        });
                    }
                    "file" => {
                        turn.blocks.push(Block::File {
                            name: b
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("文件")
                                .to_string(),
                            size: b.get("size").and_then(Value::as_u64).unwrap_or(0),
                        });
                    }
                    _ => {}
                }
            }
        } else if let Some(content) = msg.get("content").and_then(Value::as_str) {
            if !content.is_empty() {
                turn.blocks.push(new_text_block(false, content, false));
            }
        }
        if !turn.blocks.is_empty() {
            turns.push(turn);
        }
    }
    turns
}

pub fn parse_history(value: &Value) -> Vec<Turn> {
    value
        .as_array()
        .map(|items| history_to_turns(items))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn session_with_null_name_keeps_first_message_as_title() {
        let sessions: Vec<ChatSession> = serde_json::from_value(json!([{
            "id": "sess-1",
            "name": null,
            "created": "2026-12-01T01:00:00Z",
            "modified": "2026-12-01T01:01:00Z",
            "message_count": 2,
            "status": "idle",
            "path": "/tmp/session.jsonl",
            "cwd": "/tmp",
            "first_message": "你好\n第二行",
            "parent_session_path": null
        }]))
        .unwrap_or_else(|e| panic!("session json should parse: {e}"));
        assert_eq!(sessions[0].name, "");
        assert_eq!(sessions[0].title(), "你好");
    }
}
