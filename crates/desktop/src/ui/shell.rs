//! 主窗口外壳：侧栏导航 + 会话列表 + 当前页面。

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    sidebar::{
        Sidebar, SidebarCollapsible, SidebarFooter, SidebarGroup, SidebarHeader, SidebarMenu,
        SidebarMenuItem, SidebarToggleButton,
    },
    status_bar::StatusBar,
    v_flex, Icon, Sizable as _, StyledExt as _, TitleBar,
};
use gpui_kit::*;

use crate::backend::Backend;
use crate::chat_store::ChatStore;
use crate::layout::LayoutModel;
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

actions!(
    openatrading,
    [
        SwitchLayout1,
        SwitchLayout2,
        SwitchLayout3,
        SwitchLayout4,
        SwitchLayout5,
        SwitchLayout6,
        SwitchLayout7,
        SwitchLayout8,
        SwitchLayout9,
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
            KeyBinding::new("cmd-1", SwitchLayout1, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-2", SwitchLayout2, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-3", SwitchLayout3, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-4", SwitchLayout4, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-5", SwitchLayout5, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-6", SwitchLayout6, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-7", SwitchLayout7, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-8", SwitchLayout8, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-9", SwitchLayout9, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-,", OpenSettingsShortcut, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-e", ToggleEditLayout, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-s", StopEditingLayout, Some("AppRoot && !Input")),
            KeyBinding::new("cmd-enter", ToggleMaximizePane, Some("AppRoot && !Input")),
        ]);
    } else {
        cx.bind_keys([
            KeyBinding::new("ctrl-1", SwitchLayout1, Some("AppRoot && !Input")),
            KeyBinding::new("ctrl-2", SwitchLayout2, Some("AppRoot && !Input")),
            KeyBinding::new("ctrl-3", SwitchLayout3, Some("AppRoot && !Input")),
            KeyBinding::new("ctrl-4", SwitchLayout4, Some("AppRoot && !Input")),
            KeyBinding::new("ctrl-5", SwitchLayout5, Some("AppRoot && !Input")),
            KeyBinding::new("ctrl-6", SwitchLayout6, Some("AppRoot && !Input")),
            KeyBinding::new("ctrl-7", SwitchLayout7, Some("AppRoot && !Input")),
            KeyBinding::new("ctrl-8", SwitchLayout8, Some("AppRoot && !Input")),
            KeyBinding::new("ctrl-9", SwitchLayout9, Some("AppRoot && !Input")),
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
    stock_detail: Entity<StockDetailView>,
    workspace_view: Option<Entity<WorkspaceView>>,
    chat_view: Option<Entity<ChatView>>,
    market_view: Option<Entity<MarketView>>,
    watchlist_view: Option<Entity<WatchlistView>>,
    roles_view: Option<Entity<RolesView>>,
    settings_view: Option<Entity<SettingsView>>,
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
    ) -> Self {
        let chat_store = cx.new(|cx| ChatStore::new(cx, backend.clone()));
        let active_stock = cx.new(|_| ActiveStockState::default());
        let layout_model = cx.new(|_| LayoutModel::load());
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
        let mode = AppMode::from_key(&prefs.mode);
        let mut app = Self {
            backend,
            chat_store,
            active_stock,
            layout_model,
            stock_detail,
            workspace_view: None,
            chat_view: None,
            market_view: None,
            watchlist_view: None,
            roles_view: None,
            settings_view: None,
            mode,
            collapsed: false,
            thread_search,
            search_text: String::new(),
            prefs,
            _subs: vec![search_sub, store_sub],
        };
        app.ensure_mode_view(mode, window, cx);
        app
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
                    let view = cx.new(|cx| SettingsView::new(window, cx, backend, layout));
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

    fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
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

        let nav_defs: [(AppMode, &'static str, IconName); 6] = [
            (AppMode::Workspace, "工作台", IconName::LayoutGrid),
            (AppMode::Chat, "对话", IconName::MessageSquare),
            (AppMode::Market, "行情", IconName::ChartCandlestick),
            (AppMode::Watchlist, "自选", IconName::Star),
            (AppMode::Roles, "模拟盘", IconName::Wallet),
            (AppMode::Settings, "设置", IconName::Settings),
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
                    item = item.suffix(move |_, _| {
                        let weak_del = weak_del.clone();
                        let del_id = del_id.clone();
                        Button::new(SharedString::from(format!("del-{}", del_id)))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Trash)
                            .on_click(move |_, _, cx| {
                                if let Some(root) = weak_del.clone().upgrade() {
                                    root.update(cx, |this, cx| {
                                        this.chat_store.update(cx, |store, cx| {
                                            store.delete_session(del_id.clone(), cx);
                                        });
                                    });
                                }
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
                        .child(div().text_sm().font_semibold().child("openatrading")),
                )
            })
            .child(div().flex_1())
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
                                    cx.notify();
                                });
                            }
                        }
                    }),
            );

        let header = SidebarHeader::new()
            .px(px(10.))
            .pt(px(8.))
            .pb(px(6.))
            .child(
                v_flex()
                    .w_full()
                    .gap(px(8.))
                    .when(collapsed, |this| this.items_center())
                    .child(brand_row)
                    .when(!collapsed, |this| {
                        this.child(
                            Input::new(&self.thread_search)
                                .small()
                                .cleanable(true)
                                .w_full(),
                        )
                    }),
            );

        let footer = SidebarFooter::new()
            .px(px(12.))
            .py(px(8.))
            .child(if collapsed {
                Icon::new(IconName::Cpu)
                    .size(px(14.))
                    .text_color(c.muted_fg)
                    .into_any_element()
            } else {
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child(Icon::new(IconName::Cpu).size(px(12.)))
                    .child(format!("OpenATrading v{}", env!("CARGO_PKG_VERSION")))
                    .into_any_element()
            });

        Sidebar::new("app-sidebar")
            .collapsible(SidebarCollapsible::Icon)
            .collapsed(collapsed)
            .w(px(252.))
            .header(header)
            .child(SidebarGroup::new("工作台").child(SidebarMenu::new().children(nav_items)))
            .child(
                SidebarGroup::new("会话")
                    .suffix(new_thread_suffix)
                    .child(SidebarMenu::new().children(thread_items)),
            )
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
    fn switch_layout_index(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let target = self
            .layout_model
            .read(cx)
            .layouts
            .get(index)
            .map(|layout| layout.id.clone());
        let Some(id) = target else { return };
        self.layout_model
            .update(cx, |model, cx| model.set_active(id, cx));
        self.set_mode(AppMode::Workspace, window, cx);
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
            drop(model);
            self.layout_model
                .update(cx, |model, cx| model.toggle_maximized(target, cx));
            return;
        }
        let target = model
            .active_pane
            .clone()
            .or_else(|| model.active_leaves().first().map(|leaf| leaf.id.clone()));
        drop(model);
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
        StatusBar::new()
            .left(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(Icon::new(IconName::Cpu).size(px(12.)))
                    .child(format!("OpenATrading v{}", env!("CARGO_PKG_VERSION"))),
            )
            .left(format!("布局：{layout_name}"))
            .left(format!("{count} 个会话"))
            .child(center)
            .right(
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
            .text_color(c.muted_fg)
            .into_any_element()
    }
}

impl Render for AppRoot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        let _ = &self.backend;
        v_flex()
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
            .key_context("AppRoot")
            .on_action(cx.listener(|this, _: &SwitchLayout1, window, cx| {
                this.switch_layout_index(0, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SwitchLayout2, window, cx| {
                this.switch_layout_index(1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SwitchLayout3, window, cx| {
                this.switch_layout_index(2, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SwitchLayout4, window, cx| {
                this.switch_layout_index(3, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SwitchLayout5, window, cx| {
                this.switch_layout_index(4, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SwitchLayout6, window, cx| {
                this.switch_layout_index(5, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SwitchLayout7, window, cx| {
                this.switch_layout_index(6, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SwitchLayout8, window, cx| {
                this.switch_layout_index(7, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SwitchLayout9, window, cx| {
                this.switch_layout_index(8, window, cx)
            }))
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
                    .child(self.render_sidebar(cx))
                    .child(self.render_content(cx)),
            )
            .child(self.render_status_bar(cx))
    }
}
