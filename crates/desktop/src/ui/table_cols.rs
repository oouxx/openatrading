//! 表格列宽：拖动表头右缘改宽，按表格 id 存在 `desktop-ui.json`（只属于桌面端本机）。
//!
//! 宽度表放在线程本地而不是某个视图里：表头、行单元格、拖拽回调分别在不同地方渲染，
//! 读同一份「表格 id → 各列宽度」才能对齐；拖动中只改内存，松手才落盘。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use gpui::{div, Context, IntoElement, Pixels, Render, Window};

use crate::prefs::UiPrefs;

/// 定宽列的下限：再窄数字就放不下了。
const MIN_COL_WIDTH: f32 = 48.;
const MAX_COL_WIDTH: f32 = 420.;
/// 弹性列（默认宽 0）的下限，防止名字被拖到只剩一个字。
pub const MIN_FLEX_COL_WIDTH: f32 = 96.;

thread_local! {
    static WIDTHS: RefCell<Option<HashMap<String, Vec<f32>>>> = const { RefCell::new(None) };
    static DRAG_ORIGIN: Cell<Option<(Pixels, f32)>> = const { Cell::new(None) };
    static DIRTY: Cell<bool> = const { Cell::new(false) };
}

fn with_widths<R>(f: impl FnOnce(&mut HashMap<String, Vec<f32>>) -> R) -> R {
    WIDTHS.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Some(UiPrefs::load().table_columns);
        }
        f(slot.as_mut().expect("table widths initialized"))
    })
}

/// 表格各列当前宽度：存过拖动结果就用存的，缺的列用默认值（0 表示弹性列）。
pub fn widths(table: &'static str, defaults: &[f32]) -> Vec<f32> {
    with_widths(|map| {
        let saved = map.get(table);
        defaults
            .iter()
            .enumerate()
            .map(|(ix, default)| {
                saved
                    .and_then(|values| values.get(ix))
                    .copied()
                    .filter(|width| width.is_finite() && *width > 0.)
                    .unwrap_or(*default)
            })
            .collect()
    })
}

pub fn begin_drag(origin_x: Pixels, width: f32) {
    DRAG_ORIGIN.set(Some((origin_x, width)));
}

pub fn drag_origin() -> Option<(Pixels, f32)> {
    DRAG_ORIGIN.get()
}

/// 拖动中更新第 ix 列宽度（按 1px 取整并夹在上下限内），返回宽度是否真的变了。
pub fn resize(table: &'static str, defaults: &[f32], ix: usize, width: f32) -> bool {
    if ix >= defaults.len() {
        return false;
    }
    let min = if defaults[ix] > 0. {
        MIN_COL_WIDTH
    } else {
        MIN_FLEX_COL_WIDTH
    };
    let next = width.round().clamp(min, MAX_COL_WIDTH);
    let mut current = widths(table, defaults);
    if current[ix].round() == next {
        return false;
    }
    current[ix] = next;
    with_widths(|map| {
        map.insert(table.to_string(), current);
    });
    DIRTY.set(true);
    true
}

/// 松手时把拖动结果写进 `desktop-ui.json`。
pub fn end_drag() {
    DRAG_ORIGIN.set(None);
    if !DIRTY.replace(false) {
        return;
    }
    let snapshot = with_widths(|map| map.clone());
    let mut prefs = UiPrefs::load();
    prefs.table_columns = snapshot;
    prefs.save();
}

/// 拖动列宽时跟着指针的占位视图：不画任何东西，列宽变化本身就是反馈。
#[derive(Clone)]
pub struct ColumnDrag {
    pub table: &'static str,
    pub ix: usize,
}

impl ColumnDrag {
    pub fn new(table: &'static str, ix: usize) -> Self {
        Self { table, ix }
    }

    pub fn matches(&self, table: &'static str, ix: usize) -> bool {
        self.table == table && self.ix == ix
    }
}

impl Render for ColumnDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
