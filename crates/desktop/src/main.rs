extern crate gpui_kit as gpui;

mod backend;
mod chat_model;
mod chat_store;
mod format;
mod layout;
mod prefs;
mod state;
mod theme;
mod ui;

use gpui::*;
use gpui_kit::component::{ThemeMode, TitleBar};

fn main() {
    backend::load_env();
    openatrading_core::init::bind_pi_rs_home();
    if let Err(e) = openatrading_core::init::ensure_initialized() {
        eprintln!("[desktop] 初始化 .atrading 失败: {e}");
    }

    let (backend, _runtime) = match backend::Backend::start() {
        Ok(value) => value,
        Err(e) => {
            eprintln!("[desktop] 启动本地网关失败: {e:#}");
            std::process::exit(1);
        }
    };
    let prefs = prefs::UiPrefs::load();
    let initial_theme = prefs.theme.clone();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::component::set_locale("zh-CN");
            ui::shell::init_keybindings(cx);
            cx.set_app_identity("com.openatrading.desktop", "OpenATrading");
            if initial_theme == "dark" {
                theme::set_theme(ThemeMode::Dark, cx);
            } else {
                theme::set_theme(ThemeMode::Light, cx);
            }
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1440.), px(920.)), cx)),
                window_min_size: Some(size(px(1080.), px(720.))),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| ui::shell::AppRoot::new(window, cx, backend.clone(), prefs.clone()))
            })
            .detach_and_log_err(cx);
        });
}
