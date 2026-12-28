//! 工作台：按布局树渲染可拖拽分割的多面板工作区。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, Entity, IntoElement, MouseButton, ParentElement as _, Pixels,
    Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _, DropdownButton},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{PopupMenu, PopupMenuItem},
    resizable::{h_resizable, resizable_panel, v_resizable},
    v_flex, Disableable as _, Icon, Sizable as _, StyledExt as _,
};
use gpui_kit::*;

use crate::backend::Backend;
use crate::chat_store::ChatStore;
use crate::layout::{
    LayoutModel, LayoutNode, LeafInfo, PaneKind, SplitOrientation, WorkspaceLayout,
};
use crate::state::{ActiveStock, ActiveStockState};
use crate::theme::palette;
use crate::ui::chat::ChatView;
use crate::ui::market::MarketView;
use crate::ui::roles::RolesView;
use crate::ui::stock_detail::{DetailSection, StockDetailView};
use crate::ui::streams::normalize_symbol;
use crate::ui::watchlist::WatchlistView;

#[derive(Clone)]
enum PaneEntity {
    Market(Entity<MarketView>),
    Watchlist(Entity<WatchlistView>),
    Roles(Entity<RolesView>),
    Detail(Entity<StockDetailView>),
}

#[derive(Clone)]
struct PaneEntry {
    kind: PaneKind,
    entity: PaneEntity,
    stock: Option<Entity<ActiveStockState>>,
}

#[derive(Clone)]
struct StockHit {
    code: String,
    name: String,
    symbol: String,
}

pub struct WorkspaceView {
    backend: Arc<Backend>,
    active_stock: Entity<ActiveStockState>,
    layout_model: Entity<LayoutModel>,
    chat_store: Entity<ChatStore>,
    chat_view: Entity<ChatView>,
    panes: HashMap<String, PaneEntry>,
    stock_search_leaf: Option<String>,
    stock_search_input: Entity<InputState>,
    stock_search_results: Vec<StockHit>,
    stock_search_error: Option<String>,
    stock_search_gen: u64,
    /// 鼠标所在的格：只有这一格显示标题条上的次级动作（搜索/刷新/图钉/放大）。
    hovered_pane: Option<String>,
    _subs: Vec<Subscription>,
}

impl WorkspaceView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        chat_store: Entity<ChatStore>,
        active_stock: Entity<ActiveStockState>,
        layout_model: Entity<LayoutModel>,
    ) -> Self {
        let chat_view = cx.new(|cx| ChatView::new_pane(window, cx, chat_store.clone()));
        // 对话格的标题（会话名 / 生成中）现在长在 pane 表头上，会话状态变了要跟着重画。
        let chat_sub = cx.observe(&chat_store, |_, _, cx| cx.notify());
        let layout_sub = cx.observe_in(&layout_model, window, |this, _, window, cx| {
            this.sync_panes(window, cx);
            cx.notify();
        });
        let stock_sub = cx.observe_in(&active_stock, window, |this, _, window, cx| {
            this.sync_panes(window, cx);
            cx.notify();
        });
        let stock_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索代码或名称"));
        let search_sub = cx.subscribe_in(
            &stock_search_input,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = state.read(cx).value().to_string();
                    this.search_stock_for_pane(query, cx);
                }
            },
        );
        let mut view = Self {
            backend,
            active_stock,
            layout_model,
            chat_store,
            chat_view,
            panes: HashMap::new(),
            stock_search_leaf: None,
            stock_search_input,
            stock_search_results: Vec::new(),
            stock_search_error: None,
            stock_search_gen: 0,
            hovered_pane: None,
            _subs: vec![chat_sub, layout_sub, stock_sub, search_sub],
        };
        view.sync_panes(window, cx);
        view
    }

    pub fn focus_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_view
            .update(cx, |view, cx| view.focus_input(window, cx));
    }

    /// 对当前活动格执行 Esc 返回（例如板块/龙虎榜/资金流详情）。
    pub(crate) fn escape_back(&mut self, cx: &mut Context<Self>) -> bool {
        let active = self.layout_model.read(cx).active_pane.clone();
        let Some(leaf_id) = active else {
            return false;
        };
        let entity = self.panes.get(&leaf_id).map(|entry| entry.entity.clone());
        if let Some(PaneEntity::Market(view)) = entity {
            let mut handled = false;
            view.update(cx, |view, cx| {
                handled = view.escape_back(cx);
            });
            return handled;
        }
        false
    }

    /// 工作区可见时的定时刷新：网格里的行情格和模拟盘格按各自节流自动刷新。
    pub(crate) fn poll_refresh(&mut self, cx: &mut Context<Self>) {
        let entities: Vec<PaneEntity> = self
            .panes
            .values()
            .map(|entry| entry.entity.clone())
            .collect();
        for entity in entities {
            match entity {
                PaneEntity::Market(view) => {
                    view.update(cx, |view, cx| view.poll_refresh(cx));
                }
                PaneEntity::Roles(view) => {
                    view.update(cx, |view, cx| view.poll_refresh(cx));
                }
                _ => {}
            }
        }
    }

    fn toggle_stock_search(
        &mut self,
        leaf_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.stock_search_leaf.as_deref() == Some(leaf_id.as_str()) {
            self.stock_search_leaf = None;
            self.stock_search_results.clear();
            self.stock_search_error = None;
        } else {
            self.stock_search_leaf = Some(leaf_id);
            self.stock_search_results.clear();
            self.stock_search_error = None;
            self.stock_search_gen = self.stock_search_gen.wrapping_add(1);
            self.stock_search_input.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn search_stock_for_pane(&mut self, query: String, cx: &mut Context<Self>) {
        self.stock_search_gen = self.stock_search_gen.wrapping_add(1);
        let gen = self.stock_search_gen;
        let q = query.trim().to_string();
        if q.is_empty() {
            self.stock_search_results.clear();
            self.stock_search_error = None;
            cx.notify();
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.search_stocks(q).await;
            let _ = this.update(cx, |view, cx| {
                if view.stock_search_gen != gen {
                    return;
                }
                match res {
                    Ok(value) => {
                        view.stock_search_results = value
                            .as_array()
                            .map(|items| {
                                items
                                    .iter()
                                    .filter_map(|item| {
                                        let code = item.get("code")?.as_str()?.to_string();
                                        let name = item
                                            .get("name")
                                            .and_then(serde_json::Value::as_str)
                                            .unwrap_or("")
                                            .to_string();
                                        let symbol = item
                                            .get("symbol")
                                            .and_then(serde_json::Value::as_str)
                                            .map(str::to_string)
                                            .unwrap_or_else(|| normalize_symbol(&code));
                                        Some(StockHit { code, name, symbol })
                                    })
                                    .take(8)
                                    .collect()
                            })
                            .unwrap_or_default();
                        view.stock_search_error = None;
                    }
                    Err(e) => {
                        view.stock_search_results.clear();
                        view.stock_search_error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn pick_stock_for_pane(
        &mut self,
        leaf_id: String,
        hit: StockHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layout_id = self.layout_model.read(cx).active_id.clone();
        let pinned = self
            .layout_model
            .read(cx)
            .active_leaves()
            .into_iter()
            .find(|leaf| leaf.id == leaf_id)
            .is_some_and(|leaf| leaf.symbol.is_some());
        let symbol = normalize_symbol(&hit.symbol);
        if pinned {
            self.layout_model.update(cx, |model, cx| {
                model.set_leaf_symbol(
                    &layout_id,
                    &leaf_id,
                    Some((symbol.clone(), hit.name.clone())),
                    cx,
                );
            });
        }
        self.active_stock.update(cx, |state, cx| {
            state.set(symbol, hit.name.clone(), cx);
        });
        self.stock_search_leaf = None;
        self.stock_search_results.clear();
        self.stock_search_error = None;
        self.stock_search_input.update(cx, |state, cx| {
            state.set_value("", window, cx);
        });
        cx.notify();
    }

    fn sync_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut leaves = self.layout_model.read(cx).active_leaves();
        if let Some(max_id) = self.layout_model.read(cx).maximized_pane.clone() {
            if let Some(pos) = leaves.iter().position(|leaf| leaf.id == max_id) {
                leaves = vec![leaves[pos].clone()];
            }
        }
        let keep: HashSet<String> = leaves.iter().map(|leaf| leaf.id.clone()).collect();
        self.panes.retain(|id, _| keep.contains(id));
        if self
            .stock_search_leaf
            .as_ref()
            .is_some_and(|id| !keep.contains(id))
        {
            self.stock_search_leaf = None;
            self.stock_search_results.clear();
            self.stock_search_error = None;
        }

        let backend = self.backend.clone();
        let active_stock = self.active_stock.clone();
        for leaf in &leaves {
            if leaf.kind == PaneKind::Chat {
                continue;
            }
            let needs_new = self
                .panes
                .get(&leaf.id)
                .map(|entry| entry.kind != leaf.kind)
                .unwrap_or(true);
            if !needs_new {
                continue;
            }
            let entry = match leaf.kind {
                PaneKind::MarketTabs => {
                    let backend = backend.clone();
                    let active_stock = active_stock.clone();
                    let view =
                        cx.new(|cx| MarketView::new_pane(window, cx, backend, active_stock, 0));
                    PaneEntry {
                        kind: leaf.kind,
                        entity: PaneEntity::Market(view),
                        stock: None,
                    }
                }
                kind if kind.is_market() => {
                    let tab_index = kind.market_tab_index().unwrap_or(0);
                    let backend = backend.clone();
                    let active_stock = active_stock.clone();
                    let view = cx.new(|cx| {
                        MarketView::new_pane(window, cx, backend, active_stock, tab_index)
                    });
                    PaneEntry {
                        kind,
                        entity: PaneEntity::Market(view),
                        stock: None,
                    }
                }
                PaneKind::Watchlist => {
                    let backend = backend.clone();
                    let active_stock = active_stock.clone();
                    let view =
                        cx.new(|cx| WatchlistView::new_pane(window, cx, backend, active_stock));
                    PaneEntry {
                        kind: leaf.kind,
                        entity: PaneEntity::Watchlist(view),
                        stock: None,
                    }
                }
                PaneKind::Roles => {
                    let backend = backend.clone();
                    let active_stock = active_stock.clone();
                    let view = cx.new(|cx| RolesView::new_pane(window, cx, backend, active_stock));
                    PaneEntry {
                        kind: leaf.kind,
                        entity: PaneEntity::Roles(view),
                        stock: None,
                    }
                }
                PaneKind::Trade => {
                    let initial = if let Some(code) = &leaf.symbol {
                        Some(ActiveStock {
                            code: code.clone(),
                            name: leaf.symbol_name.clone().unwrap_or_else(|| code.clone()),
                        })
                    } else {
                        self.active_stock.read(cx).stock.clone()
                    };
                    let pane_stock = cx.new(|_| ActiveStockState { stock: initial });
                    let backend = backend.clone();
                    let pane_stock_for_view = pane_stock.clone();
                    let view =
                        cx.new(|cx| RolesView::new_trade(window, cx, backend, pane_stock_for_view));
                    PaneEntry {
                        kind: leaf.kind,
                        entity: PaneEntity::Roles(view),
                        stock: Some(pane_stock),
                    }
                }
                kind if kind.is_stock_pane() => {
                    let initial = if let Some(code) = &leaf.symbol {
                        Some(ActiveStock {
                            code: code.clone(),
                            name: leaf.symbol_name.clone().unwrap_or_else(|| code.clone()),
                        })
                    } else {
                        self.active_stock.read(cx).stock.clone()
                    };
                    let pane_stock = cx.new(|_| ActiveStockState { stock: initial });
                    let section = match kind {
                        PaneKind::Detail => DetailSection::Overview,
                        PaneKind::Kline => DetailSection::Kline,
                        PaneKind::Orderbook => DetailSection::Orderbook,
                        PaneKind::Metrics => DetailSection::Metrics,
                        PaneKind::Sectors => DetailSection::Sectors,
                        _ => DetailSection::All,
                    };
                    let backend = backend.clone();
                    let pane_stock_for_view = pane_stock.clone();
                    let detail = cx.new(|cx| {
                        StockDetailView::new_with_section(
                            window,
                            cx,
                            backend,
                            pane_stock_for_view,
                            section,
                        )
                    });
                    PaneEntry {
                        kind,
                        entity: PaneEntity::Detail(detail),
                        stock: Some(pane_stock),
                    }
                }
                _ => continue,
            };
            self.panes.insert(leaf.id.clone(), entry);
        }

        let global = self.active_stock.read(cx).stock.clone();
        for leaf in &leaves {
            let Some(entry) = self.panes.get(&leaf.id) else {
                continue;
            };
            let Some(stock_entity) = entry.stock.clone() else {
                continue;
            };
            let target = if let Some(code) = &leaf.symbol {
                Some(ActiveStock {
                    code: code.clone(),
                    name: leaf.symbol_name.clone().unwrap_or_else(|| code.clone()),
                })
            } else {
                global.clone()
            };
            stock_entity.update(cx, |state, cx| {
                if state.stock != target {
                    state.stock = target;
                    cx.notify();
                }
            });
        }
    }

    fn kind_switcher(
        &self,
        leaf_id: &str,
        layout_id: &str,
        current: PaneKind,
        chat_taken: bool,
        cx: &mut Context<Self>,
    ) -> DropdownButton {
        let weak = cx.weak_entity();
        let layout_id = layout_id.to_string();
        let leaf_id = leaf_id.to_string();
        DropdownButton::new(SharedString::from(format!("pane-kind-{leaf_id}")))
            .xsmall()
            .dropdown_menu(move |mut menu, _, _| {
                let push_items = |mut menu: PopupMenu, market: bool| -> PopupMenu {
                    for kind in PaneKind::SWITCHABLE {
                        if kind.is_market() != market {
                            continue;
                        }
                        let disabled =
                            kind == PaneKind::Chat && chat_taken && current != PaneKind::Chat;
                        let weak = weak.clone();
                        let layout_id = layout_id.clone();
                        let leaf_id = leaf_id.clone();
                        menu = menu.item(
                            PopupMenuItem::new(kind.label())
                                .icon(kind.icon())
                                .checked(kind == current)
                                .disabled(disabled)
                                .on_click(move |_, _, cx| {
                                    if let Some(view) = weak.upgrade() {
                                        view.update(cx, |this, cx| {
                                            this.layout_model.update(cx, |model, cx| {
                                                model.set_leaf_kind(&layout_id, &leaf_id, kind, cx);
                                            });
                                        });
                                    }
                                }),
                        );
                    }
                    menu
                };
                menu = menu.item(PopupMenuItem::label("通用"));
                menu = push_items(menu, false);
                menu = menu.separator();
                menu = menu.item(PopupMenuItem::label("行情"));
                menu = push_items(menu, true);
                menu
            })
            .menu_accessibility_label("切换面板内容")
    }

    fn render_pane(
        &self,
        leaf: &LeafInfo,
        layout: &WorkspaceLayout,
        editing: bool,
        maximized: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = palette(cx);
        let mut title = leaf.kind.label().to_string();
        if leaf.kind == PaneKind::Chat {
            let store = self.chat_store.read(cx);
            let name = store
                .active
                .as_ref()
                .map(|id| store.session_title(id))
                .unwrap_or_else(|| "新会话".into());
            title = if store.is_active_streaming() {
                format!("{name} · 生成中…")
            } else {
                name
            };
        }
        if leaf.kind.is_stock_pane() {
            if let Some(entry) = self.panes.get(&leaf.id) {
                if let Some(stock_entity) = &entry.stock {
                    if let Some(stock) = stock_entity.read(cx).stock.as_ref() {
                        title = format!("{} · {}", leaf.kind.label(), stock.name);
                    }
                }
            }
        }
        let layout_id = layout.id.clone();
        let leaf_id = leaf.id.clone();
        let pinned = leaf.symbol.is_some();
        // 标题条只常驻图标 + 名称 + 换内容：其余动作跟随鼠标在哪一格，
        // 和盯盘终端一样把表头压到一行 24px（4 格的网格里 34px 表头光表头就吃掉 136px）。
        let show_actions = editing || self.hovered_pane.as_deref() == Some(leaf.id.as_str());

        let mut header = h_flex()
            .w_full()
            .h(px(24.))
            .flex_shrink_0()
            .px(px(6.))
            .gap(px(4.))
            .items_center()
            .border_b_1()
            .border_color(c.hairline)
            .bg(c.elevated)
            .child(
                Icon::new(leaf.kind.icon())
                    .size(px(12.))
                    .text_color(c.muted_fg),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_medium()
                    .child(title),
            );

        if leaf.kind.is_stock_pane() || leaf.kind == PaneKind::Trade {
            let weak = cx.weak_entity();
            let leaf_id_search = leaf.id.clone();
            let active = self.stock_search_leaf.as_deref() == Some(leaf.id.as_str());
            // 搜索框开着时按钮不能跟着鼠标一起消失，否则没法关。
            if show_actions || active {
                header = header.child(
                    Button::new(SharedString::from(format!("pane-search-{}", leaf.id)))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Search)
                        .tooltip("搜索换股")
                        .accessibility_label("搜索换股")
                        .when(active, |button| button.text_color(c.primary))
                        .on_click(move |_, window, cx| {
                            if let Some(view) = weak.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.toggle_stock_search(leaf_id_search.clone(), window, cx);
                                });
                            }
                        }),
                );
            }
        }

        if leaf.kind.is_market() && show_actions {
            let weak = cx.weak_entity();
            let leaf_id_refresh = leaf.id.clone();
            header = header.child(
                Button::new(SharedString::from(format!("pane-refresh-{}", leaf.id)))
                    .ghost()
                    .xsmall()
                    .icon(IconName::RefreshCw)
                    .tooltip("刷新")
                    .accessibility_label("刷新")
                    .on_click(move |_, _, cx| {
                        if let Some(view) = weak.upgrade() {
                            let leaf_id = leaf_id_refresh.clone();
                            view.update(cx, |this, cx| {
                                let market =
                                    this.panes.get(&leaf_id).and_then(|entry| {
                                        match &entry.entity {
                                            PaneEntity::Market(view) => Some(view.clone()),
                                            _ => None,
                                        }
                                    });
                                if let Some(market) = market {
                                    market.update(cx, |view, cx| view.refresh_active(cx));
                                }
                            });
                        }
                    }),
            );
        }

        if leaf.kind.is_stock_pane() {
            let weak = cx.weak_entity();
            let layout_id_pin = layout_id.clone();
            let leaf_id_pin = leaf_id.clone();
            if pinned {
                header = header.child(
                    Button::new(SharedString::from(format!("pane-follow-{leaf_id}")))
                        .ghost()
                        .xsmall()
                        .icon(IconName::PinOff)
                        .tooltip("恢复跟随当前标的")
                        .accessibility_label("恢复跟随当前标的")
                        .on_click(move |_, _, cx| {
                            if let Some(view) = weak.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.layout_model.update(cx, |model, cx| {
                                        model.set_leaf_symbol(
                                            &layout_id_pin,
                                            &leaf_id_pin,
                                            None,
                                            cx,
                                        );
                                    });
                                });
                            }
                        }),
                );
            } else if show_actions {
                let has_stock = self.active_stock.read(cx).stock.is_some();
                header = header.child(
                    Button::new(SharedString::from(format!("pane-pin-{leaf_id}")))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Pin)
                        .tooltip("固定当前标的")
                        .accessibility_label("固定当前标的")
                        .disabled(!has_stock)
                        .on_click(move |_, _, cx| {
                            if let Some(view) = weak.upgrade() {
                                view.update(cx, |this, cx| {
                                    let stock = this.active_stock.read(cx).stock.clone();
                                    if let Some(stock) = stock {
                                        this.layout_model.update(cx, |model, cx| {
                                            model.set_leaf_symbol(
                                                &layout_id_pin,
                                                &leaf_id_pin,
                                                Some((stock.code, stock.name)),
                                                cx,
                                            );
                                        });
                                    }
                                });
                            }
                        }),
                );
            }
        }

        if show_actions || maximized {
            let weak = cx.weak_entity();
            let leaf_id_max = leaf.id.clone();
            header = header.child(
                Button::new(SharedString::from(format!("pane-max-{}", leaf.id)))
                    .ghost()
                    .xsmall()
                    .icon(if maximized {
                        IconName::Minimize2
                    } else {
                        IconName::Maximize2
                    })
                    .tooltip(if maximized {
                        "还原面板"
                    } else {
                        "放大面板"
                    })
                    .accessibility_label(if maximized {
                        "还原面板"
                    } else {
                        "放大面板"
                    })
                    .on_click(move |_, _, cx| {
                        if let Some(view) = weak.upgrade() {
                            view.update(cx, |this, cx| {
                                this.layout_model.update(cx, |model, cx| {
                                    model.toggle_maximized(
                                        if maximized {
                                            None
                                        } else {
                                            Some(leaf_id_max.clone())
                                        },
                                        cx,
                                    );
                                });
                            });
                        }
                    }),
            );
        }

        if editing {
            let weak = cx.weak_entity();
            let layout_id_split = layout_id.clone();
            let leaf_id_split = leaf_id.clone();
            let weak_v = weak.clone();
            let layout_id_split_v = layout_id.clone();
            let leaf_id_split_v = leaf_id.clone();
            let weak_remove = weak.clone();
            let layout_id_remove = layout_id.clone();
            let leaf_id_remove = leaf_id.clone();
            let can_remove = layout.root.count_leaves() > 1;
            header = header
                .child(
                    Button::new(SharedString::from(format!("pane-split-h-{leaf_id}")))
                        .ghost()
                        .xsmall()
                        .icon(IconName::SquareSplitHorizontal)
                        .tooltip("左右拆分")
                        .accessibility_label("左右拆分")
                        .on_click(move |_, _, cx| {
                            if let Some(view) = weak.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.layout_model.update(cx, |model, cx| {
                                        model.split_leaf(
                                            &layout_id_split,
                                            &leaf_id_split,
                                            SplitOrientation::Horizontal,
                                            cx,
                                        );
                                    });
                                });
                            }
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!("pane-split-v-{leaf_id}")))
                        .ghost()
                        .xsmall()
                        .icon(IconName::SquareSplitVertical)
                        .tooltip("上下拆分")
                        .accessibility_label("上下拆分")
                        .on_click(move |_, _, cx| {
                            if let Some(view) = weak_v.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.layout_model.update(cx, |model, cx| {
                                        model.split_leaf(
                                            &layout_id_split_v,
                                            &leaf_id_split_v,
                                            SplitOrientation::Vertical,
                                            cx,
                                        );
                                    });
                                });
                            }
                        }),
                )
                .child(
                    Button::new(SharedString::from(format!("pane-remove-{leaf_id}")))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Trash)
                        .tooltip("删除面板")
                        .accessibility_label("删除面板")
                        .disabled(!can_remove)
                        .on_click(move |_, _, cx| {
                            if let Some(view) = weak_remove.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.layout_model.update(cx, |model, cx| {
                                        model.remove_leaf(&layout_id_remove, &leaf_id_remove, cx);
                                    });
                                });
                            }
                        }),
                );
        }

        // 换内容是常驻入口，永远在最右：鼠标进出时它不会跟着浮动。
        let chat_taken = self
            .layout_model
            .read(cx)
            .active_leaves()
            .iter()
            .any(|item| item.id != leaf.id && item.kind == PaneKind::Chat);
        header = header.child(self.kind_switcher(&leaf.id, &layout.id, leaf.kind, chat_taken, cx));

        let search_bar = if self.stock_search_leaf.as_deref() == Some(leaf.id.as_str()) {
            let hits = self.stock_search_results.clone();
            let error = self.stock_search_error.clone();
            let weak = cx.weak_entity();
            let leaf_for_pick = leaf.id.clone();
            let rows: Vec<AnyElement> = hits
                .into_iter()
                .take(6)
                .enumerate()
                .map(|(idx, hit)| {
                    let weak = weak.clone();
                    let leaf_id = leaf_for_pick.clone();
                    let hit_for_click = hit.clone();
                    h_flex()
                        .id(SharedString::from(format!("pane-search-hit-{idx}")))
                        .role(gpui::Role::Button)
                        .aria_label(format!("选择 {}", hit.name))
                        .w_full()
                        .gap(px(8.))
                        .items_center()
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|style| style.bg(c.hover))
                        .on_click(move |_, window, cx| {
                            if let Some(view) = weak.upgrade() {
                                view.update(cx, |this, cx| {
                                    this.pick_stock_for_pane(
                                        leaf_id.clone(),
                                        hit_for_click.clone(),
                                        window,
                                        cx,
                                    );
                                });
                            }
                        })
                        .child(
                            div()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child(hit.code.clone()),
                        )
                        .child(div().text_sm().child(hit.name.clone()))
                        .test_support()
                        .into_any_element()
                })
                .collect();
            Some(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .px(px(8.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(c.border)
                    .bg(c.elevated)
                    .child(Input::new(&self.stock_search_input).small().cleanable(true))
                    .when_some(error, |this, err| {
                        this.child(div().text_xs().text_color(c.danger).child(err))
                    })
                    .when(!rows.is_empty(), |this| {
                        this.child(v_flex().w_full().gap(px(2.)).children(rows))
                    })
                    .into_any_element(),
            )
        } else {
            None
        };

        let body: AnyElement = match leaf.kind {
            PaneKind::Chat => self.chat_view.clone().into_any_element(),
            _ => match self.panes.get(&leaf.id).map(|entry| entry.entity.clone()) {
                Some(PaneEntity::Market(view)) => view.into_any_element(),
                Some(PaneEntity::Watchlist(view)) => view.into_any_element(),
                Some(PaneEntity::Roles(view)) => view.into_any_element(),
                Some(PaneEntity::Detail(view)) => view.into_any_element(),
                None => v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("面板准备中…")
                    .into_any_element(),
            },
        };

        let weak_frame = cx.weak_entity();
        let leaf_id_frame = leaf.id.clone();
        let leaf_id_hover = leaf.id.clone();
        v_flex()
            .id(SharedString::from(format!("pane-frame-{}", leaf.id)))
            .on_hover(cx.listener(move |this, hovered: &bool, _window, cx| {
                let next = if *hovered {
                    Some(leaf_id_hover.clone())
                } else if this.hovered_pane.as_deref() == Some(leaf_id_hover.as_str()) {
                    None
                } else {
                    return;
                };
                if this.hovered_pane != next {
                    this.hovered_pane = next;
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                if let Some(view) = weak_frame.upgrade() {
                    let leaf_id = leaf_id_frame.clone();
                    view.update(cx, |this, cx| {
                        this.layout_model.update(cx, |model, cx| {
                            model.set_active_pane(Some(leaf_id), cx);
                        });
                    });
                }
            })
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(c.bg)
            .text_color(c.fg)
            .child(header)
            .when_some(search_bar, |this, bar| this.child(bar))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(body),
            )
            .into_any_element()
    }

    fn render_node(
        &self,
        node: &LayoutNode,
        layout: &WorkspaceLayout,
        leaves: &HashMap<String, LeafInfo>,
        editing: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            LayoutNode::Pane { id, .. } => {
                let Some(leaf) = leaves.get(id) else {
                    return div().into_any_element();
                };
                self.render_pane(leaf, layout, editing, false, cx)
            }
            LayoutNode::Split {
                id,
                orientation,
                children,
            } => {
                let group_id = format!("{}:{id}", layout.storage_id);
                let saved = self.layout_model.read(cx).group_sizes(&group_id);
                let weights: Vec<f32> = children
                    .iter()
                    .map(|child| match child {
                        LayoutNode::Pane { id, .. } => leaves
                            .get(id)
                            .map(|leaf| leaf.kind.default_weight())
                            .unwrap_or(320.),
                        LayoutNode::Split { .. } => 260. * child.count_leaves() as f32,
                    })
                    .collect();
                let total: f32 = weights.iter().sum::<f32>().max(1.);
                let target = if *orientation == SplitOrientation::Horizontal {
                    1200.
                } else {
                    800.
                };
                let defaults: Vec<f32> = weights
                    .iter()
                    .map(|weight| (weight / total * target).max(180.))
                    .collect();

                let weak = cx.weak_entity();
                let key = group_id.clone();
                let mut group = match orientation {
                    SplitOrientation::Horizontal => h_resizable(SharedString::from(group_id)),
                    SplitOrientation::Vertical => v_resizable(SharedString::from(group_id)),
                };
                group = group.on_resize(move |state, _window, cx| {
                    let sizes: Vec<f32> = state
                        .read(cx)
                        .sizes()
                        .iter()
                        .map(|pixels| pixels.as_f32())
                        .collect();
                    let persist = !state.read(cx).is_resizing();
                    if let Some(view) = weak.upgrade() {
                        let key = key.clone();
                        let sizes = sizes.clone();
                        view.update(cx, |this, cx| {
                            this.layout_model.update(cx, |model, cx| {
                                model.set_group_sizes(key, sizes, persist, cx);
                            });
                        });
                    }
                });
                for (ix, child) in children.iter().enumerate() {
                    let size = saved
                        .as_ref()
                        .and_then(|values| values.get(ix).copied())
                        .map(px)
                        .unwrap_or_else(|| px(defaults.get(ix).copied().unwrap_or(320.)));
                    let child_el = self.render_node(child, layout, leaves, editing, cx);
                    group = group.child(
                        resizable_panel()
                            .size(size)
                            .size_range(px(140.)..Pixels::MAX)
                            .child(child_el),
                    );
                }
                group.into_any_element()
            }
        }
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        let layout = self.layout_model.read(cx).active_layout().clone();
        let editing_id = self.layout_model.read(cx).editing_id.clone();
        let maximized = self.layout_model.read(cx).maximized_pane.clone();
        let editing = editing_id.as_deref() == Some(layout.id.as_str());
        let leaves: HashMap<String, LeafInfo> = self
            .layout_model
            .read(cx)
            .active_leaves()
            .into_iter()
            .map(|leaf| (leaf.id.clone(), leaf))
            .collect();

        let mut root = v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .bg(c.bg)
            .text_color(c.fg);
        if editing {
            root = root.child(
                h_flex()
                    .w_full()
                    .px(px(12.))
                    .py(px(6.))
                    .gap(px(8.))
                    .items_center()
                    .border_b_1()
                    .border_color(c.border)
                    .bg(c.elevated)
                    .child(
                        Icon::new(IconName::Pencil)
                            .size(px(14.))
                            .text_color(c.primary),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .child(format!("正在编辑布局：{}", layout.name)),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("workspace-stop-edit")
                            .small()
                            .primary()
                            .label("完成")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.layout_model
                                    .update(cx, |model, cx| model.stop_editing(cx));
                            })),
                    ),
            );
        }

        let content: AnyElement = if let Some(pane_id) = maximized {
            if let Some(leaf) = leaves.get(&pane_id) {
                self.render_pane(leaf, &layout, editing, true, cx)
            } else {
                self.render_node(&layout.root, &layout, &leaves, editing, cx)
            }
        } else {
            self.render_node(&layout.root, &layout, &leaves, editing, cx)
        };
        root.child(
            v_flex()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .child(content),
        )
    }
}
