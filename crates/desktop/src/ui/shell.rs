//! 主窗口外壳：侧栏导航 + 会话列表 + 当前页面。

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Icon, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    sidebar::{
        Sidebar, SidebarCollapsible, SidebarFooter, SidebarGroup, SidebarHeader, SidebarMenu,
        SidebarMenuItem, SidebarToggleButton,
    },
    v_flex,
};
use gpui_kit::*;

use crate::backend::Backend;
use crate::chat_store::ChatStore;
use crate::prefs::UiPrefs;
use crate::state::ActiveStockState;
use crate::theme::palette;
use crate::ui::chat::ChatView;
use crate::ui::market::MarketView;
use crate::ui::roles::RolesView;
use crate::ui::settings::SettingsView;
use crate::ui::stock_detail::StockDetailView;
use crate::ui::watchlist::WatchlistView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMode {
    Chat,
    Market,
    Watchlist,
    Roles,
    Settings,
}

impl AppMode {
    pub fn key(self) -> &'static str {
        match self {
            AppMode::Chat => "chat",
            AppMode::Market => "market",
            AppMode::Watchlist => "watchlist",
            AppMode::Roles => "roles",
            AppMode::Settings => "settings",
        }
    }

    pub fn from_key(value: &str) -> Self {
        match value {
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
    stock_detail: Entity<StockDetailView>,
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
    pub fn new(window: &mut Window, cx: &mut Context<Self>, backend: Arc<Backend>, prefs: UiPrefs) -> Self {
        let chat_store = cx.new(|cx| ChatStore::new(cx, backend.clone()));
        let active_stock = cx.new(|_| ActiveStockState::default());
        let stock_detail = cx.new(|cx| {
            StockDetailView::new(window, cx, backend.clone(), active_stock.clone())
        });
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
            stock_detail,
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
                    self.market_view = Some(cx.new(|cx| {
                        MarketView::new(window, cx, backend, active, detail)
                    }));
                }
            }
            AppMode::Watchlist => {
                if self.watchlist_view.is_none() {
                    let backend = self.backend.clone();
                    let active = self.active_stock.clone();
                    let detail = self.stock_detail.clone();
                    self.watchlist_view = Some(cx.new(|cx| {
                        WatchlistView::new(window, cx, backend, active, detail)
                    }));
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
                    self.settings_view =
                        Some(cx.new(|cx| SettingsView::new(window, cx, backend)));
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

    fn open_thread(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mode = AppMode::Chat;
        self.prefs.mode = AppMode::Chat.key().to_string();
        self.prefs.save();
        self.ensure_mode_view(AppMode::Chat, window, cx);
        match id {
            Some(id) => {
                self.chat_store.update(cx, |store, cx| store.select_session(id, cx));
            }
            None => {
                self.chat_store.update(cx, |store, cx| store.new_thread(cx));
            }
        }
        if let Some(view) = &self.chat_view {
            view.update(cx, |view, cx| view.focus_input(window, cx));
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

        let nav_defs: [(AppMode, &'static str, IconName); 5] = [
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
                        this.child(Input::new(&self.thread_search).small().cleanable(true).w_full())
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
            .child(
                SidebarGroup::new("工作台").child(SidebarMenu::new().children(nav_items)),
            )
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
            AppMode::Chat => self.chat_view.clone().map(IntoElement::into_any_element),
            AppMode::Market => self.market_view.clone().map(IntoElement::into_any_element),
            AppMode::Watchlist => self.watchlist_view.clone().map(IntoElement::into_any_element),
            AppMode::Roles => self.roles_view.clone().map(IntoElement::into_any_element),
            AppMode::Settings => self.settings_view.clone().map(IntoElement::into_any_element),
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

impl Render for AppRoot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        let _ = &self.backend;
        h_flex()
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
            .child(self.render_sidebar(cx))
            .child(self.render_content(cx))
    }
}
