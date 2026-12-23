//! 跨视图共享的工作区状态。

use gpui::{Context, EventEmitter};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveStock {
    /// 行情代码（Yahoo 风：`600519.SS`）
    pub code: String,
    pub name: String,
}

#[derive(Default)]
pub struct ActiveStockState {
    pub stock: Option<ActiveStock>,
}

impl EventEmitter<ActiveStockChanged> for ActiveStockState {}

pub struct ActiveStockChanged;

impl ActiveStockState {
    pub fn set(&mut self, code: String, name: String, cx: &mut Context<Self>) {
        if self
            .stock
            .as_ref()
            .map(|s| s.code == code && s.name == name)
            .unwrap_or(false)
        {
            return;
        }
        self.stock = Some(ActiveStock { code, name });
        cx.notify();
    }
}
