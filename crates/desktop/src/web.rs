//! WASM 入口：把桌面端 UI 编译进浏览器，经同源 HTTP/SSE/WS 访问 gateway。

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::*;
use gpui_kit::assets::Assets;
use gpui_kit::component::{Theme, ThemeMode};
use wasm_bindgen::prelude::*;

use crate::backend::Backend;
use crate::ui;
use crate::update_store::UpdateController;
use crate::{prefs, theme};

thread_local! {
    static APPLICATION: RefCell<Option<ApplicationHandle>> = const { RefCell::new(None) };
}

fn web_application() -> Application {
    use gpui_kit::web::{CanvasFontFallback, WebBackendPreference, WebPlatform};

    let platform = Rc::new(WebPlatform::new_with_backend_and_font_fallback(
        false,
        WebBackendPreference::Auto,
        CanvasFontFallback::EmojiAndCjk,
    ));
    let http_client = Arc::new(platform.fetch_http_client());
    Application::with_platform(platform).with_http_client(http_client)
}

fn asset_endpoint() -> String {
    web_sys::window()
        .and_then(|window| window.location().origin().ok())
        .map(|origin| format!("{origin}/app"))
        .unwrap_or_else(|| "/app".to_owned())
}

/// 由页面加载器在 wasm 初始化后调用。
#[allow(clippy::incompatible_msrv)]
#[wasm_bindgen]
pub fn run(api_base: Option<String>) -> Result<(), JsValue> {
    console_error_panic_hook::set_once();
    let _ = console_log::init_with_level(log::Level::Info);
    gpui_kit::platform::web_init();

    let prefs = prefs::UiPrefs::load();
    let initial_theme = prefs.theme.clone();
    let backend = Arc::new(Backend::for_origin(api_base.unwrap_or_default()));

    let app = web_application().with_assets(Assets::new(asset_endpoint()));
    let launch = move |cx: &mut App| {
        gpui_kit::init(cx);
        gpui_kit::component::set_locale("zh-CN");
        ui::shell::init_keybindings(cx);

        let ui_font = Cow::Borrowed(include_bytes!("../fonts/Inter-Regular.ttf").as_slice());
        let cjk_font =
            Cow::Borrowed(include_bytes!("../fonts/NotoSansSC-Regular-subset.ttf").as_slice());
        let mono_font =
            Cow::Borrowed(include_bytes!("../fonts/JetBrainsMono-Regular.ttf").as_slice());
        let system_font =
            Cow::Borrowed(include_bytes!("../fonts/IBMPlexSans-Regular.ttf").as_slice());
        if let Err(error) =
            cx.text_system()
                .add_fonts(vec![ui_font, cjk_font, mono_font, system_font])
        {
            panic!("Failed to load fonts: {error}");
        }

        if initial_theme == "dark" {
            theme::set_theme(ThemeMode::Dark, cx);
        } else {
            theme::set_theme(ThemeMode::Light, cx);
        }
        Theme::update(cx, |theme| {
            theme.font_family = "Inter".into();
            theme.mono_font_family = "JetBrains Mono".into();
        });

        let updates = cx.new(|_| UpdateController::new(backend.clone()));
        updates.update(cx, |controller, cx| controller.start_background(cx));
        let backend_for_window = backend.clone();
        let prefs_for_window = prefs.clone();
        let updates_for_window = updates.clone();
        gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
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
        cx.activate(true);
    };

    APPLICATION.with(|slot| {
        *slot.borrow_mut() = Some(app.run_embedded(launch));
    });
    Ok(())
}
