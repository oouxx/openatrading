//! 主窗口外壳：侧栏导航 + 会话列表 + 当前页面。

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::base::component_traits::Collapsible as _;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    sidebar::{
        Sidebar, SidebarCollapsible, SidebarGroup, SidebarItem as _, SidebarMenu, SidebarMenuItem,
        SidebarToggleButton,
    },
    status_bar::StatusBar,
    v_flex, Icon, Sizable as _, StyledExt as _, TitleBar, WindowExt as _,
};
use gpui_kit::*;

use crate::backend::Backend;
use crate::chat_store::ChatStore;
use crate::layout::{canonical_combo, LayoutModel, ShortcutModel};
use crate::prefs::UiPrefs;
use crate::state::ActiveStockState;
use crate::theme::{self, palette};
use crate::ui::chat::ChatView;
use crate::ui::market::MarketView;
use crate::ui::roles::RolesView;
use crate::ui::settings::{OpenWorkspace, SettingsView};
use crate::ui::stock_detail::StockDetailView;
use crate::ui::watchlist::WatchlistView;
use crate::ui::workspace::WorkspaceView;
use crate::update_store::UpdateController;

actions!(
    openatrading,
    [
        OpenSettingsShortcut,
        ToggleEditLayout,
        StopEditingLayout,
        ToggleMaximizePane,
    ]
);

pub fn init_keybindings(cx: &mut App) {
    let mac = cx.platform_info().is_mac();
    if mac {
        cx.bind_keys([
            KeyBinding::new("cmd-,", OpenSettingsShortcut, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-e", ToggleEditLayout, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-s", StopEditingLayout, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-enter", ToggleMaximizePane, Some("AppRoot && !Input")),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-,", OpenSettingsShortcut, Some("AppRoot && !Input")),
            KeyBinding::new("ctrl-e", ToggleEditLayout, Some("AppRoot && !Input")),
            KeyBinding::new("ctrl-s", StopEditingLayout, Some("AppRoot && !Input")),
            KeyBinding::new("ctrl-enter", ToggleMaximizePane, Some("AppRoot && !Input")),
        ]);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMode {
    Workspace,
    Chat,
    Market,
    Watchlist,
    Roles,
    Settings,
}

impl AppMode {
    pub fn key(self) -> &'static str {
        match self {
            AppMode::Workspace => "workspace",
            AppMode::Chat => "chat",
            AppMode::Market => "market",
            AppMode::Watchlist => "watchlist",
            AppMode::Roles => "roles",
            AppMode::Settings => "settings",
        }
    }

    pub fn from_key(value: &str) -> Self {
        match value {
            "workspace" => AppMode::Workspace,
            "market" => AppMode::Market,
            "watchlist" => AppMode::Watchlist,
            "roles" => AppMode::Roles,
            "settings" => AppMode::Settings,
            _ => AppMode::Chat,
        }
    }
}

pub struct AppRoot {
    backend: Arc<Backend>,
    chat_store: Entity<ChatStore>,
    active_stock: Entity<ActiveStockState>,
    layout_model: Entity<LayoutModel>,
    shortcuts: Entity<ShortcutModel>,
    stock_detail: Entity<StockDetailView>,
    workspace_view: Option<Entity<WorkspaceView>>,
    chat_view: Option<Entity<ChatView>>,
    market_view: Option<Entity<MarketView>>,
    watchlist_view: Option<Entity<WatchlistView>>,
    roles_view: Option<Entity<RolesView>>,
    settings_view: Option<Entity<SettingsView>>,
    updates: Entity<UpdateController>,
    mode: AppMode,
    collapsed: bool,
    thread_search: Entity<InputState>,
    search_text: String,
    prefs: UiPrefs,
    _subs: Vec<Subscription>,
}

impl AppRoot {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        prefs: UiPrefs,
        updates: Entity<UpdateController>,
    ) -> Self {
        let chat_store = cx.new(|cx| ChatStore::new(cx, backend.clone()));
        let active_stock = cx.new(|_| ActiveStockState::default());
        let layout_model = cx.new(|_| LayoutModel::load());
        let shortcuts = cx.new(|_| ShortcutModel::load());
        let weak_shortcut = cx.weak_entity();
        let shortcut_sub = cx.intercept_keystrokes(move |event, window, cx| {
            let mut handled = false;
            let _ = weak_shortcut.update(cx, |root, cx| {
                handled = root.handle_shortcut_keystroke(
                    &event.keystroke,
                    &event.context_stack,
                    window,
                    cx,
                );
            });
            if handled {
                cx.stop_propagation();
            }
        });
        let stock_detail =
            cx.new(|cx| StockDetailView::new(window, cx, backend.clone(), active_stock.clone()));
        let thread_search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索会话…"));
        let search_sub = cx.subscribe_in(
            &thread_search,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.search_text = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let store_sub = cx.observe(&chat_store, |_, _, cx| cx.notify());
        let stock_sub = cx.observe(&active_stock, |_, _, cx| cx.notify());
        let mode = AppMode::from_key(&prefs.mode);
        let mut app = Self {
            backend,
            chat_store,
            active_stock,
            layout_model,
            shortcuts,
            stock_detail,
            workspace_view: None,
            chat_view: None,
            market_view: None,
            watchlist_view: None,
            roles_view: None,
            settings_view: None,
            updates,
            mode,
            collapsed: prefs.collapsed,
            thread_search,
            search_text: String::new(),
            prefs,
            _subs: vec![search_sub, store_sub, shortcut_sub, stock_sub],
        };
        crate::tray::register_window(window.window_handle());
        window.on_window_should_close(cx, move |window, cx| {
            if crate::tray::should_hide_on_close() {
                crate::tray::hide_window(window, cx);
                false
            } else {
                true
            }
        });
        app.ensure_mode_view(mode, window, cx);
        app.start_polling(cx);
        app
    }

    fn poll_visible(&mut self, cx: &mut Context<Self>) {
        match self.mode {
            AppMode::Workspace => {
                if let Some(view) = self.workspace_view.clone() {
                    view.update(cx, |view, cx| view.poll_refresh(cx));
                }
            }
            AppMode::Market => {
                if let Some(view) = self.market_view.clone() {
                    view.update(cx, |view, cx| view.poll_refresh(cx));
                }
            }
            AppMode::Roles => {
                if let Some(view) = self.roles_view.clone() {
                    view.update(cx, |view, cx| view.poll_refresh(cx));
                }
            }
            _ => {}
        }
    }

    fn start_polling(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(5))
                .await;
            let alive = this.update(cx, |root, cx| root.poll_visible(cx)).is_ok();
            if !alive {
                break;
            }
        })
        .detach();
    }

    fn ensure_mode_view(&mut self, mode: AppMode, window: &mut Window, cx: &mut Context<Self>) {
        match mode {
            AppMode::Workspace => {
                if self.workspace_view.is_none() {
                    let backend = self.backend.clone();
                    let store = self.chat_store.clone();
                    let active = self.active_stock.clone();
                    let layout = self.layout_model.clone();
                    self.workspace_view =
                        Some(cx.new(|cx| {
                            WorkspaceView::new(window, cx, backend, store, active, layout)
                        }));
                }
            }
            AppMode::Chat => {
                if self.chat_view.is_none() {
                    let store = self.chat_store.clone();
                    self.chat_view = Some(cx.new(|cx| ChatView::new(window, cx, store)));
                }
            }
            AppMode::Market => {
                if self.market_view.is_none() {
                    let backend = self.backend.clone();
                    let active = self.active_stock.clone();
                    let detail = self.stock_detail.clone();
                    self.market_view =
                        Some(cx.new(|cx| MarketView::new(window, cx, backend, active, detail)));
                }
            }
            AppMode::Watchlist => {
                if self.watchlist_view.is_none() {
                    let backend = self.backend.clone();
                    let active = self.active_stock.clone();
                    let detail = self.stock_detail.clone();
                    self.watchlist_view =
                        Some(cx.new(|cx| WatchlistView::new(window, cx, backend, active, detail)));
                }
            }
            AppMode::Roles => {
                if self.roles_view.is_none() {
                    let backend = self.backend.clone();
                    let active = self.active_stock.clone();
                    self.roles_view =
                        Some(cx.new(|cx| RolesView::new(window, cx, backend, active)));
                }
            }
            AppMode::Settings => {
                if self.settings_view.is_none() {
                    let backend = self.backend.clone();
                    let layout = self.layout_model.clone();
                    let shortcuts = self.shortcuts.clone();
                    let updates = self.updates.clone();
                    let view = cx.new(|cx| {
                        SettingsView::new(window, cx, backend, layout, shortcuts, updates)
                    });
                    let sub =
                        cx.subscribe_in(&view, window, |this, _, _: &OpenWorkspace, window, cx| {
                            this.set_mode(AppMode::Workspace, window, cx);
                        });
                    self._subs.push(sub);
                    self.settings_view = Some(view);
                }
            }
        }
    }

    fn set_mode(&mut self, mode: AppMode, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = mode;
        self.prefs.mode = mode.key().to_string();
        self.prefs.save();
        self.ensure_mode_view(mode, window, cx);
        self.poll_visible(cx);
        cx.notify();
    }

    fn open_thread(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != AppMode::Workspace {
            self.mode = AppMode::Chat;
            self.prefs.mode = AppMode::Chat.key().to_string();
            self.prefs.save();
            self.ensure_mode_view(AppMode::Chat, window, cx);
        }
        match id {
            Some(id) => {
                self.chat_store
                    .update(cx, |store, cx| store.select_session(id, cx));
            }
            None => {
                self.chat_store.update(cx, |store, cx| store.new_thread(cx));
            }
        }
        if let Some(view) = &self.chat_view {
            view.update(cx, |view, cx| view.focus_input(window, cx));
        }
        if let Some(view) = &self.workspace_view {
            view.update(cx, |view, cx| view.focus_chat(window, cx));
        }
        cx.notify();
    }

    fn render_sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let weak = cx.weak_entity();
        let collapsed = self.collapsed;

        let (sessions, active_id, sessions_error, loading) = {
            let store = self.chat_store.read(cx);
            (
                store.sessions.clone(),
                store.active.clone(),
                store.sessions_error.clone(),
                store.loading_sessions,
            )
        };
        let needle = self.search_text.trim().to_lowercase();
        let filtered: Vec<_> = sessions
            .into_iter()
            .filter(|s| {
                if needle.is_empty() {
                    return true;
                }
                let title = s.title().to_lowercase();
                title.contains(&needle) || s.id.to_lowercase().contains(&needle)
            })
            .collect();

        let nav_defs: [(AppMode, &'static str, IconName); 5] = [
            (AppMode::Workspace, "工作台", IconName::LayoutGrid),
            (AppMode::Chat, "对话", IconName::MessageSquare),
            (AppMode::Market, "行情", IconName::ChartCandlestick),
            (AppMode::Watchlist, "自选", IconName::Star),
            (AppMode::Roles, "模拟盘", IconName::Wallet),
        ];
        let nav_weak = weak.clone();
        let nav_items: Vec<SidebarMenuItem> = nav_defs
            .into_iter()
            .map(|(mode, label, icon)| {
                let weak_click = nav_weak.clone();
                SidebarMenuItem::new(label)
                    .id(SharedString::from(format!("nav-{}", mode.key())))
                    .icon(icon)
                    .active(self.mode == mode)
                    .on_click(move |_, window, cx| {
                        if let Some(root) = weak_click.upgrade() {
                            root.update(cx, |this, cx| this.set_mode(mode, window, cx));
                        }
                    })
            })
            .collect();

        let thread_weak = weak.clone();
        let mut thread_items: Vec<SidebarMenuItem> = Vec::new();
        if loading && filtered.is_empty() {
            thread_items.push(
                SidebarMenuItem::new("加载中…")
                    .id("threads-loading")
                    .disable(true),
            );
        } else if sessions_error.is_some() && filtered.is_empty() {
            thread_items.push(
                SidebarMenuItem::new("会话列表加载失败")
                    .id("threads-error")
                    .disable(true),
            );
            let retry_weak = thread_weak.clone();
            thread_items.push(
                SidebarMenuItem::new("重试加载会话")
                    .id("threads-retry")
                    .icon(IconName::RefreshCw)
                    .on_click(move |_, _, cx| {
                        if let Some(root) = retry_weak.upgrade() {
                            root.update(cx, |this, cx| {
                                this.chat_store.update(cx, |store, cx| {
                                    store.reload_sessions(cx);
                                });
                            });
                        }
                    }),
            );
        } else if filtered.is_empty() {
            let label = if needle.is_empty() {
                "还没有会话"
            } else {
                "没有匹配的会话"
            };
            thread_items.push(
                SidebarMenuItem::new(label)
                    .id("threads-empty")
                    .disable(true),
            );
        } else {
            for session in filtered {
                let active = active_id.as_deref() == Some(session.id.as_str());
                let id = session.id.clone();
                let weak_click = thread_weak.clone();
                let mut item = SidebarMenuItem::new(session.title())
                    .id(SharedString::from(format!("thread-{}", session.id)))
                    .active(active)
                    .on_click(move |_, window, cx| {
                        if let Some(root) = weak_click.upgrade() {
                            root.update(cx, |this, cx| {
                                this.open_thread(Some(id.clone()), window, cx);
                            });
                        }
                    });
                if !collapsed {
                    let weak_del = thread_weak.clone();
                    let del_id = session.id.clone();
                    let del_title = session.title();
                    item = item.suffix(move |_, _| {
                        let weak_del = weak_del.clone();
                        let del_id = del_id.clone();
                        let del_title = del_title.clone();
                        Button::new(SharedString::from(format!("del-{}", del_id)))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Trash)
                            .tooltip("删除会话")
                            .on_click(move |_, window, cx| {
                                let weak_ok = weak_del.clone();
                                let del_id_ok = del_id.clone();
                                let title = del_title.clone();
                                window.open_alert_dialog(cx, move |alert, _, _| {
                                    let weak_ok = weak_ok.clone();
                                    let del_id_ok = del_id_ok.clone();
                                    alert
                                        .title("删除会话？")
                                        .description(SharedString::from(format!(
                                            "将删除会话「{title}」及其全部消息，操作不可恢复。"
                                        )))
                                        .ok_text("删除")
                                        .cancel_text("取消")
                                        .show_cancel(true)
                                        .on_ok(move |_, _, cx| {
                                            if let Some(root) = weak_ok.clone().upgrade() {
                                                root.update(cx, |this, cx| {
                                                    this.chat_store.update(cx, |store, cx| {
                                                        store.delete_session(del_id_ok.clone(), cx);
                                                    });
                                                });
                                            }
                                            true
                                        })
                                });
                            })
                    });
                }
                thread_items.push(item);
            }
        }

        let new_weak = weak.clone();
        let new_thread_suffix = move |_window: &mut Window, _cx: &mut App| {
            let weak_new = new_weak.clone();
            Button::new("new-thread")
                .ghost()
                .xsmall()
                .icon(IconName::Plus)
                .tooltip("新建会话")
                .on_click(move |_, window, cx| {
                    if let Some(root) = weak_new.clone().upgrade() {
                        root.update(cx, |this, cx| this.open_thread(None, window, cx));
                    }
                })
        };

        let brand_row = h_flex()
            .w_full()
            .gap(px(8.))
            .items_center()
            .when(!collapsed, |this| {
                this.child(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .child(
                            div()
                                .size(px(24.))
                                .rounded(px(6.))
                                .bg(c.primary)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(IconName::ChartCandlestick)
                                        .size(px(15.))
                                        .text_color(c.primary_fg),
                                ),
                        )
                        .child(div().text_sm().font_semibold().child("OpenATrading")),
                )
            })
            .when(!collapsed, |this| this.child(div().flex_1()))
            .when(collapsed, |this| this.justify_center())
            .child(
                SidebarToggleButton::new()
                    .collapsed(collapsed)
                    .accessibility_label("折叠侧栏")
                    .on_click({
                        let weak_toggle = weak.clone();
                        move |_, _, cx| {
                            if let Some(root) = weak_toggle.clone().upgrade() {
                                root.update(cx, |this, cx| {
                                    this.collapsed = !this.collapsed;
                                    this.prefs.collapsed = this.collapsed;
                                    this.prefs.save();
                                    cx.notify();
                                });
                            }
                        }
                    }),
            );

        let header = v_flex()
            .w_full()
            .gap(px(8.))
            .when(!collapsed, |this| this.px(px(10.)).pt(px(8.)).pb(px(6.)))
            .child(brand_row)
            .when(!collapsed, |this| {
                this.child(
                    Input::new(&self.thread_search)
                        .small()
                        .cleanable(true)
                        .w_full(),
                )
            });

        let settings_weak = weak.clone();
        let settings_menu = SidebarMenu::new()
            .collapsed(collapsed)
            .w_full()
            .child(
                SidebarMenuItem::new("设置")
                    .id("nav-settings")
                    .icon(IconName::Settings)
                    .active(self.mode == AppMode::Settings)
                    .on_click(move |_, window, cx| {
                        if let Some(root) = settings_weak.upgrade() {
                            root.update(cx, |this, cx| {
                                this.set_mode(AppMode::Settings, window, cx)
                            });
                        }
                    }),
            )
            .render("sidebar-settings-menu", window, cx)
            .into_any_element();

        let footer = v_flex().w_full().child(settings_menu);

        Sidebar::new("app-sidebar")
            .collapsible(SidebarCollapsible::Icon)
            .collapsed(collapsed)
            .w(px(252.))
            .header(header)
            .child(SidebarGroup::new("工作台").child(SidebarMenu::new().children(nav_items)))
            .when(!collapsed, |this| {
                this.child(
                    SidebarGroup::new("会话")
                        .suffix(new_thread_suffix)
                        .child(SidebarMenu::new().children(thread_items)),
                )
            })
            .footer(footer)
            .into_any_element()
    }

    fn render_content(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let view: Option<AnyElement> = match self.mode {
            AppMode::Workspace => self
                .workspace_view
                .clone()
                .map(IntoElement::into_any_element),
            AppMode::Chat => self.chat_view.clone().map(IntoElement::into_any_element),
            AppMode::Market => self.market_view.clone().map(IntoElement::into_any_element),
            AppMode::Watchlist => self
                .watchlist_view
                .clone()
                .map(IntoElement::into_any_element),
            AppMode::Roles => self.roles_view.clone().map(IntoElement::into_any_element),
            AppMode::Settings => self
                .settings_view
                .clone()
                .map(IntoElement::into_any_element),
        };
        let view = view.unwrap_or_else(|| {
            let _ = c;
            div().size_full().into_any_element()
        });
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(c.bg)
            .child(view)
            .into_any_element()
    }
}

impl AppRoot {
    fn handle_shortcut_keystroke(
        &mut self,
        keystroke: &gpui::Keystroke,
        context_stack: &[gpui::KeyContext],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mac = cx.platform_info().is_mac();
        if self.shortcuts.read(cx).recording.is_some() {
            let layouts: Vec<(String, String)> = self
                .layout_model
                .read(cx)
                .layouts
                .iter()
                .map(|layout| (layout.id.clone(), layout.name.clone()))
                .collect();
            self.shortcuts.update(cx, |model, cx| {
                model.handle_recording_key(keystroke, &layouts, mac, cx);
            });
            return true;
        }
        let has_context = |name: &str| {
            context_stack.iter().any(|context| {
                context
                    .primary()
                    .is_some_and(|entry| entry.key.as_ref() == name)
            })
        };
        let primary = if mac {
            keystroke.modifiers.platform
        } else {
            keystroke.modifiers.control
        };
        if primary
            && keystroke.key.eq_ignore_ascii_case("s")
            && !keystroke.modifiers.alt
            && self.mode == AppMode::Settings
        {
            if let Some(settings) = self.settings_view.clone() {
                let mut handled = false;
                settings.update(cx, |view, cx| {
                    handled = view.try_save_skill_shortcut(cx);
                });
                if handled {
                    return true;
                }
            }
        }
        if has_context("Input") {
            return false;
        }
        if keystroke.key.eq_ignore_ascii_case("escape")
            && !keystroke.modifiers.modified()
            && has_context("AppRoot")
            && !["Menu", "Popup", "Dialog", "Sheet"]
                .iter()
                .any(|name| has_context(name))
        {
            let handled_subpage = match self.mode {
                AppMode::Market => self.market_view.clone().is_some_and(|view| {
                    let mut handled = false;
                    view.update(cx, |view, cx| {
                        handled = view.escape_back(cx);
                    });
                    handled
                }),
                AppMode::Workspace => self.workspace_view.clone().is_some_and(|view| {
                    let mut handled = false;
                    view.update(cx, |view, cx| {
                        handled = view.escape_back(cx);
                    });
                    handled
                }),
                _ => false,
            };
            if handled_subpage {
                return true;
            }
            if self.layout_model.read(cx).maximized_pane.is_some() {
                self.layout_model
                    .update(cx, |model, cx| model.toggle_maximized(None, cx));
                return true;
            }
            if self.layout_model.read(cx).editing_id.is_some() {
                self.layout_model
                    .update(cx, |model, cx| model.stop_editing(cx));
                return true;
            }
        }
        let Some(combo) = canonical_combo(keystroke) else {
            return false;
        };
        let target = {
            let layouts = &self.layout_model.read(cx).layouts;
            let shortcuts = self.shortcuts.read(cx);
            layouts.iter().enumerate().find_map(|(index, layout)| {
                (shortcuts.combo_for(&layout.id, index, mac).as_deref() == Some(combo.as_str()))
                    .then(|| layout.id.clone())
            })
        };
        let Some(id) = target else {
            return false;
        };
        self.layout_model
            .update(cx, |model, cx| model.set_active(id, cx));
        if self.mode != AppMode::Workspace {
            self.set_mode(AppMode::Workspace, window, cx);
        }
        true
    }

    fn on_open_settings(
        &mut self,
        _: &OpenSettingsShortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode != AppMode::Settings {
            self.set_mode(AppMode::Settings, window, cx);
        }
    }

    fn on_toggle_edit_layout(
        &mut self,
        _: &ToggleEditLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.layout_model.read(cx).editing_id.is_some() {
            return;
        }
        let active_id = self.layout_model.read(cx).active_id.clone();
        self.layout_model
            .update(cx, |model, cx| model.start_editing(&active_id, cx));
        self.set_mode(AppMode::Workspace, window, cx);
    }

    fn on_stop_editing(
        &mut self,
        _: &StopEditingLayout,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.layout_model.read(cx).editing_id.is_some() {
            self.layout_model
                .update(cx, |model, cx| model.stop_editing(cx));
        }
    }

    fn on_toggle_maximize(
        &mut self,
        _: &ToggleMaximizePane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode != AppMode::Workspace {
            return;
        }
        let model = self.layout_model.read(cx);
        if let Some(current) = model.maximized_pane.clone() {
            let target = Some(current);
            self.layout_model
                .update(cx, |model, cx| model.toggle_maximized(target, cx));
            return;
        }
        let target = model
            .active_pane
            .clone()
            .or_else(|| model.active_leaves().first().map(|leaf| leaf.id.clone()));
        if let Some(target) = target {
            self.layout_model
                .update(cx, |model, cx| model.toggle_maximized(Some(target), cx));
        }
        self.set_mode(AppMode::Workspace, window, cx);
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let dark = theme::is_dark(cx);
        TitleBar::new()
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        Icon::new(IconName::ChartCandlestick)
                            .size(px(15.))
                            .text_color(c.primary),
                    )
                    .child(div().text_sm().font_medium().child("OpenATrading")),
            )
            .child(
                h_flex().gap(px(6.)).items_center().child(
                    Button::new("titlebar-theme")
                        .ghost()
                        .xsmall()
                        .icon(if dark { IconName::Sun } else { IconName::Moon })
                        .tooltip(if dark {
                            "切换到浅色主题"
                        } else {
                            "切换到深色主题"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            let dark = theme::is_dark(cx);
                            let next = if dark {
                                gpui_kit::component::ThemeMode::Light
                            } else {
                                gpui_kit::component::ThemeMode::Dark
                            };
                            theme::set_theme(next, cx);
                            this.prefs.theme = if dark { "light" } else { "dark" }.into();
                            this.prefs.save();
                        })),
                ),
            )
            .into_any_element()
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let (active_title, streaming, count) = {
            let store = self.chat_store.read(cx);
            let active_title = store.active.as_ref().map(|id| store.session_title(id));
            (
                active_title,
                store.is_active_streaming(),
                store.sessions.len(),
            )
        };
        let center = match active_title {
            Some(title) => {
                if streaming {
                    format!("{title} · 生成中…")
                } else {
                    title
                }
            }
            None => "新会话".to_string(),
        };
        let layout_name = self.layout_model.read(cx).active_layout().name.clone();
        let stock_label = self.active_stock.read(cx).stock.as_ref().map(|stock| {
            if stock.name.trim().is_empty() {
                stock.code.clone()
            } else {
                format!("{} {}", stock.name, stock.code)
            }
        });
        let mut bar = StatusBar::new().left(
            h_flex()
                .gap(px(6.))
                .items_center()
                .child(Icon::new(IconName::Cpu).size(px(12.)))
                .child(format!("OpenATrading v{}", env!("CARGO_PKG_VERSION"))),
        );
        if let Some(stock) = stock_label {
            bar = bar.left(format!("标的：{stock}"));
        }
        let bar = bar
            .left(format!("布局：{layout_name}"))
            .left(format!("{count} 个会话"))
            .child(center);
        let bar = if self.collapsed {
            bar.right(
                Button::new("status-settings")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Settings)
                    .label("设置")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.set_mode(AppMode::Settings, window, cx);
                    })),
            )
            .right(
                Button::new("status-new-thread")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Plus)
                    .label("新会话")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_thread(None, window, cx);
                    })),
            )
        } else {
            bar
        };
        bar.text_color(c.muted_fg).into_any_element()
    }
}

impl Render for AppRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        let _ = &self.backend;
        v_flex()
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
            .key_context("AppRoot")
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(Self::on_toggle_edit_layout))
            .on_action(cx.listener(Self::on_stop_editing))
            .on_action(cx.listener(Self::on_toggle_maximize))
            .child(self.render_title_bar(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.render_sidebar(window, cx))
                    .child(self.render_content(cx)),
            )
            .child(self.render_status_bar(cx))
    }
}
