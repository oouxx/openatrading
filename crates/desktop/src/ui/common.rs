//! 通用展示辅助：组合 gpui-kit 的 Empty / Tag / Spinner 等组件，
//! 只保留项目的布局常量与文案口径，不重复实现组件外观。

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    px, ClickEvent, DragMoveEvent, ElementId, Hsla, IntoElement, MouseButton, MouseDownEvent,
    SharedString, StatefulInteractiveElement as _, WeakEntity, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    spinner::Spinner,
    table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
    tag::Tag,
    v_flex, ActiveTheme as _, Icon, Sizable as _,
};
use gpui_kit::*;

use crate::theme::Palette;
use crate::ui::table_cols::{self, ColumnDrag, MIN_FLEX_COL_WIDTH};

/// 密集数据面板：`GroupBox::outline()` 默认内容区是 `p_4` + `gap_4`（16px 内边距、
/// 16px 行间距），五档十档光行距就吃掉 176px。数据面板统一收到 8px 内边距、
/// 4px 标题距、2px 行距。
pub fn dense_group_box(title: impl IntoElement + 'static) -> GroupBox {
    GroupBox::new()
        .outline()
        .gap_1()
        .title(title)
        .content_style(gpui::StyleRefinement::default().p(px(8.)).gap(px(2.)))
}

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

pub fn loading_state(label: &'static str, cx: &App) -> impl IntoElement {
    h_flex()
        .gap_2()
        .p_6()
        .items_center()
        .text_color(cx.theme().muted_foreground)
        .child(Spinner::new().small())
        .child(div().text_sm().child(label))
}

/// 状态标签：统一使用 gpui-kit `Tag`，保留调用方语义色（文字色 / 背景色）。
pub fn chip(text: impl Into<SharedString>, color: Hsla, bg: Hsla) -> Tag {
    Tag::custom(bg, color, bg).rounded_full().child(text.into())
}

/// 一个表格的列定义：表头文案 + 默认宽度（0 为弹性列，吃掉剩余宽度）。
///
/// 拖动后的实际宽度优先：表头和行里的单元格必须读同一份宽度，列才对得齐。
pub struct TableCols {
    id: &'static str,
    labels: Vec<&'static str>,
    defaults: Vec<f32>,
    widths: Vec<f32>,
}

impl TableCols {
    pub fn new(id: &'static str, cols: &[(&'static str, f32)]) -> Self {
        let labels = cols.iter().map(|(label, _)| *label).collect();
        let defaults: Vec<f32> = cols.iter().map(|(_, width)| *width).collect();
        let widths = table_cols::widths(id, &defaults);
        Self {
            id,
            labels,
            defaults,
            widths,
        }
    }

    /// 第 ix 列当前宽度，行里的单元格直接用它的值。
    pub fn w(&self, ix: usize) -> f32 {
        self.widths.get(ix).copied().unwrap_or(0.)
    }

    /// 表格的最小宽度：定宽列按当前宽度、弹性列按下限，窄于它时由外层横向滚动。
    pub fn min_width(&self) -> f32 {
        self.widths
            .iter()
            .map(|width| {
                if *width > 0. {
                    *width
                } else {
                    MIN_FLEX_COL_WIDTH
                }
            })
            .sum()
    }

    /// 表头单元格：定宽列右缘挂一条可拖的把手。
    pub fn head<W: 'static>(&self, ix: usize, c: Palette, weak: WeakEntity<W>) -> TableHead {
        let label = self.labels.get(ix).copied().unwrap_or_default().to_string();
        self.head_with(ix, c, weak, label)
    }

    /// 自定义内容的表头单元格（自选表的可排序表头用），列宽与拖拽把手同表头。
    pub fn head_with<W: 'static>(
        &self,
        ix: usize,
        c: Palette,
        weak: WeakEntity<W>,
        content: impl IntoElement + 'static,
    ) -> TableHead {
        let width = self.w(ix);
        let head = TableHead::new().text_size(px(11.));
        if width > 0. {
            let base_width = Rc::new(Cell::new(width));
            let head = head.child(content).w(px(width)).min_w(px(width));
            let head = if self.defaults.get(ix).is_some_and(|default| *default > 0.) {
                head.text_right()
            } else {
                head
            };
            head.relative().child(self.handle(ix, base_width, c, weak))
        } else {
            let measured = Rc::new(Cell::new(MIN_FLEX_COL_WIDTH));
            let measured_for_content = Rc::clone(&measured);
            // TableHead.small() 左右各 6px padding；prepaint 读到的是内容宽度，补回 padding
            // 才接近列宽，拖动时不会跳一下。
            let content = div()
                .w_full()
                .min_w_0()
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(bound) = bounds.first() {
                        let width = bound.size.width.as_f32() + 12.;
                        if width > 0. {
                            measured_for_content.set(width);
                        }
                    }
                })
                .child(div().w_full().min_w_0().child(content));
            head.child(content)
                .min_w(px(MIN_FLEX_COL_WIDTH))
                .relative()
                .child(self.handle(ix, measured, c, weak))
        }
    }

    pub fn header<W: 'static>(&self, c: Palette, weak: WeakEntity<W>) -> TableHeader {
        let cells: Vec<TableHead> = (0..self.widths.len())
            .map(|ix| self.head(ix, c, weak.clone()))
            .collect();
        TableHeader::new().child(TableRow::new().children(cells))
    }

    /// 整个表格：表头 + 行。`.small()` 是密集档（单元格内边距 3/6）。
    pub fn view<W: 'static>(
        &self,
        c: Palette,
        rows: Vec<TableRow>,
        weak: WeakEntity<W>,
    ) -> AnyElement {
        Table::new()
            .id(self.id)
            .small()
            .min_w(px(self.min_width()))
            .child(self.header(c, weak))
            .child(table_body(rows))
            .into_any_element()
    }

    fn handle<W: 'static>(
        &self,
        ix: usize,
        base_width: Rc<Cell<f32>>,
        c: Palette,
        weak: WeakEntity<W>,
    ) -> impl IntoElement {
        let table = self.id;
        let defaults = self.defaults.clone();
        h_flex()
            .id(SharedString::from(format!("col-resize-{table}-{ix}")))
            .occlude()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(6.))
            .justify_end()
            .cursor_col_resize()
            .hover(move |style| style.bg(c.hover))
            .child(div().h_full().w(px(1.)).bg(c.hairline))
            .on_mouse_down(
                MouseButton::Left,
                move |e: &MouseDownEvent, _window, _cx| {
                    let width = base_width.get().max(MIN_FLEX_COL_WIDTH);
                    table_cols::begin_drag(e.position.x, width);
                },
            )
            .on_drag(ColumnDrag::new(table, ix), |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| drag.clone())
            })
            .on_drag_move(move |e: &DragMoveEvent<ColumnDrag>, _window, cx| {
                if !e.drag(cx).matches(table, ix) {
                    return;
                }
                let Some((origin_x, origin_width)) = table_cols::drag_origin() else {
                    return;
                };
                let next = origin_width + (e.event.position.x - origin_x).as_f32();
                if table_cols::resize(table, &defaults, ix, next) {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, _| table_cols::end_drag())
            .on_mouse_up_out(MouseButton::Left, move |_, _, _| table_cols::end_drag())
    }
}

/// 行：单行文字的行高下限 26px；两行堆叠的首列自己撑高。
pub fn table_row(id: impl Into<ElementId>, hover: Hsla, cells: Vec<TableCell>) -> TableRow {
    TableRow::new()
        .id(id)
        .min_h(px(26.))
        .hover(move |style| style.bg(hover))
        .children(cells)
}

pub fn table_body(rows: Vec<TableRow>) -> TableBody {
    TableBody::new().children(rows)
}

/// 普通文本单元格；弹性列（宽度 0）内文字按列宽截断，避免溢出到相邻列。
pub fn cell_text(text: impl Into<SharedString>, color: Hsla, width: f32, right: bool) -> TableCell {
    let mut cell = TableCell::new();
    if width > 0. {
        cell = cell.w(px(width)).min_w(px(width));
    } else {
        cell = cell.min_w(px(MIN_FLEX_COL_WIDTH));
    }
    if right {
        cell = cell.text_right();
    }
    let text = text.into();
    if width > 0. {
        cell.text_xs().text_color(color).child(text)
    } else {
        cell.child(
            div()
                .w_full()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(color)
                .child(text),
        )
    }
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
        cell = cell.w(px(width)).min_w(px(width));
    } else {
        cell = cell.min_w(px(MIN_FLEX_COL_WIDTH));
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

/// 定宽单元格的外框：把组件默认的 100px 最小宽换成实际列宽，
/// 否则 60/78 这种窄列会被顶宽，窄格里直接把右边几列挤出去。
pub fn cell_box(width: f32) -> TableCell {
    let cell = TableCell::new();
    if width > 0. {
        cell.w(px(width)).min_w(px(width))
    } else {
        cell.min_w(px(MIN_FLEX_COL_WIDTH))
    }
}

/// 两行堆叠的第一列：标题 + 次要说明 + 可选第三行（如涨停原因）。
///
/// 标题 12px、说明 11px：密集表格里首列多一行就多 14px，字号不往下收就装不下。
pub fn cell_stacked(
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    extra: Option<String>,
    color: Hsla,
    muted: Hsla,
    width: f32,
) -> TableCell {
    let subtitle: SharedString = subtitle.into();
    let cell = TableCell::new();
    let cell = if width > 0. {
        cell.w(px(width)).min_w(px(width))
    } else {
        cell.min_w(px(MIN_FLEX_COL_WIDTH))
    };
    cell.child(
        v_flex()
            .min_w_0()
            .gap(px(1.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(color)
                    .child(title.into()),
            )
            .when(!subtitle.is_empty(), |this| {
                this.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(muted)
                        .child(subtitle),
                )
            })
            .when_some(extra, |this, text| {
                this.child(
                    div()
                        .min_w_0()
                        .text_size(px(11.))
                        .text_color(muted)
                        .truncate()
                        .child(text),
                )
            }),
    )
}
