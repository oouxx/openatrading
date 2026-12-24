//! 系统托盘与后台常驻：关闭主窗口时隐藏到托盘，托盘/ Dock 唤回，退出时释放。
//!
//! 托盘图标、菜单与点击事件使用 `tray-icon`（与 Tauri 相同的底层实现）。

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::*;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{
    Icon as TrayIconImage, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
};

static TRAY_AVAILABLE: AtomicBool = AtomicBool::new(false);
static QUITTING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static MAIN_WINDOW: RefCell<Option<AnyWindowHandle>> = const { RefCell::new(None) };
}

pub fn register_window(handle: AnyWindowHandle) {
    MAIN_WINDOW.with(|slot| *slot.borrow_mut() = Some(handle));
}

pub fn is_quitting() -> bool {
    QUITTING.load(Ordering::Acquire)
}

pub fn mark_quitting() {
    QUITTING.store(true, Ordering::Release);
}

/// 关闭窗口时是否隐藏到托盘：需托盘可用、非主动退出，且配置开启。
pub fn should_hide_on_close() -> bool {
    if !TRAY_AVAILABLE.load(Ordering::Acquire) || QUITTING.load(Ordering::Acquire) {
        return false;
    }
    openatrading_cli::cli::config::AppConfig::load()
        .ok()
        .and_then(|config| config.desktop)
        .map(|desktop| desktop.close_to_tray)
        .unwrap_or(true)
}

pub fn hide_window(window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "macos")]
    if let Some(native) = native_window(window) {
        native.orderOut(None);
        return;
    }
    let _ = window;
    cx.hide();
}

pub fn show_main_window(cx: &mut App) {
    #[cfg(target_os = "macos")]
    if let Some(mtm) = objc2::MainThreadMarker::new() {
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        app.unhide(None);
    }
    cx.activate(true);
    let handle = MAIN_WINDOW.with(|slot| *slot.borrow());
    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, _| {
            #[cfg(target_os = "macos")]
            if let Some(native) = native_window(window) {
                native.deminiaturize(None);
            }
            window.activate_window();
            window.refresh();
        });
    }
}

pub fn quit_app(cx: &App) {
    mark_quitting();
    cx.quit();
}

pub fn restart_app(cx: &mut App) {
    mark_quitting();
    cx.restart();
}

pub fn init(cx: &mut App) {
    if TRAY_AVAILABLE.load(Ordering::Acquire) {
        return;
    }
    let icon = match decode_tray_icon() {
        Ok(icon) => icon,
        Err(error) => {
            eprintln!("[desktop] 托盘图标加载失败，关闭窗口将退出应用：{error}");
            return;
        }
    };
    let show_item = MenuItem::with_id("show", "显示主窗口", true, None);
    let restart_item = MenuItem::with_id("restart", "重启应用", true, None);
    let separator = PredefinedMenuItem::separator();
    let quit_item = MenuItem::with_id("quit", "退出", true, None);
    let menu = Menu::new();
    if let Err(error) = menu
        .append(&show_item)
        .and_then(|_| menu.append(&restart_item))
        .and_then(|_| menu.append(&separator))
        .and_then(|_| menu.append(&quit_item))
    {
        eprintln!("[desktop] 托盘菜单创建失败，关闭窗口将退出应用：{error}");
        return;
    }
    let tray = match TrayIconBuilder::new()
        .with_id("main-tray")
        .with_menu(Box::new(menu))
        .with_icon(icon)
        .with_tooltip("OpenATrading")
        .with_menu_on_left_click(false)
        .build()
    {
        Ok(tray) => tray,
        Err(error) => {
            eprintln!("[desktop] 托盘初始化失败，关闭窗口将退出应用：{error}");
            return;
        }
    };
    TRAY_AVAILABLE.store(true, Ordering::Release);

    cx.spawn(async move |cx| {
        // 持有 TrayIcon，避免托盘图标被释放。
        let _tray = tray;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let mut show = false;
            let mut restart = false;
            let mut quit = false;
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                match event.id.as_ref() {
                    "show" => show = true,
                    "restart" => restart = true,
                    "quit" => quit = true,
                    _ => {}
                }
            }
            while let Ok(event) = TrayIconEvent::receiver().try_recv() {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    show = true;
                }
            }
            if show || restart || quit {
                cx.update(|cx| {
                    if quit {
                        quit_app(cx);
                    } else if restart {
                        restart_app(cx);
                    } else {
                        show_main_window(cx);
                    }
                });
                if quit || restart {
                    break;
                }
            }
        }
    })
    .detach();
}

fn decode_tray_icon() -> Result<TrayIconImage, String> {
    const ICON_PNG: &[u8] = include_bytes!("../../../src-tauri/icons/64x64.png");
    let decoder = png::Decoder::new(std::io::Cursor::new(ICON_PNG));
    let mut reader = decoder
        .read_info()
        .map_err(|error| format!("解析 PNG 失败：{error}"))?;
    let mut buffer = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| "图标尺寸无效".to_string())?
    ];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| format!("解码 PNG 失败：{error}"))?;
    let bytes = &buffer[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(bytes.len() / 3 * 4);
            for pixel in bytes.chunks_exact(3) {
                out.extend_from_slice(pixel);
                out.push(255);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(bytes.len() * 2);
            for pixel in bytes.chunks_exact(2) {
                out.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(bytes.len() * 4);
            for &gray in bytes {
                out.extend_from_slice(&[gray, gray, gray, 255]);
            }
            out
        }
        other => return Err(format!("不支持的图标颜色格式：{other:?}")),
    };
    TrayIconImage::from_rgba(rgba, info.width, info.height)
        .map_err(|error| format!("创建托盘图标失败：{error}"))
}

#[cfg(target_os = "macos")]
fn native_window(window: &Window) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    use raw_window_handle::RawWindowHandle;
    let handle = raw_window_handle::HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    let view = unsafe { &*(appkit.ns_view.as_ptr() as *const objc2_app_kit::NSView) };
    view.window()
}
