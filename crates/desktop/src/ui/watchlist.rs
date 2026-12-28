//! 自选股页：列表 + 实时行情 + 搜索添加；选中股票在右侧打开个股详情。

use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled, Subscription, WeakEntity, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    list::{List, ListDelegate, ListItem, ListState},
    scroll::ScrollableElement as _,
    table::{Table, TableCell, TableHead, TableHeader, TableRow},
    v_flex, IndexPath, Sizable as _, StyledExt as _,
};
use gpui_kit::*;
use serde_json::Value;

use crate::backend::{Backend, StreamMsg, SubscriptionGuard};
use crate::format;
use crate::state::ActiveStockState;
use crate::theme::palette;
use crate::ui::common;
use crate::ui::stock_detail::StockDetailView;
use crate::ui::streams::{normalize_symbol, pick_symbol_payload};

#[derive(Clone, Debug)]
struct WatchItem {
    code: String,
    name: String,
    added_at: String,
}

/// 自选表最后一列的删除按钮宽度：固定，不参与列宽拖动。
const WATCH_DELETE_COL: f32 = 36.;

#[derive(Clone, Debug)]
struct SearchItem {
    code: String,
    name: String,
    symbol: Option<String>,
}

struct SearchDelegate {
    results: Vec<SearchItem>,
    selected: Option<usize>,
    weak: WeakEntity<WatchlistView>,
}

impl ListDelegate for SearchDelegate {
    type Item = ListItem;

    fn items_count(&self, _section: usize, _cx: &App) -> usize {
        self.results.len()
    }

    fn render_item(
        &mut self,
        ix: IndexPath,
        _window: &mut Window,
        _cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        let item = self.results.get(ix.row)?.clone();
        let weak = self.weak.clone();
        let add_item = item.clone();
        Some(
            ListItem::new(SharedString::from(format!(
                "search-{}-{}",
                item.code, ix.row
            )))
            .selected(self.selected == Some(ix.row))
            .accessibility_label(format!("{} {}", item.name, item.code))
            .child(div().text_sm().child(item.name.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(crate::theme::palette(_cx).muted_fg)
                    .child(item.symbol.clone().unwrap_or_else(|| item.code.clone())),
            )
            .suffix(move |_, _| {
                let weak = weak.clone();
                let add_item = add_item.clone();
                Button::new(SharedString::from(format!("add-search-{}", add_item.code)))
                    .primary()
                    .xsmall()
                    .label("添加")
                    .on_click(move |_, window, cx| {
                        if let Some(view) = weak.upgrade() {
                            view.update(cx, |this, cx| {
                                this.add_item(add_item.clone(), window, cx);
                            });
                        }
                    })
                    .into_any_element()
            }),
        )
    }

    fn set_selected_index(
        &mut self,
        ix: Option<IndexPath>,
        _window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        self.selected = ix.map(|ix| ix.row);
        cx.notify();
    }
}

pub struct WatchlistView {
    backend: Arc<Backend>,
    active_stock: Entity<ActiveStockState>,
    detail: Option<Entity<StockDetailView>>,
    embedded: bool,
    items: Vec<WatchItem>,
    loading: bool,
    error: Option<String>,
    action_error: Option<String>,
    quotes: HashMap<String, Value>,
    stream_error: Option<String>,
    guards: Vec<SubscriptionGuard>,
    add_query: Entity<InputState>,
    search_list: Entity<ListState<SearchDelegate>>,
    results: Vec<SearchItem>,
    searching: bool,
    search_gen: u64,
    watch_search: Entity<InputState>,
    watch_search_text: String,
    watch_sort_field: &'static str,
    watch_sort_desc: bool,
    _subs: Vec<Subscription>,
}

impl WatchlistView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
        detail: Entity<StockDetailView>,
    ) -> Self {
        let add_query =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索代码 / 名称添加自选"));
        let watch_search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索自选…"));
        let watch_search_sub = cx.subscribe_in(
            &watch_search,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.watch_search_text = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let input_sub = cx.subscribe_in(
            &add_query,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = state.read(cx).value().to_string();
                    this.search(text, cx);
                }
            },
        );
        let active_sub = cx.observe(&active_stock, |_, _, cx| cx.notify());
        let weak = cx.weak_entity();
        let search_list = cx.new(|cx| {
            ListState::new(
                SearchDelegate {
                    results: Vec::new(),
                    selected: None,
                    weak,
                },
                window,
                cx,
            )
        });
        let mut view = Self {
            backend,
            active_stock,
            detail: Some(detail),
            embedded: false,
            items: Vec::new(),
            loading: true,
            error: None,
            action_error: None,
            quotes: HashMap::new(),
            stream_error: None,
            guards: Vec::new(),
            add_query,
            search_list,
            results: Vec::new(),
            searching: false,
            search_gen: 0,
            watch_search,
            watch_search_text: String::new(),
            watch_sort_field: "added_at",
            watch_sort_desc: true,
            _subs: vec![input_sub, watch_search_sub, active_sub],
        };
        view.load_watchlist(cx);
        view
    }

    pub fn new_pane(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
    ) -> Self {
        let add_query =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索代码 / 名称添加自选"));
        let watch_search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索自选…"));
        let watch_search_sub = cx.subscribe_in(
            &watch_search,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.watch_search_text = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let input_sub = cx.subscribe_in(
            &add_query,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = state.read(cx).value().to_string();
                    this.search(text, cx);
                }
            },
        );
        let active_sub = cx.observe(&active_stock, |_, _, cx| cx.notify());
        let weak = cx.weak_entity();
        let search_list = cx.new(|cx| {
            ListState::new(
                SearchDelegate {
                    results: Vec::new(),
                    selected: None,
                    weak,
                },
                window,
                cx,
            )
        });
        let mut view = Self {
            backend,
            active_stock,
            detail: None,
            embedded: true,
            items: Vec::new(),
            loading: true,
            error: None,
            action_error: None,
            quotes: HashMap::new(),
            stream_error: None,
            guards: Vec::new(),
            add_query,
            search_list,
            results: Vec::new(),
            searching: false,
            search_gen: 0,
            watch_search,
            watch_search_text: String::new(),
            watch_sort_field: "added_at",
            watch_sort_desc: true,
            _subs: vec![input_sub, watch_search_sub, active_sub],
        };
        view.load_watchlist(cx);
        view
    }

    fn load_watchlist(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.watchlist().await;
            let _ = this.update(cx, |view, cx| {
                view.loading = false;
                match res {
                    Ok(value) => {
                        view.items = parse_watchlist(&value);
                        view.error = None;
                        view.resubscribe_quotes(cx);
                    }
                    Err(e) => view.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn resubscribe_quotes(&mut self, cx: &mut Context<Self>) {
        self.guards.clear();
        self.stream_error = None;
        let codes: Vec<String> = self.items.iter().map(|i| i.code.clone()).collect();
        if codes.is_empty() {
            return;
        }
        for chunk in codes.chunks(60) {
            let symbols: Vec<String> = chunk.iter().map(|c| normalize_symbol(c)).collect();
            let (mut rx, guard) = self.backend.subscribe_realtime(symbols.clone());
            self.guards.push(guard);
            let chunk = chunk.to_vec();
            let normalized: Vec<String> = symbols.clone();
            cx.spawn(async move |this, cx| {
                while let Some(msg) = rx.recv().await {
                    let value = match parse_stream(msg) {
                        Ok(Some(value)) => value,
                        Ok(None) => continue,
                        Err(e) => {
                            let _ = this.update(cx, |view, cx| {
                                view.stream_error = Some(e);
                                cx.notify();
                            });
                            continue;
                        }
                    };
                    let mut updates = Vec::new();
                    for (idx, code) in chunk.iter().enumerate() {
                        if let Some(sym) = normalized.get(idx) {
                            if let Some(found) = pick_symbol_payload(&value, sym) {
                                updates.push((code.clone(), found));
                            }
                        }
                    }
                    if updates.is_empty() {
                        continue;
                    }
                    let _ = this.update(cx, |view, cx| {
                        for (code, quote) in updates {
                            view.quotes.insert(code, quote);
                        }
                        view.stream_error = None;
                        cx.notify();
                    });
                }
            })
            .detach();
        }
    }

    fn search(&mut self, query: String, cx: &mut Context<Self>) {
        self.search_gen = self.search_gen.wrapping_add(1);
        let gen = self.search_gen;
        let q = query.trim().to_string();
        if q.is_empty() {
            self.results.clear();
            self.search_list.update(cx, |state, cx| {
                state.delegate_mut().results.clear();
                cx.notify();
            });
            self.searching = false;
            cx.notify();
            return;
        }
        self.searching = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.search_stocks(q).await;
            let _ = this.update(cx, |view, cx| {
                if view.search_gen != gen {
                    return;
                }
                view.searching = false;
                if let Ok(value) = res {
                    let results = value
                        .as_array()
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(|item| {
                                    let code = item.get("code")?.as_str()?.to_string();
                                    let name = item
                                        .get("name")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    let symbol = item
                                        .get("symbol")
                                        .and_then(Value::as_str)
                                        .map(str::to_string);
                                    Some(SearchItem { code, name, symbol })
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    view.results = results.clone();
                    view.search_list.update(cx, |state, cx| {
                        state.delegate_mut().results = results;
                        state.delegate_mut().selected = None;
                        cx.notify();
                    });
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn add_item(&mut self, item: SearchItem, window: &mut Window, cx: &mut Context<Self>) {
        let code = item
            .symbol
            .clone()
            .unwrap_or_else(|| normalize_symbol(&item.code));
        let name = item.name.clone();
        let backend = self.backend.clone();
        self.action_error = None;
        self.results.clear();
        self.search_list.update(cx, |state, cx| {
            state.delegate_mut().results.clear();
            cx.notify();
        });
        self.add_query
            .update(cx, |state, cx| state.set_value("", window, cx));
        cx.spawn(async move |this, cx| {
            let res = backend.add_watchlist(code, name).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(value) => {
                        view.items = parse_watchlist(&value);
                        view.action_error = None;
                        view.resubscribe_quotes(cx);
                    }
                    Err(e) => {
                        view.action_error = Some(if e == "already exists" {
                            "这只股票已经在自选里了".into()
                        } else {
                            format!("添加失败：{e}")
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_item(&mut self, code: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let del_code = code.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.delete_watchlist(del_code).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(value) => {
                        view.items = parse_watchlist(&value);
                        view.quotes.remove(&code);
                        view.action_error = None;
                        view.resubscribe_quotes(cx);
                    }
                    Err(e) => view.action_error = Some(format!("删除失败：{e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_search_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(6.))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.add_query).small().cleanable(true)),
                    )
                    .when(self.searching, |this| {
                        this.child(div().text_xs().text_color(c.muted_fg).child("搜索中…"))
                    })
                    .when_some(self.action_error.clone(), |this, err| {
                        this.child(div().text_xs().text_color(c.danger).child(err))
                    }),
            )
            .when(!self.results.is_empty(), |this| {
                this.child(
                    v_flex()
                        .w_full()
                        .max_w(px(520.))
                        .h(px(260.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(c.border)
                        .bg(c.elevated)
                        .overflow_hidden()
                        .child(List::new(&self.search_list).size_full()),
                )
            })
            .into_any_element()
    }

    fn render_table(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        if self.loading && self.items.is_empty() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(common::loading_state("加载中…", cx))
                .into_any_element();
        }
        if let Some(err) = self.error.clone().filter(|_| self.items.is_empty()) {
            return v_flex()
                .p(px(20.))
                .gap(px(8.))
                .child(
                    div()
                        .text_sm()
                        .text_color(c.danger)
                        .child(format!("自选加载失败：{err}")),
                )
                .child(
                    Button::new("retry-watchlist")
                        .outline()
                        .small()
                        .label("重试")
                        .on_click(cx.listener(|this, _, _, cx| this.load_watchlist(cx))),
                )
                .into_any_element();
        }
        if self.items.is_empty() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(common::empty_block(
                    "自选还没有股票",
                    Some("在上方搜索代码或名称，添加后在这里看实时行情".into()),
                    Some(IconName::Star),
                ))
                .into_any_element();
        }
        let active_code = self
            .active_stock
            .read(cx)
            .stock
            .as_ref()
            .map(|s| s.code.clone());
        let needle = self.watch_search_text.trim().to_lowercase();
        let mut filtered: Vec<WatchItem> = self
            .items
            .iter()
            .filter(|item| {
                if needle.is_empty() {
                    return true;
                }
                let name = item.name.to_lowercase();
                let code = item.code.to_lowercase();
                let short_code = code.split('.').next().unwrap_or(code.as_str()).to_string();
                name.contains(&needle) || code.contains(&needle) || short_code.contains(&needle)
            })
            .cloned()
            .collect();
        if filtered.is_empty() && !self.items.is_empty() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(common::empty_block(
                    "没有匹配的自选股",
                    Some("换个名称或代码试试".into()),
                    Some(IconName::Search),
                ))
                .into_any_element();
        }
        let sort_field = self.watch_sort_field;
        let desc = self.watch_sort_desc;
        let quotes = &self.quotes;
        filtered.sort_by(|a, b| {
            let value = |item: &WatchItem| -> f64 {
                let quote = quotes.get(&item.code);
                match sort_field {
                    "price" => quote
                        .and_then(|q| q.get("last_px").and_then(Value::as_f64))
                        .unwrap_or(f64::NEG_INFINITY),
                    "change" => quote
                        .and_then(|q| q.get("px_change_rate").and_then(Value::as_f64))
                        .unwrap_or(f64::NEG_INFINITY),
                    "market_value" => quote
                        .and_then(|q| q.get("market_value").and_then(Value::as_f64))
                        .unwrap_or(f64::NEG_INFINITY),
                    "circulation_value" => quote
                        .and_then(|q| q.get("circulation_value").and_then(Value::as_f64))
                        .unwrap_or(f64::NEG_INFINITY),
                    _ => chrono::DateTime::parse_from_rfc3339(&item.added_at)
                        .map(|dt| dt.timestamp_millis() as f64)
                        .unwrap_or(0.),
                }
            };
            let ordering = value(a)
                .partial_cmp(&value(b))
                .unwrap_or(std::cmp::Ordering::Equal);
            if desc {
                ordering.reverse()
            } else {
                ordering
            }
        });
        let weak = cx.weak_entity();
        let cols = common::TableCols::new(
            "watchlist-table",
            &[
                ("名称", 0.0),
                ("代码", 64.),
                ("最新价", 86.),
                ("涨跌幅", 86.),
                ("总市值", 100.),
                ("流通市值", 100.),
            ],
        );
        let mut rows: Vec<TableRow> = Vec::new();
        for item in filtered {
            let quote = self.quotes.get(&item.code).cloned();
            let price = quote
                .as_ref()
                .and_then(|q| q.get("last_px").and_then(Value::as_f64));
            let pct = quote
                .as_ref()
                .and_then(|q| q.get("px_change_rate").and_then(Value::as_f64));
            let mv = quote
                .as_ref()
                .and_then(|q| q.get("market_value").and_then(Value::as_f64));
            let cv = quote
                .as_ref()
                .and_then(|q| q.get("circulation_value").and_then(Value::as_f64));
            let selected = active_code.as_deref() == Some(item.code.as_str());
            let make_handler = || {
                let weak = weak.clone();
                let code = item.code.clone();
                let name = item.name.clone();
                move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                    if let Some(view) = weak.upgrade() {
                        let code = code.clone();
                        let name = name.clone();
                        view.update(cx, |this, cx| {
                            this.active_stock.update(cx, |state, cx| {
                                state.set(code, name, cx);
                            });
                        });
                    }
                }
            };
            let cells = vec![
                common::cell_clickable(
                    SharedString::from(format!("watch-{}-name", item.code)),
                    div()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .child(item.name.clone()),
                    0.0,
                    false,
                    make_handler(),
                ),
                common::cell_clickable(
                    SharedString::from(format!("watch-{}-code", item.code)),
                    div()
                        .text_size(px(11.))
                        .text_color(c.muted_fg)
                        .child(item.code.clone()),
                    cols.w(1),
                    false,
                    make_handler(),
                ),
                common::cell_clickable(
                    SharedString::from(format!("watch-{}-price", item.code)),
                    div()
                        .text_xs()
                        .text_color(c.pct(pct))
                        .child(format::fmt_price(price)),
                    cols.w(2),
                    true,
                    make_handler(),
                ),
                common::cell_clickable(
                    SharedString::from(format!("watch-{}-pct", item.code)),
                    div()
                        .text_xs()
                        .text_color(c.pct(pct))
                        .child(pct.map(format::fmt_pct).unwrap_or_else(|| "—".into())),
                    cols.w(3),
                    true,
                    make_handler(),
                ),
                common::cell_clickable(
                    SharedString::from(format!("watch-{}-mv", item.code)),
                    div().text_xs().child(format::fmt_compact(mv)),
                    cols.w(4),
                    true,
                    make_handler(),
                ),
                common::cell_clickable(
                    SharedString::from(format!("watch-{}-cv", item.code)),
                    div().text_xs().child(format::fmt_compact(cv)),
                    cols.w(5),
                    true,
                    make_handler(),
                ),
                TableCell::new()
                    .w(px(WATCH_DELETE_COL))
                    .min_w(px(WATCH_DELETE_COL))
                    .child(
                        Button::new(SharedString::from(format!("del-watch-{}", item.code)))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Trash)
                            .on_click(cx.listener({
                                let code = item.code.clone();
                                move |this, _, _, cx| {
                                    this.remove_item(code.clone(), cx);
                                }
                            })),
                    ),
            ];
            let mut row = common::table_row(
                SharedString::from(format!("watch-{}", item.code)),
                c.hover,
                cells,
            );
            if selected {
                row = row.bg(c.hover);
            }
            rows.push(row);
        }
        let sort_head = |label: &'static str, field: &'static str, ix: usize| {
            let active = self.watch_sort_field == field;
            let arrow = if active {
                if self.watch_sort_desc {
                    " ↓"
                } else {
                    " ↑"
                }
            } else {
                " ↕"
            };
            cols.head_with(
                ix,
                c,
                weak.clone(),
                Button::new(SharedString::from(format!("watch-sort-{field}")))
                    .ghost()
                    .xsmall()
                    .label(SharedString::from(format!("{label}{arrow}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.watch_sort_field == field {
                            this.watch_sort_desc = !this.watch_sort_desc;
                        } else {
                            this.watch_sort_field = field;
                            this.watch_sort_desc = field != "added_at";
                        }
                        cx.notify();
                    })),
            )
        };
        let header = TableHeader::new().child(
            TableRow::new()
                .child(cols.head(0, c, weak.clone()))
                .child(cols.head(1, c, weak.clone()))
                .child(sort_head("最新价", "price", 2))
                .child(sort_head("涨跌幅", "change", 3))
                .child(sort_head("总市值", "market_value", 4))
                .child(sort_head("流通市值", "circulation_value", 5))
                .child(
                    TableHead::new()
                        .w(px(WATCH_DELETE_COL))
                        .min_w(px(WATCH_DELETE_COL)),
                ),
        );
        let table = Table::new()
            .id("watchlist-table")
            .small()
            .min_w(px(cols.min_width() + WATCH_DELETE_COL))
            .child(header)
            .child(common::table_body(rows));
        v_flex()
            .w_full()
            .h_full()
            .child(
                div()
                    .id("watchlist-rows")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_scrollbar()
                    .child(table),
            )
            .into_any_element()
    }
}

impl Render for WatchlistView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        let detail = self.detail.clone();
        let has_active = detail.is_some() && self.active_stock.read(cx).stock.is_some();
        let count = self.items.len();
        v_flex()
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
            .when(!self.embedded, |this| {
                this.child(
                    h_flex()
                        .w_full()
                        .px(px(20.))
                        .pt(px(20.))
                        .pb(px(10.))
                        .gap(px(8.))
                        .items_center()
                        .child(
                            v_flex()
                                .flex_1()
                                .gap(px(2.))
                                .child(div().text_xl().font_semibold().child("自选股"))
                                .child(div().text_xs().text_color(c.muted_fg).child(
                                    if count > 0 {
                                        format!("{count} 只 · 实时行情")
                                    } else {
                                        "实时行情与 K 线".into()
                                    },
                                )),
                        )
                        .child(
                            div()
                                .w(px(190.))
                                .child(Input::new(&self.watch_search).small().cleanable(true)),
                        )
                        .child(
                            Button::new("refresh-watchlist")
                                .ghost()
                                .small()
                                .icon(IconName::RefreshCw)
                                .label("刷新")
                                .on_click(cx.listener(|this, _, _, cx| this.load_watchlist(cx))),
                        ),
                )
            })
            .child(
                h_flex()
                    .w_full()
                    .px(if self.embedded { px(12.) } else { px(20.) })
                    .pt(if self.embedded { px(8.) } else { px(0.) })
                    .pb(if self.embedded { px(6.) } else { px(10.) })
                    .items_center()
                    .gap(px(10.))
                    .child(div().flex_1().min_w_0().child(self.render_search_box(cx)))
                    .when(self.embedded, |this| {
                        this.child(
                            Button::new("refresh-watchlist-pane")
                                .ghost()
                                .small()
                                .icon(IconName::RefreshCw)
                                .tooltip("刷新自选")
                                .on_click(cx.listener(|this, _, _, cx| this.load_watchlist(cx))),
                        )
                    })
                    .when_some(self.stream_error.clone(), |this, err| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(c.warning)
                                .child(format!("行情流异常：{err}")),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .border_t_1()
                    .border_color(c.border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.render_table(cx)),
                    )
                    .when_some(detail.filter(|_| has_active), |this, detail| {
                        this.child(
                            v_flex()
                                .w(px(540.))
                                .h_full()
                                .flex_shrink_0()
                                .border_l_1()
                                .border_color(c.border)
                                .child(detail),
                        )
                    }),
            )
    }
}

fn parse_watchlist(value: &Value) -> Vec<WatchItem> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let code = item.get("code")?.as_str()?.to_string();
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(&code)
                        .to_string();
                    let added_at = item
                        .get("added_at")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Some(WatchItem {
                        code,
                        name,
                        added_at,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_stream(msg: StreamMsg) -> Result<Option<Value>, String> {
    match msg {
        Ok(text) => {
            let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if let Some(err) = value.get("error").and_then(Value::as_str) {
                return Err(err.to_string());
            }
            Ok(Some(value))
        }
        Err(e) => Err(e),
    }
}
