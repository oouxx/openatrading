//! WASM 入口：把桌面端 UI 编译进浏览器，经同源 HTTP/SSE/WS 访问 gateway。

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::*;
use gpui_kit::component::{Theme, ThemeMode};
use wasm_bindgen::prelude::*;

use crate::backend::Backend;
use crate::ui;
use crate::update_store::UpdateController;
use crate::{prefs, theme};

thread_local! {
    static APPLICATION: RefCell<Option<ApplicationHandle>> = const { RefCell::new(None) };
    static ASSET_APP: RefCell<Option<AsyncApp>> = const { RefCell::new(None) };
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

async fn fetch_asset_bytes(url: &str) -> Result<Vec<u8>, String> {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or_else(|| "浏览器 window 不存在".to_string())?;
    let opts = web_sys::RequestInit::new();
    opts.set_method("GET");
    opts.set_mode(web_sys::RequestMode::SameOrigin);
    let request = web_sys::Request::new_with_str_and_init(url, &opts)
        .map_err(|e| format!("构造资源请求失败: {e:?}"))?;
    let response = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|e| format!("资源请求失败: {e:?}"))?;
    let response: web_sys::Response = response
        .dyn_into()
        .map_err(|_| "资源响应类型异常".to_string())?;
    if !response.ok() {
        return Err(format!("HTTP {}", response.status()));
    }
    let buffer = JsFuture::from(
        response
            .array_buffer()
            .map_err(|e| format!("读取资源响应失败: {e:?}"))?,
    )
    .await
    .map_err(|e| format!("读取资源响应失败: {e:?}"))?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

fn refresh_assets_ui() {
    ASSET_APP.with(|slot| {
        if let Some(app) = slot.borrow().as_ref() {
            app.refresh();
        }
    });
}

/// 异步拉取图标并通知 GPUI 重绘；等待期间返回 `Ok(None)`，避免上游
/// `gpui-kit-assets` 的 wasm 实现因返回 `Err` 在首屏每帧刷错误日志。
#[derive(Clone)]
struct WebAssets {
    base_url: String,
    cache: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    pending: Arc<Mutex<HashSet<String>>>,
    failed: Arc<Mutex<HashSet<String>>>,
}

impl WebAssets {
    fn new(endpoint: impl Into<String>) -> Self {
        Self {
            base_url: endpoint.into().trim_end_matches('/').to_owned(),
            cache: Arc::new(Mutex::new(HashMap::new())),
            pending: Arc::new(Mutex::new(HashSet::new())),
            failed: Arc::new(Mutex::new(HashSet::new())),
        }
    }
}

impl AssetSource for WebAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if !(path.starts_with("icons/") && path.ends_with(".svg")) {
            return Ok(None);
        }
        if let Ok(cache) = self.cache.lock() {
            if let Some(bytes) = cache.get(path) {
                return Ok(Some(Cow::Owned(bytes.clone())));
            }
        }
        if self
            .failed
            .lock()
            .map(|failed| failed.contains(path))
            .unwrap_or(true)
        {
            return Ok(None);
        }
        let should_fetch = self
            .pending
            .lock()
            .map(|mut pending| pending.insert(path.to_owned()))
            .unwrap_or(false);
        if should_fetch {
            let url = format!("{}/assets/{}", self.base_url, path);
            let path = path.to_owned();
            let cache = Arc::clone(&self.cache);
            let pending = Arc::clone(&self.pending);
            let failed = Arc::clone(&self.failed);
            wasm_bindgen_futures::spawn_local(async move {
                match fetch_asset_bytes(&url).await {
                    Ok(bytes) => {
                        if let Ok(mut cache) = cache.lock() {
                            cache.insert(path.clone(), bytes);
                        }
                        refresh_assets_ui();
                    }
                    Err(error) => {
                        log::warn!("Failed to load icon {path}: {error}");
                        if let Ok(mut failed) = failed.lock() {
                            failed.insert(path.clone());
                        }
                    }
                }
                if let Ok(mut pending) = pending.lock() {
                    pending.remove(&path);
                }
            });
        }
        Ok(None)
    }

    fn list(&self, _path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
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

    let app = web_application().with_assets(WebAssets::new(asset_endpoint()));
    let launch = move |cx: &mut App| {
        ASSET_APP.with(|slot| *slot.borrow_mut() = Some(cx.to_async()));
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
