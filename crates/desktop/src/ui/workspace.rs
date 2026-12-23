//! 工作台：按布局树渲染可拖拽分割的多面板工作区。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{
    div, px, AnyElement, Context, Entity, IntoElement, MouseButton, ParentElement as _, Pixels,
    Render, SharedString, Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _, DropdownButton},
    h_flex,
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

pub struct WorkspaceView {
    backend: Arc<Backend>,
    chat_store: Entity<ChatStore>,
    active_stock: Entity<ActiveStockState>,
    layout_model: Entity<LayoutModel>,
    chat_view: Entity<ChatView>,
    panes: HashMap<String, PaneEntry>,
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
        let chat_view = cx.new(|cx| ChatView::new(window, cx, chat_store.clone()));
        let layout_sub = cx.observe(&layout_model, |_, _, cx| cx.notify());
        let stock_sub = cx.observe(&active_stock, |_, _, cx| cx.notify());
        let mut view = Self {
            backend,
            chat_store,
            active_stock,
            layout_model,
            chat_view,
            panes: HashMap::new(),
            _subs: vec![layout_sub, stock_sub],
        };
        view.sync_panes(window, cx);
        view
    }

    pub fn focus_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_view
            .update(cx, |view, cx| view.focus_input(window, cx));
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
                    let backend = backend.clone();
                    let active_stock = active_stock.clone();
                    let view = cx.new(|cx| RolesView::new_trade(window, cx, backend, active_stock));
                    PaneEntry {
                        kind: leaf.kind,
                        entity: PaneEntity::Roles(view),
                        stock: None,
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
                let mut push_items = |mut menu: PopupMenu, market: bool| -> PopupMenu {
                    for kind in PaneKind::SWITCHABLE {
                        if kind.is_market() != market {
                            continue;
                        }
                        let disabled = kind == PaneKind::Chat
                            && chat_taken
                            && current != PaneKind::Chat;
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
                                                model.set_leaf_kind(
                                                    &layout_id,
                                                    &leaf_id,
                                                    kind,
                                                    cx,
                                                );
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

        let mut header = h_flex()
            .w_full()
            .h(px(34.))
            .flex_shrink_0()
            .px(px(8.))
            .gap(px(6.))
            .items_center()
            .border_b_1()
            .border_color(c.hairline)
            .bg(c.elevated)
            .child(
                Icon::new(leaf.kind.icon())
                    .size(px(14.))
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
            } else {
                let has_stock = self.active_stock.read(cx).stock.is_some();
                header = header.child(
                    Button::new(SharedString::from(format!("pane-pin-{leaf_id}")))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Pin)
                        .tooltip("固定当前标的")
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

        let chat_taken = self
            .layout_model
            .read(cx)
            .active_leaves()
            .iter()
            .any(|item| item.id != leaf.id && item.kind == PaneKind::Chat);
        header = header.child(self.kind_switcher(
            &leaf.id,
            &layout.id,
            leaf.kind,
            chat_taken,
            cx,
        ));

        {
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
        v_flex()
            .id(SharedString::from(format!("pane-frame-{}", leaf.id)))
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        self.sync_panes(window, cx);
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
