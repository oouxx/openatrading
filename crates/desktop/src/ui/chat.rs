//! 对话页：消息转写 + 输入框 + 附件。

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use base64::Engine as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, App, ClipboardEntry, Context, Entity, ExternalPaths, ImageFormat,
    InteractiveElement as _, IntoElement, ListAlignment, ParentElement as _, PathPromptOptions,
    Render, SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled, Subscription,
    WeakEntity, Window,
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
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    message::MessageAlignment,
    message_scroller::{MessageScroller, MessageScrollerState},
    spinner::Spinner,
    text::TextView,
    v_flex, Disableable as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::*;
use openatrading_core::utils::attachment_store;
use openatrading_core::utils::attachments::{FileAttachment, ImageAttachment, MAX_ATTACHMENTS};

use crate::chat_model::{Block, NoticeBlock, Role, ToolCallBlock, ToolStatus, Turn, TurnStatus};
use crate::chat_store::{ChatStore, SlashCommand};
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
            _subs: vec![input_sub, store_sub, scroller_sub],
        }
    }

    pub fn focus_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| state.focus(window, cx));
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

    fn render_block_static(
        session_id: Option<&str>,
        turn_id: u64,
        block_kind_idx: usize,
        block: &Block,
        weak: &WeakEntity<ChatView>,
        cx: &mut App,
    ) -> AnyElement {
        match block {
            Block::Text {
                id,
                content,
                streaming,
            } => {
                let c = crate::theme::palette(cx);
                v_flex()
                    .w_full()
                    .text_color(c.fg)
                    .when(*streaming && content.is_empty(), |this| {
                        this.child(div().text_sm().text_color(c.muted_fg).child("正在生成…"))
                    })
                    .when(!content.is_empty(), |this| {
                        this.child(
                            TextView::markdown(format!("md-{turn_id}-{id}"), content.clone())
                                .selectable(true),
                        )
                    })
                    .into_any_element()
            }
            Block::Thinking {
                id: _,
                content,
                streaming,
            } => {
                let c = crate::theme::palette(cx);
                v_flex()
                    .w_full()
                    .gap(px(4.))
                    .pl(px(12.))
                    .border_l_2()
                    .border_color(c.border)
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(Icon::new(IconName::Sparkles).size(px(13.)))
                            .child(if *streaming {
                                "思考中…".to_string()
                            } else {
                                "思考过程".to_string()
                            }),
                    )
                    .when(!content.is_empty(), |this| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(c.muted_fg)
                                .line_height(px(21.))
                                .child(content.clone()),
                        )
                    })
                    .into_any_element()
            }
            Block::ToolCall(tc) => Self::render_tool_call_static(tc, cx),
            Block::SystemNotice(notice) => {
                let (label, text) = notice_text(notice);
                let id =
                    SharedString::from(format!("notice-{turn_id}-{block_kind_idx}-{}", notice.id));
                let has_detail = !text.is_empty();
                let message = if has_detail {
                    text.clone()
                } else {
                    label.clone()
                };
                let mut alert = if notice.is_error {
                    Alert::error(id, message)
                } else {
                    Alert::info(id, message)
                };
                if has_detail {
                    alert = alert.title(label);
                }
                alert.small().into_any_element()
            }
            Block::File { id: _, name, size } => Attachment::new()
                .id(SharedString::from(format!(
                    "file-{turn_id}-{block_kind_idx}"
                )))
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
                id: _,
                mime_type,
                data,
                url: _,
                path,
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
                    .id(SharedString::from(format!(
                        "image-{turn_id}-{block_kind_idx}"
                    )))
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
                let c = crate::theme::palette(cx);
                let sid = session_id.map(str::to_string);
                let request_id = id.clone();
                let approved_id = request_id.clone();
                let denied_id = request_id.clone();
                let allow_sid = sid.clone();
                let deny_sid = sid.clone();
                let weak_allow = weak.clone();
                let weak_deny = weak.clone();
                let tool_name_allow = tool_name.clone();
                let tool_name_deny = tool_name.clone();
                let request_id_allow = request_id.clone();
                let request_id_deny = request_id.clone();
                let mut card = v_flex()
                    .w_full()
                    .gap(px(8.))
                    .p(px(12.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(c.warning)
                    .bg(c.muted)
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(14.))
                                    .text_color(c.warning),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .child(format!("权限请求：{tool_name}")),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(tool_input.to_string()),
                    );
                if *resolved {
                    card = card.child(div().text_xs().text_color(c.muted_fg).child("已处理"));
                } else {
                    card = card.child(
                        h_flex()
                            .gap(px(8.))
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
                                        let _ = (&tool_name_allow, &request_id_allow);
                                    }),
                            )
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
                                        let _ = (&tool_name_deny, &request_id_deny);
                                    }),
                            ),
                    );
                }
                card.into_any_element()
            }
        }
    }

    fn render_tool_call_static(tc: &ToolCallBlock, cx: &mut App) -> AnyElement {
        let c = crate::theme::palette(cx);
        let (status_label, status_color) = match tc.status {
            ToolStatus::Streaming => ("准备中", c.info),
            ToolStatus::Running => ("执行中", c.warning),
            ToolStatus::Done => ("完成", c.success),
            ToolStatus::Error => ("失败", c.danger),
        };
        let input_preview = truncate_chars(&tc.input, 260);
        let result_text = tc
            .result
            .as_ref()
            .or(tc.partial_result.as_ref())
            .map(|s| truncate_chars(s, 700));
        GroupBox::new()
            .outline()
            .content_style(StyleRefinement::default().p_2())
            .child(
                v_flex()
                    .w_full()
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_center()
                            .child(
                                Icon::new(IconName::Wrench)
                                    .size(px(14.))
                                    .text_color(c.muted_fg),
                            )
                            .child(div().text_sm().font_medium().child(tc.name.clone()))
                            .child(common::chip(status_label, status_color, c.muted)),
                    )
                    .when(!input_preview.is_empty(), |this| {
                        this.child(div().text_xs().text_color(c.muted_fg).child(input_preview))
                    })
                    .when_some(result_text, |this, result| {
                        this.child(
                            div()
                                .p(px(8.))
                                .rounded(px(6.))
                                .bg(c.bg)
                                .text_xs()
                                .text_color(c.fg)
                                .child(result),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_turn_static(
        turn: &Turn,
        session_id: Option<&str>,
        weak: &WeakEntity<ChatView>,
        cx: &mut App,
    ) -> AnyElement {
        let c = crate::theme::palette(cx);
        match turn.role {
            Role::User => {
                let mut children: Vec<AnyElement> = Vec::new();
                for (idx, block) in turn.blocks.iter().enumerate() {
                    match block {
                        Block::Text { content, .. } => {
                            children.push(
                                div()
                                    .text_sm()
                                    .line_height(px(22.))
                                    .child(content.clone())
                                    .into_any_element(),
                            );
                        }
                        other => {
                            children.push(Self::render_block_static(
                                session_id, turn.id, idx, other, weak, cx,
                            ));
                        }
                    }
                }
                Bubble::new()
                    .alignment(MessageAlignment::End)
                    .with_variant(BubbleVariant::Muted)
                    .max_w(px(620.))
                    .children(children)
                    .into_any_element()
            }
            Role::Assistant => v_flex()
                .w_full()
                .gap(px(10.))
                .text_color(c.fg)
                .children(turn.blocks.iter().enumerate().map(|(idx, block)| {
                    Self::render_block_static(session_id, turn.id, idx, block, weak, cx)
                }))
                .into_any_element(),
        }
    }

    fn render_composer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = crate::theme::palette(cx);
        let value = self.input.read(cx).value().to_string();
        let streaming = self.store.read(cx).is_active_streaming();
        let has_text = !value.trim().is_empty();
        let has_payload = has_text || !self.attachments.is_empty();
        let commands = if value.starts_with('/') && !value.chars().any(char::is_whitespace) {
            let needle = value.trim_start_matches('/').to_lowercase();
            self.store
                .read(cx)
                .commands
                .iter()
                .filter(|c| c.name.to_lowercase().contains(&needle))
                .take(8)
                .cloned()
                .collect::<Vec<SlashCommand>>()
        } else {
            Vec::new()
        };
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

        let signature: usize = turns
            .iter()
            .map(|t| {
                t.blocks
                    .iter()
                    .map(|b| match b {
                        Block::Text { content, .. } => content.len(),
                        Block::Thinking { content, .. } => content.len(),
                        Block::ToolCall(tc) => {
                            tc.input.len() + tc.result.as_ref().map(String::len).unwrap_or(0)
                        }
                        Block::SystemNotice(n) => n.detail.len(),
                        _ => 1,
                    })
                    .sum::<usize>()
            })
            .sum();

        let turn_count = turns.len();
        if self.rendered_session != active_id {
            self.rendered_session = active_id.clone();
            self.last_turn_count = turn_count;
            self.last_signature = signature;
            self.scroller
                .update(cx, |state, cx| state.reset(turn_count, cx));
        } else {
            if turn_count != self.last_turn_count {
                if turn_count > self.last_turn_count {
                    let added = turn_count - self.last_turn_count;
                    self.scroller.update(cx, |state, cx| {
                        let _ = state.append(added, cx);
                    });
                } else {
                    self.scroller
                        .update(cx, |state, cx| state.reset(turn_count, cx));
                }
                self.last_turn_count = turn_count;
            }
            if signature != self.last_signature {
                self.last_signature = signature;
                if turn_count > 0 {
                    let last = turn_count - 1;
                    self.scroller.update(cx, |state, cx| {
                        let _ = state.remeasure_items(last..turn_count, cx);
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
        let turns_snapshot = Rc::new(turns);
        let active_snapshot = active_id.clone();
        let message_scroller = MessageScroller::new(
            "chat-messages",
            self.scroller.clone(),
            move |ix, _window, cx| {
                let Some(turn) = turns_snapshot.get(ix) else {
                    return div().into_any_element();
                };
                let row = ChatView::render_turn_static(turn, active_snapshot.as_deref(), &weak, cx);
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
