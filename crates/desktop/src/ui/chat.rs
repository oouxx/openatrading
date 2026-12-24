//! 对话页：消息转写 + 输入框 + 附件。

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use base64::Engine as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, App, ClipboardEntry, Context, Entity, ExternalPaths, ImageFormat,
    InteractiveElement as _, IntoElement, ListAlignment, ParentElement as _, PathPromptOptions,
    Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription, WeakEntity,
    Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    alert::Alert,
    attachment::{
        Attachment, AttachmentContent, AttachmentDescription, AttachmentGroup, AttachmentMedia,
        AttachmentTitle,
    },
    bubble::{Bubble, BubbleVariant},
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    message::MessageAlignment,
    message_scroller::{MessageScroller, MessageScrollerState},
    scroll::ScrollableElement as _,
    spinner::Spinner,
    text::TextView,
    v_flex, Disableable as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::*;
use openatrading_core::utils::attachment_store;
use openatrading_core::utils::attachments::{FileAttachment, ImageAttachment, MAX_ATTACHMENTS};
use serde_json::Value;

use crate::chat_model::{Block, NoticeBlock, Role, ToolCallBlock, ToolStatus, Turn, TurnStatus};
use crate::chat_store::{ChatStore, SlashCommand};
use crate::theme::{palette, Palette};
use crate::ui::common;

const SUGGESTIONS: [&str; 4] = [
    "复盘今日大盘",
    "资金流向了哪里",
    "整理首板晋级梯队",
    "看看我的自选",
];

struct ComposerAttachment {
    id: u64,
    name: String,
    path: Option<PathBuf>,
    bytes: Option<(ImageFormat, Vec<u8>)>,
    mime: String,
    is_image: bool,
    size: u64,
}

impl ComposerAttachment {
    fn kind_label(&self) -> &'static str {
        if self.is_image {
            "图片"
        } else {
            "文件"
        }
    }
}

pub struct ChatView {
    store: Entity<ChatStore>,
    input: Entity<TextareaState>,
    composer_error: Option<String>,
    attachments: Vec<ComposerAttachment>,
    next_attachment_id: u64,
    scroller: Entity<MessageScrollerState>,
    rendered_session: Option<String>,
    last_turn_count: usize,
    last_signature: usize,
    ui_toggles: HashMap<String, bool>,
    _subs: Vec<Subscription>,
}

impl ChatView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, store: Entity<ChatStore>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("问点什么，比如「复盘今天的市场」")
                .auto_grow(1, 8)
                .submit_on_enter(true)
        });
        let input_sub = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.composer_error = None;
                    cx.notify();
                }
                InputEvent::PressEnter { shift, .. } => {
                    if !*shift {
                        let value = this.input.read(cx).value().to_string();
                        if let Some(cmd) = this.matching_commands(&value, cx).into_iter().next() {
                            this.set_input(format!("/{} ", cmd.name), window, cx);
                            return;
                        }
                        this.send(window, cx);
                    }
                }
                _ => {}
            },
        );
        let store_sub = cx.observe(&store, |_, _, cx| cx.notify());
        let scroller =
            cx.new(|cx| MessageScrollerState::new(0, cx).with_alignment(ListAlignment::Bottom));
        let scroller_sub = cx.observe(&scroller, |_, _, cx| cx.notify());
        Self {
            store,
            input,
            composer_error: None,
            attachments: Vec::new(),
            next_attachment_id: 1,
            scroller,
            rendered_session: None,
            last_turn_count: 0,
            last_signature: 0,
            ui_toggles: HashMap::new(),
            _subs: vec![input_sub, store_sub, scroller_sub],
        }
    }

    pub fn focus_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.focus(window, cx));
    }

    fn toggle_ui(&mut self, key: String, default_open: bool, cx: &mut Context<Self>) {
        let current = self.ui_toggles.get(&key).copied().unwrap_or(default_open);
        self.ui_toggles.insert(key, !current);
        let count = self.last_turn_count;
        if count > 0 {
            self.scroller.update(cx, |state, cx| {
                let _ = state.remeasure_items(0..count, cx);
            });
        }
        cx.notify();
    }

    fn matching_commands(&self, value: &str, cx: &App) -> Vec<SlashCommand> {
        if !value.starts_with('/') || value.chars().any(char::is_whitespace) {
            return Vec::new();
        }
        let needle = value.trim_start_matches('/').to_lowercase();
        self.store
            .read(cx)
            .commands
            .iter()
            .filter(|c| c.name.to_lowercase().contains(&needle))
            .take(8)
            .cloned()
            .collect()
    }

    fn set_input(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.focus(window, cx);
        });
        self.composer_error = None;
        cx.notify();
    }

    fn next_attachment_id(&mut self) -> u64 {
        let id = self.next_attachment_id;
        self.next_attachment_id = self.next_attachment_id.wrapping_add(1);
        id
    }

    fn add_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let mut changed = false;
        for path in paths {
            if self.attachments.len() >= MAX_ATTACHMENTS {
                self.composer_error = Some(format!("一条消息最多支持 {MAX_ATTACHMENTS} 个附件"));
                break;
            }
            let Ok(meta) = std::fs::metadata(path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "附件".to_string());
            let mime = mime_for_name(&name);
            let is_image = mime.starts_with("image/");
            let id = self.next_attachment_id();
            self.attachments.push(ComposerAttachment {
                id,
                name,
                path: Some(path.clone()),
                bytes: None,
                mime,
                is_image,
                size: meta.len(),
            });
            changed = true;
        }
        if changed {
            self.composer_error = None;
            cx.notify();
        }
    }

    fn add_pasted_image(&mut self, format: ImageFormat, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if self.attachments.len() >= MAX_ATTACHMENTS {
            self.composer_error = Some(format!("一条消息最多支持 {MAX_ATTACHMENTS} 个附件"));
            cx.notify();
            return;
        }
        let id = self.next_attachment_id();
        let name = format!("粘贴图片-{id}.{}", format.extension());
        let size = bytes.len() as u64;
        self.attachments.push(ComposerAttachment {
            id,
            name,
            path: None,
            bytes: Some((format, bytes)),
            mime: format.mime_type().to_string(),
            is_image: true,
            size,
        });
        self.composer_error = None;
        cx.notify();
    }

    fn remove_attachment(&mut self, id: u64, cx: &mut Context<Self>) {
        self.attachments.retain(|att| att.id != id);
        cx.notify();
    }

    fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("选择附件".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = rx.await;
            let _ = this.update_in(cx, |view, _window, cx| match result {
                Ok(Ok(Some(paths))) => view.add_paths(&paths, cx),
                Ok(Ok(None)) => {}
                Ok(Err(e)) => {
                    view.composer_error = Some(format!("选择文件失败：{e}"));
                    cx.notify();
                }
                Err(_) => {}
            });
        })
        .detach();
    }

    fn build_attachments(&self) -> (Vec<ImageAttachment>, Vec<FileAttachment>) {
        let mut images = Vec::new();
        let mut files = Vec::new();
        for attachment in &self.attachments {
            let path = attachment
                .path
                .as_ref()
                .map(|p| p.to_string_lossy().to_string());
            if attachment.is_image {
                images.push(ImageAttachment {
                    name: Some(attachment.name.clone()),
                    data: attachment
                        .bytes
                        .as_ref()
                        .map(|(_, bytes)| base64::engine::general_purpose::STANDARD.encode(bytes)),
                    path,
                    mime_type: Some(attachment.mime.clone()),
                });
            } else {
                files.push(FileAttachment {
                    name: Some(attachment.name.clone()),
                    data: None,
                    path,
                });
            }
        }
        (images, files)
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        if text.trim().is_empty() && self.attachments.is_empty() {
            return;
        }
        let (images, files) = self.build_attachments();
        let result = self.store.update(cx, |store, cx| {
            store.send_prompt_with_attachments(text, images, files, cx)
        });
        match result {
            Ok(()) => {
                self.input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.input.update(cx, |state, cx| state.focus(window, cx));
                self.attachments.clear();
                self.composer_error = None;
                self.scroller
                    .update(cx, |state, cx| state.scroll_to_end(cx));
            }
            Err(e) => self.composer_error = Some(e),
        }
        cx.notify();
    }

    fn render_composer_attachment(
        &self,
        att: &ComposerAttachment,
        cx: &mut Context<Self>,
    ) -> Attachment {
        let media = if att.is_image {
            if let Some(path) = &att.path {
                AttachmentMedia::new().src(path.clone())
            } else if let Some((format, bytes)) = &att.bytes {
                AttachmentMedia::new().src(Arc::new(Image::from_bytes(*format, bytes.clone())))
            } else {
                AttachmentMedia::new().child(Icon::new(IconName::Image))
            }
        } else {
            AttachmentMedia::new().child(Icon::new(IconName::FileText))
        };
        let id = att.id;
        Attachment::new()
            .id(SharedString::from(format!("composer-att-{id}")))
            .media(media)
            .content(
                AttachmentContent::new()
                    .title(AttachmentTitle::new(att.name.clone()))
                    .description(AttachmentDescription::new(format!(
                        "{} · {}",
                        att.kind_label(),
                        crate::format::format_file_size(att.size)
                    ))),
            )
            .on_remove(cx.listener(move |this, _, _, cx| {
                this.remove_attachment(id, cx);
            }))
    }

    fn render_composer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = crate::theme::palette(cx);
        let value = self.input.read(cx).value().to_string();
        let streaming = self.store.read(cx).is_active_streaming();
        let has_text = !value.trim().is_empty();
        let has_payload = has_text || !self.attachments.is_empty();
        let commands = self.matching_commands(&value, cx);
        let weak = cx.weak_entity();
        let on_paste = move |item: &ClipboardItem, _window: &mut Window, cx: &mut App| {
            let mut handled = false;
            let weak = weak.clone();
            let _ = weak.update(cx, |this, cx| {
                for entry in item.entries() {
                    match entry {
                        ClipboardEntry::Image(image) => {
                            this.add_pasted_image(image.format, image.bytes.clone(), cx);
                            handled = true;
                        }
                        ClipboardEntry::ExternalPaths(paths) => {
                            this.add_paths(paths.paths(), cx);
                            handled = true;
                        }
                        ClipboardEntry::String(_) => {}
                    }
                }
            });
            handled
        };

        v_flex()
            .w_full()
            .max_w(px(780.))
            .gap(px(6.))
            .when_some(self.composer_error.clone(), |this, err| {
                this.child(Alert::error("composer-error", err).small())
            })
            .when(!commands.is_empty(), |this| {
                this.child(
                    v_flex()
                        .gap(px(2.))
                        .p(px(6.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(c.border)
                        .bg(c.elevated)
                        .children(commands.into_iter().map(|cmd| {
                            let insert = format!("/{} ", cmd.name);
                            h_flex()
                                .id(SharedString::from(format!("slash-{}", cmd.name)))
                                .w_full()
                                .gap(px(10.))
                                .items_center()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .hover(|s| s.bg(c.muted))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.set_input(insert.clone(), window, cx);
                                }))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_medium()
                                        .child(format!("/{}", cmd.name)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(c.muted_fg)
                                        .child(cmd.description.clone()),
                                )
                        })),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .gap(px(8.))
                    .p(px(12.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.elevated)
                    .when(!self.attachments.is_empty(), |this| {
                        this.child(
                            AttachmentGroup::new("composer-attachments")
                                .with_edge_fade(c.elevated)
                                .w_full()
                                .children(
                                    self.attachments
                                        .iter()
                                        .map(|att| self.render_composer_attachment(att, cx)),
                                ),
                        )
                    })
                    .child(
                        Textarea::new(&self.input)
                            .appearance(false)
                            .bordered(false)
                            .w_full()
                            .on_paste(on_paste),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(8.))
                            .items_center()
                            .child(
                                Button::new("attach-files")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::FilePlus)
                                    .tooltip("添加附件（也可以拖入文件或粘贴图片）")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.pick_files(window, cx);
                                    })),
                            )
                            .child(div().flex_1().text_xs().text_color(c.muted_fg).child(
                                if streaming {
                                    "Enter 可引导当前回答 · Shift+Enter 换行"
                                } else {
                                    "Enter 发送 · Shift+Enter 换行 · 支持拖入文件 / 粘贴图片"
                                },
                            ))
                            .when(streaming, |this| {
                                this.child(
                                    Button::new("stop-stream")
                                        .outline()
                                        .small()
                                        .icon(IconName::Square)
                                        .label("停止")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.store
                                                .update(cx, |store, cx| store.stop_active(cx));
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(has_payload && !streaming, |this| {
                                this.child(
                                    Button::new("send-message")
                                        .primary()
                                        .small()
                                        .icon(IconName::ArrowUp)
                                        .label("发送")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.send(window, cx);
                                        })),
                                )
                            })
                            .when(!has_payload && !streaming, |this| {
                                this.child(
                                    Button::new("send-message")
                                        .primary()
                                        .small()
                                        .icon(IconName::ArrowUp)
                                        .label("发送")
                                        .disabled(true),
                                )
                            }),
                    ),
            )
    }
}

#[derive(Clone)]
struct RenderUnit {
    turn_id: u64,
    role: Role,
    blocks: Vec<Block>,
    complete: bool,
}

fn build_render_units(turns: &[Turn]) -> Vec<RenderUnit> {
    let mut units: Vec<RenderUnit> = Vec::new();
    for turn in turns {
        if turn.role == Role::Assistant {
            if let Some(last) = units.last_mut() {
                if last.role == Role::Assistant {
                    last.blocks.extend(turn.blocks.iter().cloned());
                    last.complete = turn.status == TurnStatus::Complete;
                    continue;
                }
            }
        }
        units.push(RenderUnit {
            turn_id: turn.id,
            role: turn.role,
            blocks: turn.blocks.clone(),
            complete: turn.status == TurnStatus::Complete,
        });
    }
    units
}

#[derive(Clone)]
enum ActivityEntry {
    Thinking {
        id: String,
        content: String,
        streaming: bool,
    },
    Tool {
        tc: ToolCallBlock,
    },
}

fn strip_mcp_namespace(name: &str) -> &str {
    let Some(rest) = name.strip_prefix("mcp__") else {
        return name;
    };
    match rest.rfind("__") {
        Some(sep) if sep > 0 => &rest[sep + 2..],
        _ => name,
    }
}

fn parse_args_object(args: &str) -> Option<serde_json::Map<String, Value>> {
    let value: Value = serde_json::from_str(args).ok()?;
    value.as_object().cloned()
}

fn pick_string(args: Option<&serde_json::Map<String, Value>>, keys: &[&str]) -> Option<String> {
    let map = args?;
    for key in keys {
        if let Some(value) = map.get(*key).and_then(Value::as_str) {
            if !value.trim().is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn arg_string(args: Option<&serde_json::Map<String, Value>>, keys: &[&str]) -> String {
    pick_string(args, keys).unwrap_or_default()
}

fn to_title_case(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch == '-' || ch == '_' { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => {
                    format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn summarize_tool(name: &str, args: &str) -> String {
    let tool = strip_mcp_namespace(name);
    let parsed = parse_args_object(args);
    let p = |keys: &[&str]| arg_string(parsed.as_ref(), keys);
    match tool {
        "read" | "read_file" => {
            let path = p(&["path", "uri", "file_path"]);
            return if path.is_empty() {
                "查看文件".into()
            } else {
                format!("查看 {path}")
            };
        }
        "write" | "write_file" | "create_file" => {
            let path = p(&["path", "file_path"]);
            return if path.is_empty() {
                "写入文件".into()
            } else {
                format!("写入 {path}")
            };
        }
        "edit" | "edit_file" | "file_edit" => {
            let path = p(&["path", "file_path"]);
            return if path.is_empty() {
                "编辑文件".into()
            } else {
                format!("编辑 {path}")
            };
        }
        "bash" | "shell" | "execute_command" | "run" => {
            let command = p(&["command", "cmd"]);
            return if command.is_empty() {
                "运行命令".into()
            } else {
                format!("运行 {command}")
            };
        }
        "glob" => {
            let pattern = p(&["pattern"]);
            return if pattern.is_empty() {
                "查找文件".into()
            } else {
                format!("查找 {pattern}")
            };
        }
        "grep" => {
            let pattern = p(&["pattern"]);
            return if pattern.is_empty() {
                "搜索代码".into()
            } else {
                format!("搜索 {pattern}")
            };
        }
        "web_search" | "search" => {
            let query = p(&["query", "q"]);
            return if query.is_empty() {
                "网页搜索".into()
            } else {
                format!("搜索 {query}")
            };
        }
        "web_fetch" | "fetch" => {
            let url = p(&["url"]);
            return if url.is_empty() {
                "抓取网页".into()
            } else {
                format!("抓取 {url}")
            };
        }
        _ => {}
    }
    let readable = to_title_case(tool);
    if let Some(map) = parsed.as_ref() {
        let keys: Vec<&String> = map.keys().collect();
        if keys.len() == 1 {
            let value = &map[keys[0]];
            let short = match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let meaningful = !short.is_empty()
                && short != "{}"
                && short
                    .chars()
                    .any(|ch| !ch.is_whitespace() && !matches!(ch, '"' | '\'' | '`'));
            if meaningful {
                return format!("{readable} · {short}");
            }
            return readable;
        }
        if keys.len() > 1 {
            let joined = keys
                .iter()
                .map(|key| key.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return format!("{readable} · {joined}");
        }
    }
    readable
}

struct EditArgs {
    path: Option<String>,
    old_text: Option<String>,
    new_text: Option<String>,
}

fn extract_edit(args: Option<&serde_json::Map<String, Value>>) -> Option<EditArgs> {
    let map = args?;
    let path = pick_string(Some(map), &["path", "file_path", "uri"]);
    let old_text = pick_string(
        Some(map),
        &["old_string", "old_text", "oldText", "old_str", "search"],
    );
    let new_text = pick_string(
        Some(map),
        &["new_string", "new_text", "newText", "new_str", "replace"],
    );
    if old_text.is_none() && new_text.is_none() {
        return None;
    }
    Some(EditArgs {
        path,
        old_text,
        new_text,
    })
}

fn extract_body(args: Option<&serde_json::Map<String, Value>>) -> Option<(Option<String>, String)> {
    let map = args?;
    let path = pick_string(Some(map), &["path", "file_path", "uri"]);
    let body = pick_string(
        Some(map),
        &[
            "content",
            "text",
            "body",
            "command",
            "cmd",
            "new_string",
            "new_text",
        ],
    )?;
    if !body.contains('\n') && body.chars().count() <= 120 {
        return None;
    }
    Some((path, body))
}

fn inline_fields(parsed: Option<&serde_json::Map<String, Value>>) -> Option<Vec<(String, String)>> {
    let map = parsed?;
    if map.is_empty() || map.len() > 3 {
        return None;
    }
    let mut out = Vec::new();
    for (key, raw) in map {
        let value = match raw {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Bool(flag) => flag.to_string(),
            _ => return None,
        };
        if value.chars().count() > 200 || value.contains('\n') {
            return None;
        }
        out.push((key.clone(), value));
    }
    Some(out)
}

fn tool_icon_for(name: &str, c: Palette) -> (IconName, gpui::Hsla) {
    let plain = strip_mcp_namespace(name);
    if plain == "write_file"
        || plain == "create_file"
        || plain == "file_edit"
        || plain.starts_with("edit")
    {
        (IconName::FilePen, c.warning)
    } else if plain == "execute_command" || plain == "run" || plain.starts_with("bash") {
        (IconName::SquareTerminal, c.info)
    } else {
        (IconName::Wrench, c.secondary_fg)
    }
}

fn chat_toggle_handler(
    weak: &WeakEntity<ChatView>,
    key: String,
    default_open: bool,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let weak = weak.clone();
    move |_, _, cx| {
        if let Some(view) = weak.upgrade() {
            let key = key.clone();
            view.update(cx, |this, cx| this.toggle_ui(key, default_open, cx));
        }
    }
}

fn render_tool_status(status: ToolStatus, c: Palette) -> AnyElement {
    match status {
        ToolStatus::Streaming => h_flex()
            .gap(px(4.))
            .items_center()
            .flex_shrink_0()
            .child(Spinner::new().small().color(c.primary))
            .child(div().text_xs().text_color(c.primary).child("准备中"))
            .into_any_element(),
        ToolStatus::Running => h_flex()
            .gap(px(4.))
            .items_center()
            .flex_shrink_0()
            .child(Spinner::new().small().color(c.warning))
            .child(div().text_xs().text_color(c.warning).child("运行中"))
            .into_any_element(),
        ToolStatus::Error => h_flex()
            .gap(px(4.))
            .items_center()
            .flex_shrink_0()
            .child(
                Icon::new(IconName::CircleAlert)
                    .size(px(13.))
                    .text_color(c.danger),
            )
            .child(div().text_xs().text_color(c.danger).child("失败"))
            .into_any_element(),
        ToolStatus::Done => Icon::new(IconName::Check)
            .size(px(14.))
            .text_color(c.success)
            .into_any_element(),
    }
}

fn render_tool_args_content(
    args_str: &str,
    parsed: Option<&serde_json::Map<String, Value>>,
    edit: Option<&EditArgs>,
    body: Option<&(Option<String>, String)>,
    c: Palette,
) -> AnyElement {
    if let Some(edit) = edit {
        let mut col = v_flex().w_full().min_w_0().gap(px(2.));
        if let Some(path) = edit.path.as_ref() {
            col = col.child(div().text_xs().text_color(c.muted_fg).child(path.clone()));
        }
        let mut lines = v_flex().w_full().min_w_0().gap(px(0.));
        if let Some(old) = edit.old_text.as_ref() {
            for line in old.split('\n') {
                lines = lines.child(
                    div()
                        .text_xs()
                        .text_color(c.danger)
                        .child(format!("-{line}")),
                );
            }
        }
        if let Some(new) = edit.new_text.as_ref() {
            for line in new.split('\n') {
                lines = lines.child(
                    div()
                        .text_xs()
                        .text_color(c.success)
                        .child(format!("+{line}")),
                );
            }
        }
        return col
            .child(
                div()
                    .w_full()
                    .max_h(px(260.))
                    .overflow_y_scrollbar()
                    .child(lines),
            )
            .into_any_element();
    }
    if let Some((path, body)) = body {
        let mut col = v_flex().w_full().min_w_0().gap(px(2.));
        if let Some(path) = path.as_ref() {
            col = col.child(div().text_xs().text_color(c.muted_fg).child(path.clone()));
        }
        return col
            .child(
                div()
                    .w_full()
                    .max_h(px(260.))
                    .overflow_y_scrollbar()
                    .text_xs()
                    .text_color(c.secondary_fg)
                    .line_height(px(18.))
                    .child(body.clone()),
            )
            .into_any_element();
    }
    if let Some(fields) = inline_fields(parsed) {
        return v_flex()
            .w_full()
            .min_w_0()
            .gap(px(2.))
            .children(fields.into_iter().map(|(key, value)| {
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.))
                    .items_start()
                    .child(
                        div()
                            .w(px(80.))
                            .flex_shrink_0()
                            .truncate()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(key),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(c.secondary_fg)
                            .child(value),
                    )
            }))
            .into_any_element();
    }
    let formatted = serde_json::from_str::<Value>(args_str)
        .ok()
        .and_then(|value| serde_json::to_string_pretty(&value).ok())
        .unwrap_or_else(|| args_str.to_string());
    div()
        .w_full()
        .max_h(px(260.))
        .overflow_y_scrollbar()
        .text_xs()
        .text_color(c.secondary_fg)
        .line_height(px(18.))
        .child(formatted)
        .into_any_element()
}

fn render_tool_call_card(
    tc: &ToolCallBlock,
    session_id: Option<&str>,
    key: &str,
    toggles: &HashMap<String, bool>,
    weak: &WeakEntity<ChatView>,
    cx: &mut App,
) -> AnyElement {
    let _ = session_id;
    let c = palette(cx);
    let status = tc.status;
    let is_running = matches!(status, ToolStatus::Streaming | ToolStatus::Running);
    let is_error = status == ToolStatus::Error;
    let result_text = tc.result.clone().unwrap_or_default();
    let live_text = tc.partial_result.clone().unwrap_or_default();
    let has_result = !result_text.is_empty() || !live_text.is_empty();
    let has_args = !tc.input.is_empty();
    let expandable = has_args || has_result;
    let default_open = is_error;
    let expanded = toggles.get(key).copied().unwrap_or(default_open);

    let parsed = parse_args_object(&tc.input);
    let edit = extract_edit(parsed.as_ref());
    let body = extract_body(parsed.as_ref());
    let summary = {
        let s = summarize_tool(&tc.name, &tc.input);
        if s.is_empty() {
            if tc.name.is_empty() {
                "工具调用".into()
            } else {
                tc.name.clone()
            }
        } else {
            s
        }
    };
    let meta = if let Some(edit) = edit.as_ref() {
        let removed = edit
            .old_text
            .as_ref()
            .map(|t| t.split('\n').count())
            .unwrap_or(0);
        let added = edit
            .new_text
            .as_ref()
            .map(|t| t.split('\n').count())
            .unwrap_or(0);
        Some(format!("+{added} −{removed}"))
    } else if !result_text.is_empty() {
        let lines = result_text.trim_end_matches('\n').split('\n').count();
        if lines > 1 {
            Some(format!("{lines} 行"))
        } else {
            None
        }
    } else {
        None
    };

    let mut header = h_flex()
        .id(SharedString::from(format!("{key}-header")))
        .w_full()
        .min_w_0()
        .gap(px(8.))
        .items_center()
        .px(px(10.))
        .py(px(7.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .font_medium()
                .text_color(c.fg)
                .child(summary),
        )
        .when_some(meta, |this, meta| {
            this.child(
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child(meta),
            )
        })
        .child(render_tool_status(status, c))
        .when(expandable, |this| {
            this.child(
                Icon::new(if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(px(13.))
                .text_color(c.muted_fg),
            )
        });
    if expandable {
        header = header
            .cursor_pointer()
            .hover(|style| style.bg(c.hover))
            .on_click(chat_toggle_handler(weak, key.to_string(), default_open));
    }

    let mut card = v_flex()
        .w_full()
        .min_w_0()
        .rounded(px(8.))
        .border_1()
        .border_color(if is_error {
            crate::theme::alpha(c.danger, 0.3)
        } else {
            c.hairline
        })
        .bg(if is_error {
            crate::theme::alpha(c.danger, 0.1)
        } else {
            crate::theme::alpha(c.hover, 0.5)
        })
        .child(header);

    if expandable && expanded {
        let mut detail = v_flex()
            .w_full()
            .min_w_0()
            .gap(px(8.))
            .px(px(10.))
            .py(px(8.))
            .border_t_1()
            .border_color(c.hairline);
        if has_args {
            detail = detail.child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(3.))
                    .child(div().text_xs().text_color(c.muted_fg).child("参数"))
                    .child(render_tool_args_content(
                        &tc.input,
                        parsed.as_ref(),
                        edit.as_ref(),
                        body.as_ref(),
                        c,
                    )),
            );
        }
        if has_result {
            let display = if is_running && !live_text.is_empty() {
                live_text.clone()
            } else {
                result_text.clone()
            };
            let result_key = format!("{key}-result-full");
            let full_open = toggles.get(&result_key).copied().unwrap_or(false);
            const CLIENT_TRUNCATE_AT: usize = 4000;
            let char_count = display.chars().count();
            let truncated = char_count > CLIENT_TRUNCATE_AT && !full_open;
            let shown: String = if truncated {
                display.chars().take(CLIENT_TRUNCATE_AT).collect::<String>() + "\n…"
            } else {
                display
            };
            let mut result_section = v_flex()
                .w_full()
                .min_w_0()
                .gap(px(3.))
                .child(div().text_xs().text_color(c.muted_fg).child("结果"))
                .child(
                    div()
                        .w_full()
                        .max_h(px(300.))
                        .overflow_y_scrollbar()
                        .text_xs()
                        .text_color(if is_error { c.danger } else { c.secondary_fg })
                        .line_height(px(18.))
                        .child(shown),
                );
            if char_count > CLIENT_TRUNCATE_AT {
                let label = if full_open {
                    "收起".to_string()
                } else {
                    format!("展开全部（共 {char_count} 字符）")
                };
                result_section = result_section.child(
                    Button::new(SharedString::from(format!("{key}-result-toggle")))
                        .ghost()
                        .xsmall()
                        .label(label)
                        .on_click(chat_toggle_handler(weak, result_key, false)),
                );
            }
            detail = detail.child(result_section);
        }
        if !tc.name.trim().is_empty() {
            detail = detail.child(
                div()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child(tc.name.clone()),
            );
        }
        card = card.child(detail);
    }
    card.into_any_element()
}

fn render_thinking_block(
    key: &str,
    content: &str,
    streaming: bool,
    toggles: &HashMap<String, bool>,
    weak: &WeakEntity<ChatView>,
    cx: &mut App,
) -> AnyElement {
    let c = palette(cx);
    let default_open = streaming;
    let open = toggles.get(key).copied().unwrap_or(default_open);
    let mut trigger = h_flex()
        .id(SharedString::from(format!("{key}-trigger")))
        .w_full()
        .gap(px(6.))
        .items_center()
        .px(px(10.))
        .py(px(7.))
        .cursor_pointer()
        .hover(|style| style.bg(c.hover))
        .on_click(chat_toggle_handler(weak, key.to_string(), default_open))
        .child(
            div()
                .text_xs()
                .font_medium()
                .text_color(c.muted_fg)
                .child("思考过程"),
        )
        .when(streaming, |this| {
            this.child(Spinner::new().small().color(c.primary))
        })
        .child(div().flex_1())
        .child(
            Icon::new(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(12.))
            .text_color(c.muted_fg),
        );
    let mut card = v_flex()
        .w_full()
        .min_w_0()
        .rounded(px(8.))
        .border_1()
        .border_color(if open {
            crate::theme::alpha(c.primary, 0.15)
        } else {
            c.hairline
        })
        .bg(if open {
            crate::theme::alpha(c.primary, 0.03)
        } else {
            crate::theme::alpha(c.primary, 0.0)
        })
        .child(trigger);
    if open && !content.is_empty() {
        card = card.child(
            div()
                .id(SharedString::from(format!("{key}-content")))
                .w_full()
                .max_h(px(192.))
                .overflow_y_scrollbar()
                .px(px(10.))
                .pb(px(10.))
                .text_xs()
                .text_color(c.muted_fg)
                .line_height(px(20.))
                .child(content.to_string()),
        );
    }
    card.into_any_element()
}

fn render_activity_group(
    entries: &[ActivityEntry],
    session_id: Option<&str>,
    unit_id: u64,
    group_idx: usize,
    toggles: &HashMap<String, bool>,
    weak: &WeakEntity<ChatView>,
    cx: &mut App,
) -> AnyElement {
    if entries.is_empty() {
        return div().into_any_element();
    }
    let c = palette(cx);
    let group_key = format!("act-{unit_id}-{group_idx}");
    let open = toggles.get(&group_key).copied().unwrap_or(false);

    let live = entries.iter().rev().find(|entry| match entry {
        ActivityEntry::Thinking { streaming, .. } => *streaming,
        ActivityEntry::Tool { tc } => {
            matches!(tc.status, ToolStatus::Streaming | ToolStatus::Running)
        }
    });
    let label = match live {
        Some(ActivityEntry::Thinking { .. }) => "思考中".to_string(),
        Some(ActivityEntry::Tool { tc }) => {
            let s = summarize_tool(&tc.name, &tc.input);
            if s.is_empty() {
                "工具调用".to_string()
            } else {
                s
            }
        }
        None => entries
            .iter()
            .rev()
            .find_map(|entry| match entry {
                ActivityEntry::Tool { tc } => {
                    let s = summarize_tool(&tc.name, &tc.input);
                    if s.is_empty() {
                        Some("工具调用".to_string())
                    } else {
                        Some(s)
                    }
                }
                _ => None,
            })
            .unwrap_or_else(|| "思考过程".to_string()),
    };

    let trigger = h_flex()
        .id(SharedString::from(format!("{group_key}-trigger")))
        .max_w_full()
        .gap(px(6.))
        .items_center()
        .px(px(10.))
        .py(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(c.hairline)
        .cursor_pointer()
        .hover(|style| style.bg(c.hover))
        .on_click(chat_toggle_handler(weak, group_key.clone(), false))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(c.secondary_fg)
                .child(label),
        )
        .child(
            Icon::new(if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(px(12.))
            .text_color(c.muted_fg),
        );

    let mut container = v_flex().w_full().min_w_0().items_start().child(trigger);
    if open {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (idx, entry) in entries.iter().enumerate() {
            let node = match entry {
                ActivityEntry::Thinking { .. } => Icon::new(IconName::Sparkles)
                    .size(px(13.))
                    .text_color(c.warning)
                    .into_any_element(),
                ActivityEntry::Tool { tc } => {
                    let (icon, color) = tool_icon_for(&tc.name, c);
                    Icon::new(icon)
                        .size(px(13.))
                        .text_color(color)
                        .into_any_element()
                }
            };
            let content = match entry {
                ActivityEntry::Thinking {
                    id,
                    content,
                    streaming,
                } => {
                    let key = format!("think-{unit_id}-{id}");
                    render_thinking_block(&key, content, *streaming, toggles, weak, cx)
                }
                ActivityEntry::Tool { tc } => {
                    let key = format!("tool-{unit_id}-{}", tc.id);
                    render_tool_call_card(tc, session_id, &key, toggles, weak, cx)
                }
            };
            rows.push(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.))
                    .items_start()
                    .when(idx + 1 < entries.len(), |this| this.pb(px(8.)))
                    .child(
                        div()
                            .relative()
                            .size(px(22.))
                            .flex_shrink_0()
                            .rounded_full()
                            .border_1()
                            .border_color(c.hairline)
                            .bg(c.surface)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(node),
                    )
                    .child(div().flex_1().min_w_0().child(content))
                    .into_any_element(),
            );
        }
        container = container.child(
            v_flex()
                .relative()
                .w_full()
                .min_w_0()
                .pt(px(8.))
                .pl(px(4.))
                .child(
                    div()
                        .absolute()
                        .left(px(14.))
                        .top(px(18.))
                        .bottom(px(12.))
                        .w(px(1.))
                        .bg(c.hairline),
                )
                .children(rows),
        );
    }
    container.into_any_element()
}

fn render_system_notice(
    notice: &NoticeBlock,
    unit_id: u64,
    block_idx: usize,
    c: Palette,
) -> AnyElement {
    let id = format!("notice-{unit_id}-{block_idx}-{}", notice.id);
    match notice.kind.as_str() {
        "turn" => h_flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .py(px(2.))
            .child(div().flex_1().h(px(1.)).bg(c.hairline))
            .when(!notice.detail.is_empty(), |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(notice.detail.clone()),
                )
            })
            .child(
                Icon::new(IconName::ArrowRight)
                    .size(px(10.))
                    .text_color(c.muted_fg),
            )
            .into_any_element(),
        "compaction" => {
            let active = notice.status == "active";
            let failed = notice.status == "error" || notice.is_error;
            let color = if failed {
                c.danger
            } else if active {
                c.info
            } else {
                c.muted_fg
            };
            let border = if failed {
                crate::theme::alpha(c.danger, 0.25)
            } else {
                crate::theme::alpha(c.info, if active { 0.25 } else { 0.15 })
            };
            let bg = if failed {
                crate::theme::alpha(c.danger, 0.1)
            } else if active {
                crate::theme::alpha(c.info, 0.1)
            } else {
                crate::theme::alpha(c.info, 0.05)
            };
            let mut card =
                v_flex()
                    .w_full()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(8.))
                            .items_center()
                            .px(px(10.))
                            .py(px(7.))
                            .when(active, |this| {
                                this.child(Spinner::new().small().color(c.info))
                            })
                            .when(!active, |this| {
                                this.child(
                                    Icon::new(if failed {
                                        IconName::CircleX
                                    } else {
                                        IconName::Check
                                    })
                                    .size(px(13.))
                                    .text_color(if failed { c.danger } else { c.info }),
                                )
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(color)
                                    .child("会话压缩"),
                            )
                            .child(div().flex_1())
                            .when(active, |this| {
                                this.child(div().text_xs().text_color(c.muted_fg).child("压缩中…"))
                            })
                            .when(failed, |this| {
                                this.child(div().text_xs().text_color(c.danger).child("压缩失败"))
                            })
                            .when(notice.status == "done" && !failed, |this| {
                                this.child(div().text_xs().text_color(c.info).child("已完成"))
                            }),
                    );
            if !notice.detail.is_empty() && !active {
                card = card.child(
                    div()
                        .w_full()
                        .border_t_1()
                        .border_color(c.hairline)
                        .px(px(10.))
                        .py(px(7.))
                        .text_xs()
                        .text_color(c.muted_fg)
                        .line_height(px(19.))
                        .child(notice.detail.clone()),
                );
            }
            card.into_any_element()
        }
        "retry" => {
            let active = notice.status == "active";
            let failed = notice.status == "error" || notice.is_error;
            let color = if failed {
                c.danger
            } else if active {
                c.warning
            } else {
                c.success
            };
            let border = if failed {
                crate::theme::alpha(c.danger, 0.25)
            } else if active {
                crate::theme::alpha(c.warning, 0.25)
            } else {
                crate::theme::alpha(c.success, 0.15)
            };
            let bg = if failed {
                crate::theme::alpha(c.danger, 0.1)
            } else if active {
                crate::theme::alpha(c.warning, 0.1)
            } else {
                crate::theme::alpha(c.success, 0.05)
            };
            let mut head = h_flex()
                .w_full()
                .gap(px(8.))
                .items_center()
                .px(px(10.))
                .py(px(7.));
            if active {
                head = head.child(Spinner::new().small().color(c.warning));
            } else {
                head = head.child(
                    Icon::new(if failed {
                        IconName::CircleX
                    } else {
                        IconName::Check
                    })
                    .size(px(13.))
                    .text_color(if failed { c.danger } else { c.success }),
                );
            }
            head = head
                .child(
                    div()
                        .text_xs()
                        .font_medium()
                        .text_color(color)
                        .child("自动重试"),
                )
                .when_some(
                    notice.attempt.zip(notice.max_attempts),
                    |this, (attempt, max)| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child(format!("{attempt}/{max}")),
                        )
                    },
                )
                .child(div().flex_1())
                .when(active, |this| {
                    this.child(div().text_xs().text_color(c.muted_fg).child("重试中…"))
                })
                .when(notice.status == "done" && !failed, |this| {
                    this.child(div().text_xs().text_color(c.success).child("重试成功"))
                })
                .when(failed, |this| {
                    this.child(div().text_xs().text_color(c.danger).child("已达上限"))
                });
            let mut card = v_flex()
                .w_full()
                .rounded(px(8.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .child(head);
            if !notice.detail.is_empty() {
                card = card.child(
                    div()
                        .w_full()
                        .border_t_1()
                        .border_color(c.hairline)
                        .px(px(10.))
                        .py(px(7.))
                        .text_xs()
                        .text_color(c.muted_fg)
                        .line_height(px(19.))
                        .child(notice.detail.clone()),
                );
            }
            card.into_any_element()
        }
        _ => {
            let failed = notice.is_error || notice.status == "error";
            let (color, border, bg) = if failed {
                (
                    c.danger,
                    crate::theme::alpha(c.danger, 0.25),
                    crate::theme::alpha(c.danger, 0.1),
                )
            } else {
                (
                    c.secondary_fg,
                    c.hairline,
                    crate::theme::alpha(c.hover, 0.5),
                )
            };
            v_flex()
                .id(SharedString::from(format!("notice-{id}")))
                .w_full()
                .gap(px(6.))
                .px(px(10.))
                .py(px(7.))
                .rounded(px(8.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(8.))
                        .items_center()
                        .child(
                            Icon::new(if failed {
                                IconName::TriangleAlert
                            } else {
                                IconName::Check
                            })
                            .size(px(13.))
                            .text_color(color),
                        )
                        .child(div().flex_1().min_w_0().text_xs().text_color(color).child(
                            if notice.detail.is_empty() {
                                "通知".to_string()
                            } else {
                                notice.detail.clone()
                            },
                        )),
                )
                .into_any_element()
        }
    }
}

fn render_basic_block(
    session_id: Option<&str>,
    unit_id: u64,
    block_idx: usize,
    block: &Block,
    weak: &WeakEntity<ChatView>,
    cx: &mut App,
) -> AnyElement {
    let c = palette(cx);
    match block {
        Block::Text {
            id,
            content,
            streaming,
        } => v_flex()
            .w_full()
            .text_color(c.fg)
            .when(*streaming && content.is_empty(), |this| {
                this.child(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .py(px(2.))
                        .child(Spinner::new().small().color(c.muted_fg))
                        .child(div().text_xs().text_color(c.muted_fg).child("正在生成…")),
                )
            })
            .when(!content.is_empty(), |this| {
                this.child(
                    TextView::markdown(format!("md-{unit_id}-{id}"), content.clone())
                        .selectable(true),
                )
            })
            .into_any_element(),
        Block::Thinking { .. } | Block::ToolCall(_) => div().into_any_element(),
        Block::SystemNotice(notice) => render_system_notice(notice, unit_id, block_idx, c),
        Block::File { name, size, .. } => Attachment::new()
            .id(SharedString::from(format!("file-{unit_id}-{block_idx}")))
            .xsmall()
            .media(AttachmentMedia::new().child(Icon::new(IconName::FileText)))
            .content(
                AttachmentContent::new()
                    .title(AttachmentTitle::new(name.clone()))
                    .description(AttachmentDescription::new(format!(
                        "文件 · {}",
                        crate::format::format_file_size(*size)
                    ))),
            )
            .into_any_element(),
        Block::Image {
            mime_type,
            data,
            url: _,
            path,
            ..
        } => {
            let mut title = "图片".to_string();
            let mut source: Option<gpui::ImageSource> = None;
            if let Some(path) = path {
                if let Some(name) = std::path::Path::new(path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                {
                    title = name;
                }
                source = Some(PathBuf::from(path).into());
            } else if let Some(data) = data {
                if let Some(format) = ImageFormat::from_mime_type(mime_type) {
                    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) {
                        source = Some(Arc::new(Image::from_bytes(format, bytes)).into());
                    }
                }
            }
            let mut attachment = Attachment::new()
                .id(SharedString::from(format!("image-{unit_id}-{block_idx}")))
                .content(
                    AttachmentContent::new()
                        .title(AttachmentTitle::new(title))
                        .description(AttachmentDescription::new(mime_type.clone())),
                );
            attachment = if let Some(source) = source {
                attachment.media(AttachmentMedia::new().src(source).w(px(180.)).h(px(120.)))
            } else {
                attachment
                    .xsmall()
                    .media(AttachmentMedia::new().child(Icon::new(IconName::Image)))
            };
            attachment.into_any_element()
        }
        Block::PermissionRequest {
            id,
            tool_name,
            tool_input,
            resolved,
        } => {
            if *resolved {
                return div().into_any_element();
            }
            let sid = session_id.map(str::to_string);
            let request_id = id.clone();
            let approved_id = request_id.clone();
            let denied_id = request_id.clone();
            let allow_sid = sid.clone();
            let deny_sid = sid.clone();
            let weak_allow = weak.clone();
            let weak_deny = weak.clone();
            let summary = summarize_tool(tool_name, &tool_input.to_string());
            let pretty =
                serde_json::to_string_pretty(tool_input).unwrap_or_else(|_| tool_input.to_string());
            v_flex()
                .w_full()
                .gap(px(8.))
                .overflow_hidden()
                .rounded(px(10.))
                .border_1()
                .border_color(crate::theme::alpha(c.warning, 0.3))
                .bg(crate::theme::alpha(c.warning, 0.1))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(8.))
                        .px(px(12.))
                        .py(px(8.))
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(c.warning)
                                .child(format!("允许执行「{summary}」？")),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .border_t_1()
                        .border_color(c.hairline)
                        .px(px(12.))
                        .py(px(8.))
                        .text_xs()
                        .text_color(c.secondary_fg)
                        .line_height(px(18.))
                        .child(pretty),
                )
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap(px(8.))
                        .px(px(12.))
                        .py(px(8.))
                        .border_t_1()
                        .border_color(c.hairline)
                        .child(
                            Button::new(format!("perm-deny-{tool_name}-{request_id}"))
                                .outline()
                                .small()
                                .label("拒绝")
                                .on_click(move |_, _, cx| {
                                    if let Some(sid) = deny_sid.clone() {
                                        if let Some(view) = weak_deny.upgrade() {
                                            view.update(cx, |this, cx| {
                                                this.store.update(cx, |store, cx| {
                                                    store.respond_permission(
                                                        &sid, &denied_id, false, cx,
                                                    );
                                                });
                                            });
                                        }
                                    }
                                }),
                        )
                        .child(
                            Button::new(format!("perm-allow-{tool_name}-{request_id}"))
                                .primary()
                                .small()
                                .label("允许")
                                .on_click(move |_, _, cx| {
                                    if let Some(sid) = allow_sid.clone() {
                                        if let Some(view) = weak_allow.upgrade() {
                                            view.update(cx, |this, cx| {
                                                this.store.update(cx, |store, cx| {
                                                    store.respond_permission(
                                                        &sid,
                                                        &approved_id,
                                                        true,
                                                        cx,
                                                    );
                                                });
                                            });
                                        }
                                    }
                                }),
                        ),
                )
                .into_any_element()
        }
    }
}

fn render_answer_text(blocks: &[Block]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { content, .. } if !content.trim().is_empty() => Some(content.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn render_unit_static(
    unit: &RenderUnit,
    session_id: Option<&str>,
    is_streaming: bool,
    toggles: &HashMap<String, bool>,
    weak: &WeakEntity<ChatView>,
    cx: &mut App,
) -> AnyElement {
    let c = palette(cx);
    match unit.role {
        Role::User => {
            let mut children: Vec<AnyElement> = Vec::new();
            let mut text = String::new();
            for (idx, block) in unit.blocks.iter().enumerate() {
                match block {
                    Block::Text { content, .. } => text.push_str(content),
                    other => children.push(render_basic_block(
                        session_id,
                        unit.turn_id,
                        idx,
                        other,
                        weak,
                        cx,
                    )),
                }
            }
            if !text.trim().is_empty() {
                children.push(
                    div()
                        .text_sm()
                        .line_height(px(24.))
                        .child(text)
                        .into_any_element(),
                );
            }
            Bubble::new()
                .alignment(MessageAlignment::End)
                .with_variant(BubbleVariant::Muted)
                .max_w(px(620.))
                .children(children)
                .into_any_element()
        }
        Role::Assistant => {
            let mut nodes: Vec<AnyElement> = Vec::new();
            let mut activity: Vec<ActivityEntry> = Vec::new();
            let mut group_idx = 0usize;
            for (idx, block) in unit.blocks.iter().enumerate() {
                match block {
                    Block::Thinking {
                        id,
                        content,
                        streaming,
                    } => {
                        activity.push(ActivityEntry::Thinking {
                            id: id.clone(),
                            content: content.clone(),
                            streaming: *streaming,
                        });
                    }
                    Block::ToolCall(tc) => {
                        activity.push(ActivityEntry::Tool { tc: tc.clone() });
                    }
                    Block::SystemNotice(notice) if notice.kind == "turn" => {}
                    Block::Text { content, .. } if content.trim().is_empty() => {}
                    other => {
                        if !activity.is_empty() {
                            let entries = std::mem::take(&mut activity);
                            nodes.push(render_activity_group(
                                &entries,
                                session_id,
                                unit.turn_id,
                                group_idx,
                                toggles,
                                weak,
                                cx,
                            ));
                            group_idx += 1;
                        }
                        nodes.push(render_basic_block(
                            session_id,
                            unit.turn_id,
                            idx,
                            other,
                            weak,
                            cx,
                        ));
                    }
                }
            }
            if !activity.is_empty() {
                let entries = std::mem::take(&mut activity);
                nodes.push(render_activity_group(
                    &entries,
                    session_id,
                    unit.turn_id,
                    group_idx,
                    toggles,
                    weak,
                    cx,
                ));
                group_idx += 1;
            }

            if unit.complete {
                let answer = render_answer_text(&unit.blocks);
                if !answer.trim().is_empty() {
                    let copy_key = format!("copy-{}", unit.turn_id);
                    let copied = toggles.get(&copy_key).copied().unwrap_or(false);
                    let weak_copy = weak.clone();
                    let key_copy = copy_key.clone();
                    let text_copy = answer;
                    nodes.push(
                        h_flex()
                            .w_full()
                            .gap(px(4.))
                            .items_center()
                            .mt(px(2.))
                            .child(
                                Button::new(SharedString::from(format!(
                                    "copy-answer-{}",
                                    unit.turn_id
                                )))
                                .ghost()
                                .xsmall()
                                .icon(if copied {
                                    IconName::Check
                                } else {
                                    IconName::Copy
                                })
                                .label(if copied { "已复制" } else { "复制" })
                                .when(copied, |this| this.text_color(c.success))
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        text_copy.clone(),
                                    ));
                                    if let Some(view) = weak_copy.upgrade() {
                                        view.update(cx, |this, cx| {
                                            if !this
                                                .ui_toggles
                                                .get(&key_copy)
                                                .copied()
                                                .unwrap_or(false)
                                            {
                                                this.toggle_ui(key_copy.clone(), false, cx);
                                            }
                                        });
                                    }
                                }),
                            )
                            .into_any_element(),
                    );
                }
            }

            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(10.))
                .text_color(c.fg)
                .children(nodes)
                .into_any_element()
        }
    }
}

impl Render for ChatView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = crate::theme::palette(cx);
        let (active_id, active_title, turns, streaming, empty) = {
            let store = self.store.read(cx);
            (
                store.active.clone(),
                store.active.as_ref().map(|id| store.session_title(id)),
                store.active_turns().to_vec(),
                store.is_active_streaming(),
                store.active.is_none() && store.active_turns().is_empty(),
            )
        };

        let units = build_render_units(&turns);
        let signature: usize = units
            .iter()
            .map(|unit| {
                unit.blocks
                    .iter()
                    .map(|b| match b {
                        Block::Text { content, .. } => content.len(),
                        Block::Thinking { content, .. } => content.len(),
                        Block::ToolCall(tc) => {
                            tc.input.len()
                                + tc.result.as_ref().map(String::len).unwrap_or(0)
                                + tc.partial_result.as_ref().map(String::len).unwrap_or(0)
                        }
                        Block::SystemNotice(n) => n.detail.len(),
                        _ => 1,
                    })
                    .sum::<usize>()
            })
            .sum();

        let unit_count = units.len();
        if self.rendered_session != active_id {
            self.rendered_session = active_id.clone();
            self.last_turn_count = unit_count;
            self.last_signature = signature;
            self.scroller
                .update(cx, |state, cx| state.reset(unit_count, cx));
        } else {
            if unit_count != self.last_turn_count {
                if unit_count > self.last_turn_count {
                    let added = unit_count - self.last_turn_count;
                    self.scroller.update(cx, |state, cx| {
                        let _ = state.append(added, cx);
                    });
                } else {
                    self.scroller
                        .update(cx, |state, cx| state.reset(unit_count, cx));
                }
                self.last_turn_count = unit_count;
            }
            if signature != self.last_signature {
                self.last_signature = signature;
                if unit_count > 0 {
                    let last = unit_count - 1;
                    self.scroller.update(cx, |state, cx| {
                        let _ = state.remeasure_items(last..unit_count, cx);
                    });
                }
            }
        }

        let hero =
            v_flex()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .px(px(24.))
                .child(
                    Empty::new()
                        .w_full()
                        .max_w(px(780.))
                        .pb(px(40.))
                        .header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new()
                                        .with_variant(EmptyMediaVariant::Icon)
                                        .child(Icon::new(IconName::ChartCandlestick).size(px(22.))),
                                )
                                .title(EmptyTitle::new().child("今天想复盘什么？"))
                                .description(EmptyDescription::new().child(
                                    "说一句就行。行情、资金、涨停与自选，我会自己去找数据。",
                                )),
                        )
                        .child(div().h(px(8.)))
                        .child(self.render_composer(cx))
                        .child(
                            h_flex()
                                .gap(px(8.))
                                .flex_wrap()
                                .justify_center()
                                .mt(px(6.))
                                .children(SUGGESTIONS.iter().copied().map(|s| {
                                    Button::new(SharedString::from(format!("suggest-{s}")))
                                        .outline()
                                        .small()
                                        .label(s)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.set_input(s.to_string(), window, cx);
                                        }))
                                })),
                        ),
                );

        let last_turn = turns.last();
        let agent_phase = if turns.is_empty() {
            "idle"
        } else if last_turn.is_some_and(|turn| turn.is_error) {
            "error"
        } else if last_turn.is_some_and(|turn| turn.status == TurnStatus::InProgress) {
            if streaming {
                let has_running_tool = last_turn
                    .map(|turn| {
                        turn.blocks.iter().any(|block| {
                            matches!(
                                block,
                                Block::ToolCall(tc)
                                    if matches!(tc.status, ToolStatus::Running | ToolStatus::Streaming)
                            )
                        })
                    })
                    .unwrap_or(false);
                if has_running_tool {
                    "processing"
                } else {
                    "starting"
                }
            } else {
                "settled"
            }
        } else {
            "settled"
        };

        let weak = cx.weak_entity();
        let units_snapshot = Rc::new(units);
        let total_units = units_snapshot.len();
        let toggles_snapshot = Rc::new(self.ui_toggles.clone());
        let active_snapshot = active_id.clone();
        let message_scroller = MessageScroller::new(
            "chat-messages",
            self.scroller.clone(),
            move |ix, _window, cx| {
                let Some(unit) = units_snapshot.get(ix) else {
                    return div().into_any_element();
                };
                let is_streaming = streaming && ix + 1 == total_units;
                let row = render_unit_static(
                    unit,
                    active_snapshot.as_deref(),
                    is_streaming,
                    &toggles_snapshot,
                    &weak,
                    cx,
                );
                v_flex()
                    .w_full()
                    .max_w(px(840.))
                    .mx_auto()
                    .px(px(16.))
                    .child(row)
                    .into_any_element()
            },
        )
        .w_full()
        .flex_1()
        .min_h_0()
        .with_jump_button_label("回到最新")
        .with_bottom_fade(c.bg);

        v_flex()
            .id("chat-root")
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                this.add_paths(paths.paths(), cx);
            }))
            .child(
                h_flex()
                    .w_full()
                    .h(px(52.))
                    .flex_shrink_0()
                    .px(px(24.))
                    .gap(px(10.))
                    .items_center()
                    .border_b_1()
                    .border_color(c.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_medium()
                            .child(active_title.unwrap_or_else(|| "新会话".into())),
                    )
                    .when(streaming, |this| {
                        this.child(common::chip("生成中…", c.primary, c.muted))
                    }),
            )
            .when(empty, |this| this.child(hero))
            .when(!empty, |this| {
                let status_bar = match agent_phase {
                    "starting" | "processing" => {
                        let label = if agent_phase == "processing" {
                            "处理中"
                        } else {
                            "开始处理"
                        };
                        Some(
                            h_flex()
                                .w_full()
                                .max_w(px(840.))
                                .mx_auto()
                                .px(px(24.))
                                .py(px(4.))
                                .gap(px(8.))
                                .items_center()
                                .child(Spinner::new().small().color(c.primary))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(c.primary)
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(2.))
                                        .rounded_full()
                                        .bg(c.hairline)
                                        .child(
                                            div()
                                                .w(gpui::relative(0.5))
                                                .h(px(2.))
                                                .rounded_full()
                                                .bg(c.primary),
                                        ),
                                )
                                .into_any_element(),
                        )
                    }
                    "error" => Some(
                        h_flex()
                            .w_full()
                            .max_w(px(840.))
                            .mx_auto()
                            .px(px(24.))
                            .py(px(4.))
                            .gap(px(6.))
                            .items_center()
                            .child(
                                Icon::new(IconName::CircleX)
                                    .size(px(13.))
                                    .text_color(c.danger),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(c.danger)
                                    .child("处理出错"),
                            )
                            .into_any_element(),
                    ),
                    _ => None,
                };
                this.child(message_scroller)
                    .when_some(status_bar, |this, bar| this.child(bar))
                    .child(
                        v_flex()
                            .w_full()
                            .flex_shrink_0()
                            .items_center()
                            .px(px(24.))
                            .pt(px(8.))
                            .pb(px(16.))
                            .child(self.render_composer(cx)),
                    )
            })
    }
}

fn mime_for_name(name: &str) -> String {
    let guessed = attachment_store::guess_mime_from_name(name);
    if guessed != "application/octet-stream" {
        return guessed.to_string();
    }
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "tif" | "tiff" => "image/tiff",
        "md" => "text/markdown",
        "txt" => "text/plain",
        "json" => "application/json",
        "csv" => "text/csv",
        _ => "application/octet-stream",
    }
    .to_string()
}

fn notice_text(notice: &NoticeBlock) -> (String, String) {
    match notice.kind.as_str() {
        "retry" => {
            let attempt = match (notice.attempt, notice.max_attempts) {
                (Some(a), Some(m)) => format!(" {a}/{m}"),
                (Some(a), None) => format!(" {a}"),
                _ => String::new(),
            };
            let text = if notice.detail.is_empty() {
                format!("请求失败，正在重试{attempt}…")
            } else {
                format!("{}，正在重试{attempt}…", notice.detail)
            };
            ("重试".into(), text)
        }
        "compaction" => {
            let label = if notice.status == "active" {
                "压缩上下文…"
            } else if notice.status == "error" {
                "压缩上下文失败"
            } else {
                "已压缩上下文"
            };
            (label.into(), notice.detail.clone())
        }
        "turn" => ("工具结果".into(), notice.detail.clone()),
        _ => {
            if notice.is_error {
                ("错误".into(), notice.detail.clone())
            } else {
                ("提示".into(), notice.detail.clone())
            }
        }
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}
