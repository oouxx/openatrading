extern crate gpui_kit as gpui;

mod backend;
mod chat_model;
mod chat_store;
mod format;
mod layout;
mod prefs;
mod state;
mod theme;
mod tray;
mod ui;
mod update_store;
mod updater;

use gpui::*;
use gpui_kit::component::{ThemeMode, TitleBar};

fn main() -> anyhow::Result<()> {
    backend::load_env();
    openatrading_core::init::bind_pi_rs_home();
    if let Err(e) = openatrading_core::init::ensure_initialized() {
        eprintln!("[desktop] 初始化 .atrading 失败: {e}");
    }

    let (backend, _runtime) = match backend::Backend::start() {
        Ok(value) => value,
        Err(e) => {
            eprintln!("[desktop] 启动本地网关失败: {e:#}");
            return Err(e);
        }
    };
    let prefs = prefs::UiPrefs::load();
    let initial_theme = prefs.theme.clone();

    let app = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets);
    app.on_reopen(tray::show_main_window);
    app.run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::set_locale("zh-CN");
        ui::shell::init_keybindings(cx);
        cx.set_app_identity("com.openatrading.desktop", "OpenATrading");
        if initial_theme == "dark" {
            theme::set_theme(ThemeMode::Dark, cx);
        } else {
            theme::set_theme(ThemeMode::Light, cx);
        }
        let updates = cx.new(|_| update_store::UpdateController::new(backend.clone()));
        updates.update(cx, |controller, cx| controller.start_background(cx));
        tray::init(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() && !tray::is_quitting() {
                tray::mark_quitting();
                cx.quit();
            }
        })
        .detach();
        cx.on_app_restart(|_| tray::mark_quitting()).detach();
        cx.on_system_notification_response(|response, cx| {
            if response.tag.as_ref() == "update-ready" {
                tray::show_main_window(cx);
            }
        });
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1440.), px(920.)), cx)),
            window_min_size: Some(size(px(1080.), px(720.))),
            ..TitleBar::window_options()
        };
        let backend_for_window = backend.clone();
        let prefs_for_window = prefs.clone();
        let updates_for_window = updates.clone();
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                ui::shell::AppRoot::new(
                    window,
                    cx,
                    backend_for_window.clone(),
                    prefs_for_window.clone(),
                    updates_for_window.clone(),
                )
            })
        })
        .detach_and_log_err(cx);
    });
    Ok(())
}
