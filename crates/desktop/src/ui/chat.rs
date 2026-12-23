//! 对话页：消息转写 + 输入框。

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, img, px, AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    text::TextView,
    v_flex, Disableable as _,
};
use gpui_kit::*;

use crate::chat_model::{Block, NoticeBlock, Role, ToolCallBlock, ToolStatus, Turn, TurnStatus};
use crate::chat_store::{ChatStore, SlashCommand};
use crate::ui::common;

const SUGGESTIONS: [&str; 4] = ["复盘今日大盘", "资金流向了哪里", "整理首板晋级梯队", "看看我的自选"];

pub struct ChatView {
    store: Entity<ChatStore>,
    input: Entity<TextareaState>,
    composer_error: Option<String>,
    scroll_handle: ScrollHandle,
    last_signature: usize,
    pending_scroll: bool,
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
        let input_sub = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            match event {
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
            }
        });
        let store_sub = cx.observe(&store, |_, _, cx| cx.notify());
        Self {
            store,
            input,
            composer_error: None,
            scroll_handle: ScrollHandle::new(),
            last_signature: 0,
            pending_scroll: false,
            _subs: vec![input_sub, store_sub],
        }
    }

    pub fn focus_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |state, cx| state.focus(window, cx));
    }

    fn set_input(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |state, cx| {
            state.set_value(text, window, cx);
            state.focus(window, cx);
        });
        self.composer_error = None;
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        let result = self
            .store
            .update(cx, |store, cx| store.send_prompt(text, cx));
        match result {
            Ok(()) => {
                self.input
                    .update(cx, |state, cx| state.set_value("", window, cx));
                self.input.update(cx, |state, cx| state.focus(window, cx));
                self.composer_error = None;
                self.pending_scroll = true;
            }
            Err(e) => self.composer_error = Some(e),
        }
        cx.notify();
    }

    fn render_block(
        &self,
        session_id: Option<&str>,
        turn_id: u64,
        block_kind_idx: usize,
        block: &Block,
        cx: &mut Context<Self>,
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
                        this.child(
                            div()
                                .text_sm()
                                .text_color(c.muted_fg)
                                .child("正在生成…"),
                        )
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
                id,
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
            Block::ToolCall(tc) => self.render_tool_call(tc, cx),
            Block::SystemNotice(notice) => {
                let c = crate::theme::palette(cx);
                let (label, text) = notice_text(notice);
                let color = if notice.is_error {
                    c.danger
                } else {
                    c.muted_fg
                };
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_center()
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .bg(c.muted)
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(color)
                            .child(label),
                    )
                    .when(!text.is_empty(), |this| {
                        this.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child(text),
                        )
                    })
                    .into_any_element()
            }
            Block::File { id, name, size } => {
                let c = crate::theme::palette(cx);
                let _ = id;
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.bg)
                    .child(Icon::new(IconName::FileText).size(px(14.)))
                    .child(div().text_xs().child(name.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(crate::format::format_file_size(*size)),
                    )
                    .into_any_element()
            }
            Block::Image {
                id: _,
                mime_type,
                data: _,
                url: _,
                path,
            } => {
                let c = crate::theme::palette(cx);
                if let Some(path) = path.clone() {
                    div()
                        .child(
                            img(std::path::PathBuf::from(&path))
                                .max_w(px(360.))
                                .max_h(px(260.))
                                .rounded(px(8.)),
                        )
                        .into_any_element()
                } else {
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .bg(c.muted)
                        .child(Icon::new(IconName::Image).size(px(14.)))
                        .child(
                            div()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child(format!("图片附件（{mime_type}）")),
                        )
                        .into_any_element()
                }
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
                v_flex()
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
                            .child(Icon::new(IconName::TriangleAlert).size(px(14.)).text_color(c.warning))
                            .child(div().text_sm().font_medium().child(format!("权限请求：{tool_name}"))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(tool_input.to_string()),
                    )
                    .when(*resolved, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child("已处理"),
                        )
                    })
                    .when(!*resolved, |this| {
                        this.child(
                            h_flex()
                                .gap(px(8.))
                                .child(
                                    Button::new(format!("perm-allow-{tool_name}-{request_id}"))
                                        .primary()
                                        .small()
                                        .label("允许")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(sid) = allow_sid.clone() {
                                                this.store.update(cx, |store, cx| {
                                                    store.respond_permission(&sid, &approved_id, true, cx);
                                                });
                                            }
                                        })),
                                )
                                .child(
                                    Button::new(format!("perm-deny-{tool_name}-{request_id}"))
                                        .outline()
                                        .small()
                                        .label("拒绝")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(sid) = deny_sid.clone() {
                                                this.store.update(cx, |store, cx| {
                                                    store.respond_permission(&sid, &denied_id, false, cx);
                                                });
                                            }
                                        })),
                                ),
                        )
                    })
                    .into_any_element()
            }
        }
    }

    fn render_tool_call(&self, tc: &ToolCallBlock, cx: &mut Context<Self>) -> AnyElement {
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
        v_flex()
            .w_full()
            .gap(px(6.))
            .p(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(c.border)
            .bg(c.elevated)
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(Icon::new(IconName::Wrench).size(px(14.)).text_color(c.muted_fg))
                    .child(div().text_sm().font_medium().child(tc.name.clone()))
                    .child(common::chip(status_label, status_color, c.muted)),
            )
            .when(!input_preview.is_empty(), |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(input_preview),
                )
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
            })
            .into_any_element()
    }

    fn render_composer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = crate::theme::palette(cx);
        let value = self.input.read(cx).value().to_string();
        let streaming = self.store.read(cx).is_active_streaming();
        let has_text = !value.trim().is_empty();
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

        v_flex()
            .w_full()
            .max_w(px(780.))
            .gap(px(6.))
            .when_some(self.composer_error.clone(), |this, err| {
                this.child(div().text_xs().text_color(c.danger).child(err))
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
                    .child(
                        Textarea::new(&self.input)
                            .appearance(false)
                            .bordered(false)
                            .w_full(),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(8.))
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(c.muted_fg)
                                    .child(if streaming {
                                        "Enter 可引导当前回答 · Shift+Enter 换行"
                                    } else {
                                        "Enter 发送 · Shift+Enter 换行"
                                    }),
                            )
                            .when(streaming, |this| {
                                this.child(
                                    Button::new("stop-stream")
                                        .outline()
                                        .small()
                                        .icon(IconName::Square)
                                        .label("停止")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.store.update(cx, |store, cx| store.stop_active(cx));
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(has_text, |this| {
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
                            .when(!has_text && !streaming, |this| {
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
        if signature != self.last_signature {
            self.last_signature = signature;
            self.pending_scroll = true;
        }
        if self.pending_scroll {
            self.pending_scroll = false;
            self.scroll_handle.scroll_to_bottom();
        }

        let hero = v_flex()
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

        let messages = v_flex()
            .id("chat-messages")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll_handle)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(840.))
                    .mx_auto()
                    .px(px(28.))
                    .py(px(24.))
                    .gap(px(20.))
                    .children(turns.iter().map(|turn| self.render_turn(active_id.as_deref(), turn, cx))),
            );

        v_flex()
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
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
                        this.child(common::chip(
                            "生成中…",
                            c.primary,
                            c.muted,
                        ))
                    }),
            )
            .when(empty, |this| this.child(hero))
            .when(!empty, |this| {
                this.child(messages).child(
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

impl ChatView {
    fn render_turn(
        &self,
        session_id: Option<&str>,
        turn: &Turn,
        cx: &mut Context<Self>,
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
                            children.push(self.render_block(session_id, turn.id, idx, other, cx));
                        }
                    }
                }
                h_flex()
                    .w_full()
                    .justify_end()
                    .child(
                        v_flex()
                            .max_w(px(620.))
                            .gap(px(6.))
                            .px(px(14.))
                            .py(px(10.))
                            .rounded(px(10.))
                            .bg(c.muted)
                            .text_color(c.fg)
                            .children(children),
                    )
                    .into_any_element()
            }
            Role::Assistant => {
                let _ = turn.is_error;
                let _ = turn.status == TurnStatus::InProgress;
                v_flex()
                    .w_full()
                    .gap(px(10.))
                    .children(turn.blocks.iter().enumerate().map(|(idx, block)| {
                        self.render_block(session_id, turn.id, idx, block, cx)
                    }))
                    .into_any_element()
            }
        }
    }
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
