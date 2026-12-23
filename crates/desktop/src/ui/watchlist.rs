//! 自选股页：列表 + 实时行情 + 搜索添加；选中股票在右侧打开个股详情。

use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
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

#[derive(Clone, Debug)]
struct SearchItem {
    code: String,
    name: String,
    symbol: Option<String>,
}

pub struct WatchlistView {
    backend: Arc<Backend>,
    active_stock: Entity<ActiveStockState>,
    detail: Entity<StockDetailView>,
    items: Vec<WatchItem>,
    loading: bool,
    error: Option<String>,
    action_error: Option<String>,
    quotes: HashMap<String, Value>,
    stream_error: Option<String>,
    guards: Vec<SubscriptionGuard>,
    add_query: Entity<InputState>,
    results: Vec<SearchItem>,
    searching: bool,
    search_gen: u64,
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
        let add_query = cx.new(|cx| InputState::new(window, cx).placeholder("搜索代码 / 名称添加自选"));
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
        let mut view = Self {
            backend,
            active_stock,
            detail,
            items: Vec::new(),
            loading: true,
            error: None,
            action_error: None,
            quotes: HashMap::new(),
            stream_error: None,
            guards: Vec::new(),
            add_query,
            results: Vec::new(),
            searching: false,
            search_gen: 0,
            _subs: vec![input_sub, active_sub],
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
                    view.results = value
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
                                .collect()
                        })
                        .unwrap_or_default();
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
            .gap(px(6.))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        div()
                            .w(px(300.))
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
                        .gap(px(2.))
                        .p(px(4.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(c.border)
                        .bg(c.elevated)
                        .children(self.results.clone().into_iter().take(8).map(|item| {
                            let add = item.clone();
                            h_flex()
                                .w_full()
                                .gap(px(8.))
                                .items_center()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .hover(|s| s.bg(c.hover))
                                .child(div().text_sm().child(item.name.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(c.muted_fg)
                                        .child(item.symbol.clone().unwrap_or_else(|| item.code.clone())),
                                )
                                .child(div().flex_1())
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "add-{}-{}",
                                        item.code, item.name
                                    )))
                                    .primary()
                                    .xsmall()
                                    .label("添加")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.add_item(add.clone(), window, cx);
                                    })),
                                )
                        })),
                )
            })
            .into_any_element()
    }

    fn render_table(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let active_code = self
            .active_stock
            .read(cx)
            .stock
            .as_ref()
            .map(|s| s.code.clone());
        let header = h_flex()
            .w_full()
            .px(px(20.))
            .h(px(36.))
            .gap(px(8.))
            .items_center()
            .border_b_1()
            .border_color(c.border)
            .text_xs()
            .text_color(c.muted_fg)
            .child(div().flex_1().min_w_0().child("名称 / 代码"))
            .child(div().w(px(86.)).text_right().child("最新价"))
            .child(div().w(px(86.)).text_right().child("涨跌幅"))
            .child(div().w(px(100.)).text_right().child("总市值"))
            .child(div().w(px(100.)).text_right().child("流通市值"))
            .child(div().w(px(36.)));

        let rows = if self.loading && self.items.is_empty() {
            v_flex()
                .p(px(20.))
                .child(div().text_sm().text_color(c.muted_fg).child("加载中…"))
        } else if let Some(err) = self.error.clone().filter(|_| self.items.is_empty()) {
            v_flex()
                .p(px(20.))
                .gap(px(8.))
                .child(div().text_sm().text_color(c.danger).child(format!("自选加载失败：{err}")))
                .child(
                    Button::new("retry-watchlist")
                        .outline()
                        .small()
                        .label("重试")
                        .on_click(cx.listener(|this, _, _, cx| this.load_watchlist(cx))),
                )
        } else if self.items.is_empty() {
            v_flex()
                .w_full()
                .py(px(24.))
                .items_center()
                .child(common::empty_block(
                    "自选还没有股票",
                    Some("在上方搜索代码或名称，添加后在这里看实时行情".into()),
                    Some(IconName::Star),
                ))
        } else {
            v_flex()
                .w_full()
                .gap(px(0.))
                .children(self.items.clone().into_iter().map(|item| {
                    let quote = self.quotes.get(&item.code).cloned();
                    let price = quote.as_ref().and_then(|q| q.get("last_px").and_then(Value::as_f64));
                    let pct = quote
                        .as_ref()
                        .and_then(|q| q.get("px_change_rate").and_then(Value::as_f64));
                    let mv = quote.as_ref().and_then(|q| q.get("market_value").and_then(Value::as_f64));
                    let cv = quote
                        .as_ref()
                        .and_then(|q| q.get("circulation_value").and_then(Value::as_f64));
                    let selected = active_code.as_deref() == Some(item.code.as_str());
                    let code_for_select = item.code.clone();
                    let name_for_select = item.name.clone();
                    let code_for_delete = item.code.clone();
                    let row_id = SharedString::from(format!("watch-{}", item.code));
                    h_flex()
                        .id(row_id)
                        .w_full()
                        .px(px(20.))
                        .py(px(10.))
                        .gap(px(8.))
                        .items_center()
                        .border_b_1()
                        .border_color(c.hairline)
                        .when(selected, |this| this.bg(c.hover))
                        .hover(|s| s.bg(c.hover))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.active_stock.update(cx, |state, cx| {
                                state.set(code_for_select.clone(), name_for_select.clone(), cx);
                            });
                        }))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.))
                                .child(div().text_sm().child(item.name.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(c.muted_fg)
                                        .child(item.code.clone()),
                                ),
                        )
                        .child(
                            div()
                                .w(px(86.))
                                .text_right()
                                .text_sm()
                                .text_color(c.pct(pct))
                                .child(format::fmt_price(price)),
                        )
                        .child(
                            div()
                                .w(px(86.))
                                .text_right()
                                .text_sm()
                                .text_color(c.pct(pct))
                                .child(pct.map(format::fmt_pct).unwrap_or_else(|| "—".into())),
                        )
                        .child(
                            div()
                                .w(px(100.))
                                .text_right()
                                .text_sm()
                                .child(format::fmt_compact(mv)),
                        )
                        .child(
                            div()
                                .w(px(100.))
                                .text_right()
                                .text_sm()
                                .child(format::fmt_compact(cv)),
                        )
                        .child(
                            div().w(px(36.)).flex().justify_end().child(
                                Button::new(SharedString::from(format!("del-watch-{}", item.code)))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Trash)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_item(code_for_delete.clone(), cx);
                                    })),
                            ),
                        )
                }))
        };

        v_flex()
            .w_full()
            .child(header)
            .child(
                v_flex()
                    .id("watchlist-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(rows),
            )
            .into_any_element()
    }
}

impl Render for WatchlistView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        let has_active = self.active_stock.read(cx).stock.is_some();
        let count = self.items.len();
        v_flex()
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
            .child(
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
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(c.muted_fg)
                                    .child(if count > 0 {
                                        format!("{count} 只 · 实时行情")
                                    } else {
                                        "实时行情与 K 线".into()
                                    }),
                            ),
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
            .child(
                h_flex()
                    .w_full()
                    .px(px(20.))
                    .pb(px(10.))
                    .items_center()
                    .gap(px(10.))
                    .child(self.render_search_box(cx))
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
                    .when(has_active, |this| {
                        this.child(
                            v_flex()
                                .w(px(540.))
                                .h_full()
                                .flex_shrink_0()
                                .border_l_1()
                                .border_color(c.border)
                                .child(self.detail.clone()),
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
                    Some(WatchItem { code, name, added_at })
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
