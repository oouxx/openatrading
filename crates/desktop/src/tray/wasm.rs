//! 浏览器没有系统托盘，全部按 no-op 处理。

use gpui::{AnyWindowHandle, App, Window};

pub fn register_window(_handle: AnyWindowHandle) {}

pub fn is_quitting() -> bool {
    false
}

pub fn mark_quitting() {}

pub fn should_hide_on_close() -> bool {
    false
}

pub fn hide_window(_window: &mut Window, _cx: &mut App) {}

pub fn show_main_window(cx: &mut App) {
    cx.activate(true);
}

pub fn quit_app(cx: &App) {
    cx.quit();
}

pub fn restart_app(_cx: &mut App) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().reload();
    }
}

pub fn init(_cx: &mut App) {}
