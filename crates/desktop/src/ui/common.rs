//! 通用展示辅助：组合 gpui-kit 的 Empty / Tag / Spinner / Button 等组件，
//! 只保留项目的布局常量与文案口径，不重复实现组件外观。

use gpui::prelude::FluentBuilder as _;
use gpui::{px, Hsla, SharedString};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
    button::Button,
    empty::{
        Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
    },
    h_flex, spinner::Spinner, tag::Tag, v_flex,
};
use gpui_kit::*;

/// 标准空状态：在可用区域内居中展示标题、说明与可选图标，内部使用 gpui-kit `Empty`。
pub fn empty_block(
    title: impl Into<SharedString>,
    hint: Option<String>,
    icon: Option<IconName>,
) -> Empty {
    let mut header = EmptyHeader::new().title(EmptyTitle::new().child(title.into()));
    if let Some(icon) = icon {
        header = header.media(
            EmptyMedia::new()
                .with_variant(EmptyMediaVariant::Icon)
                .child(Icon::new(icon).size(px(20.))),
        );
    }
    if let Some(hint) = hint.filter(|h| !h.trim().is_empty()) {
        header = header.description(EmptyDescription::new().child(hint));
    }
    Empty::new().header(header)
}

pub fn empty_state(
    title: impl Into<SharedString>,
    hint: Option<String>,
    _cx: &App,
) -> impl IntoElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .child(empty_block(title, hint, None))
}

pub fn loading_state(label: &'static str, cx: &App) -> impl IntoElement {
    h_flex()
        .gap_2()
        .p_6()
        .items_center()
        .text_color(cx.theme().muted_foreground)
        .child(Spinner::new().small())
        .child(div().text_sm().child(label))
}

pub fn error_state(
    message: impl Into<SharedString>,
    on_retry: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .gap_2()
        .p_6()
        .items_start()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().danger)
                .child(message.into()),
        )
        .child(
            Button::new("retry")
                .outline()
                .small()
                .icon(IconName::RefreshCw)
                .label("重试")
                .on_click(on_retry),
        )
}

/// 状态标签：统一使用 gpui-kit `Tag`，保留调用方语义色（文字色 / 背景色）。
pub fn chip(text: impl Into<SharedString>, color: Hsla, bg: Hsla) -> Tag {
    Tag::custom(bg, color, bg)
        .rounded_full()
        .child(text.into())
}

pub fn muted_chip(text: impl Into<SharedString>, cx: &App) -> Tag {
    let _ = cx;
    Tag::secondary().rounded_full().child(text.into())
}
