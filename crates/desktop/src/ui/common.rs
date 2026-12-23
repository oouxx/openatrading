//! 通用展示辅助：组合 gpui-kit 的 Empty / Tag / Spinner / Button 等组件，
//! 只保留项目的布局常量与文案口径，不重复实现组件外观。

use gpui::prelude::FluentBuilder as _;
use gpui::{
    px, ClickEvent, ElementId, Hsla, IntoElement, SharedString, StatefulInteractiveElement as _,
    Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::Button,
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
    h_flex,
    spinner::Spinner,
    table::{TableBody, TableCell, TableHead, TableHeader, TableRow},
    tag::Tag,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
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
    Tag::custom(bg, color, bg).rounded_full().child(text.into())
}

pub fn muted_chip(text: impl Into<SharedString>, cx: &App) -> Tag {
    let _ = cx;
    Tag::secondary().rounded_full().child(text.into())
}

/// 表头行：`cols` 中宽度为 0 的列作为弹性列，其余列右对齐固定宽度。
pub fn table_header(cols: &[(&str, f32)]) -> TableHeader {
    let cells: Vec<TableHead> = cols
        .iter()
        .map(|(label, width)| {
            let head = TableHead::new().child(label.to_string());
            if *width > 0. {
                head.w(px(*width)).text_right()
            } else {
                head
            }
        })
        .collect();
    TableHeader::new().child(TableRow::new().children(cells))
}

pub fn table_row(id: impl Into<ElementId>, hover: Hsla, cells: Vec<TableCell>) -> TableRow {
    TableRow::new()
        .id(id)
        .hover(move |style| style.bg(hover))
        .children(cells)
}

pub fn table_body(rows: Vec<TableRow>) -> TableBody {
    TableBody::new().children(rows)
}

/// 普通文本单元格。
pub fn cell_text(text: impl Into<SharedString>, color: Hsla, width: f32, right: bool) -> TableCell {
    let mut cell = TableCell::new();
    if width > 0. {
        cell = cell.w(px(width));
    }
    if right {
        cell = cell.text_right();
    }
    cell.text_sm().text_color(color).child(text.into())
}

/// 可点击单元格：内容铺满单元格，整列区域都能点。
pub fn cell_clickable(
    id: impl Into<ElementId>,
    content: impl IntoElement + 'static,
    width: f32,
    right: bool,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> TableCell {
    let mut cell = TableCell::new();
    if width > 0. {
        cell = cell.w(px(width));
    }
    if right {
        cell = cell.text_right();
    }
    cell.child(
        div()
            .id(id)
            .w_full()
            .min_w_0()
            .when(right, |this| this.text_right())
            .cursor_pointer()
            .on_click(handler)
            .child(content),
    )
}

/// 两行堆叠的第一列：标题 + 次要说明 + 可选第三行（如涨停原因）。
pub fn cell_stacked(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    extra: Option<String>,
    color: Hsla,
    muted: Hsla,
) -> TableCell {
    TableCell::new().child(
        v_flex()
            .min_w_0()
            .gap(px(1.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(color)
                    .child(title.into()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(subtitle.into()),
            )
            .when_some(extra, |this, text| {
                this.child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .text_color(muted)
                        .truncate()
                        .child(text),
                )
            }),
    )
}
