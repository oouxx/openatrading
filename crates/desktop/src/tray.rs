//! 系统托盘：native 提供托盘/后台常驻，wasm 为 no-op 平台适配。

#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(not(target_family = "wasm"))]
pub use native::{
    hide_window, init, is_quitting, mark_quitting, quit_app, register_window, restart_app,
    should_hide_on_close, show_main_window,
};

#[cfg(target_family = "wasm")]
mod wasm;
#[cfg(target_family = "wasm")]
pub use wasm::{
    hide_window, init, is_quitting, mark_quitting, quit_app, register_window, restart_app,
    should_hide_on_close, show_main_window,
};
