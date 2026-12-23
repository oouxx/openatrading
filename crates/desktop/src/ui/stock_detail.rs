//! 个股详情面板：实时行情、K 线、五档盘口、所属板块、资金流。

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, Entity, IntoElement, ParentElement as _, Render, Styled,
    Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, Toggle, ToggleGroup, ToggleVariants as _},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    v_flex, Sizable as _, StyledExt as _,
};
use gpui_kit::*;
use serde_json::Value;

use crate::backend::{Backend, StreamMsg, SubscriptionGuard};
use crate::format;
use crate::state::ActiveStockState;
use crate::theme::palette;
use crate::ui::common;
use crate::ui::kline_chart::{parse_kline_candles, KlineCandle, KlineChartView};
use crate::ui::streams::{normalize_symbol, pick_symbol_payload};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailSection {
    All,
    Metrics,
    Orderbook,
    Sectors,
}

pub struct StockDetailView {
    backend: Arc<Backend>,
    active_stock: Entity<ActiveStockState>,
    section: DetailSection,
    symbol: Option<String>,
    name: String,
    quote: Option<Value>,
    orderbook: Option<Value>,
    candles: Vec<KlineCandle>,
    chart: Entity<KlineChartView>,
    kline_guard: Option<SubscriptionGuard>,
    kline_error: Option<String>,
    kline_loading: bool,
    sectors: Vec<Value>,
    fund_daily: Vec<Value>,
    period: String,
    stream_error: Option<String>,
    gen: u64,
    guards: Vec<SubscriptionGuard>,
    _sub: Subscription,
}

impl StockDetailView {
    pub fn new(
        _window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
    ) -> Self {
        Self::new_with_section(_window, cx, backend, active_stock, DetailSection::All)
    }

    pub fn new_with_section(
        _window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
        section: DetailSection,
    ) -> Self {
        let chart = cx.new(|cx| KlineChartView::new(cx));
        let mut view = Self {
            backend,
            active_stock: active_stock.clone(),
            section,
            symbol: None,
            name: String::new(),
            quote: None,
            orderbook: None,
            candles: Vec::new(),
            chart,
            kline_guard: None,
            kline_error: None,
            kline_loading: false,
            sectors: Vec::new(),
            fund_daily: Vec::new(),
            period: "day".into(),
            stream_error: None,
            gen: 0,
            guards: Vec::new(),
            _sub: cx.observe(&active_stock, |this, _, cx| this.sync_active(cx)),
        };
        view.sync_active(cx);
        view
    }

    fn sync_active(&mut self, cx: &mut Context<Self>) {
        let stock = self.active_stock.read(cx).stock.clone();
        let next = stock.map(|s| s.code);
        if next == self.symbol {
            if let Some(stock) = self.active_stock.read(cx).stock.clone() {
                if stock.name != self.name && !stock.name.is_empty() {
                    self.name = stock.name;
                    cx.notify();
                }
            }
            return;
        }
        self.symbol = next;
        if let Some(stock) = self.active_stock.read(cx).stock.clone() {
            self.name = stock.name;
        } else {
            self.name.clear();
        }
        self.quote = None;
        self.orderbook = None;
        self.candles.clear();
        self.sectors.clear();
        self.fund_daily.clear();
        self.kline_error = None;
        self.stream_error = None;
        self.kline_guard = None;
        self.guards.clear();
        self.gen += 1;
        let symbol = self.symbol.clone();
        if let Some(symbol) = symbol {
            self.load_snapshot(symbol.clone(), self.gen, cx);
            self.load_kline(symbol.clone(), self.period.clone(), self.gen, cx);
            self.subscribe_streams(symbol, self.gen, cx);
        }
        self.sync_chart(cx);
        cx.notify();
    }

    fn load_snapshot(&self, symbol: String, gen: u64, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let sym = normalize_symbol(&symbol);
        cx.spawn(async move |this, cx| {
            let quote = backend.realtime(sym.clone()).await;
            let _ = this.update(cx, |view, cx| {
                if view.gen == gen {
                    if let Ok(value) = quote {
                        view.quote = Some(value);
                    }
                    cx.notify();
                }
            });
        })
        .detach();

        let backend = self.backend.clone();
        let sym = normalize_symbol(&symbol);
        cx.spawn(async move |this, cx| {
            let book = backend.order_book(sym.clone()).await;
            let _ = this.update(cx, |view, cx| {
                if view.gen == gen {
                    if let Ok(value) = book {
                        if view.orderbook.is_none() {
                            view.orderbook = Some(value);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();

        let backend = self.backend.clone();
        let sym = normalize_symbol(&symbol);
        cx.spawn(async move |this, cx| {
            let sectors = backend.plates_by_stock(sym.clone()).await;
            let _ = this.update(cx, |view, cx| {
                if view.gen == gen {
                    if let Ok(Value::Array(items)) = sectors {
                        view.sectors = items;
                    }
                    cx.notify();
                }
            });
        })
        .detach();

        let backend = self.backend.clone();
        let sym = normalize_symbol(&symbol);
        cx.spawn(async move |this, cx| {
            let flow = backend.stock_fund_flow_detail(sym.clone()).await;
            let _ = this.update(cx, |view, cx| {
                if view.gen == gen {
                    if let Ok(value) = flow {
                        if let Some(daily) = value.get("daily").and_then(Value::as_array) {
                            view.fund_daily = daily.clone();
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn preclose_value(&self) -> Option<f64> {
        self.quote
            .as_ref()
            .and_then(|q| q.get("preclose_px").and_then(Value::as_f64))
            .or_else(|| {
                self.orderbook
                    .as_ref()
                    .and_then(|b| b.get("prev_close").and_then(Value::as_f64))
            })
    }

    fn sync_chart(&mut self, cx: &mut Context<Self>) {
        let symbol = self.symbol.clone().unwrap_or_default();
        let period = self.period.clone();
        let preclose = self.preclose_value();
        let candles = self.candles.clone();
        self.chart.update(cx, |chart, cx| {
            chart.set_data(candles, period, symbol, preclose, cx);
        });
    }

    fn load_kline(&mut self, symbol: String, period: String, gen: u64, cx: &mut Context<Self>) {
        self.kline_loading = true;
        self.kline_error = None;
        self.kline_guard = None;
        let target = normalize_symbol(&symbol);
        let (mut rx, guard) = self
            .backend
            .subscribe_kline(target.clone(), period.clone(), 256);
        self.kline_guard = Some(guard);
        let timeout_period = period.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(8))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.gen == gen
                    && view.period == timeout_period
                    && view.kline_loading
                    && view.candles.is_empty()
                {
                    view.kline_loading = false;
                    view.kline_error =
                        Some("K 线加载超时（可能行情接口不可用）".into());
                    cx.notify();
                }
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                let parsed = match msg {
                    Ok(text) => serde_json::from_str::<Value>(&text)
                        .map_err(|e| format!("解析 K 线失败：{e}")),
                    Err(e) => Err(e),
                };
                match parsed {
                    Ok(value) => {
                        if let Some(err) = value.get("error").and_then(Value::as_str) {
                            let _ = this.update(cx, |view, cx| {
                                if view.gen == gen && view.period == period {
                                    view.kline_loading = false;
                                    view.kline_error = Some(err.to_string());
                                    cx.notify();
                                }
                            });
                            continue;
                        }
                        let Some(payload) = pick_symbol_payload(&value, &target) else {
                            continue;
                        };
                        let candles = parse_kline_candles(&payload, &period);
                        let _ = this.update(cx, |view, cx| {
                            if view.gen != gen || view.period != period {
                                return;
                            }
                            view.kline_loading = false;
                            view.candles = candles;
                            if view.candles.is_empty() {
                                view.kline_error = Some("暂无 K 线数据".into());
                            } else {
                                view.kline_error = None;
                            }
                            view.sync_chart(cx);
                            cx.notify();
                        });
                    }
                    Err(e) => {
                        let _ = this.update(cx, |view, cx| {
                            if view.gen == gen && view.period == period {
                                view.kline_loading = false;
                                view.kline_error = Some(e);
                                cx.notify();
                            }
                        });
                    }
                }
            }
            let _ = this.update(cx, |view, cx| {
                if view.gen == gen && view.period == period && view.kline_loading {
                    view.kline_loading = false;
                    view.kline_error = Some("K 线行情流已断开".into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn reload_kline(&mut self, cx: &mut Context<Self>) {
        let Some(symbol) = self.symbol.clone() else {
            return;
        };
        let gen = self.gen;
        self.candles.clear();
        self.sync_chart(cx);
        self.load_kline(symbol, self.period.clone(), gen, cx);
        cx.notify();
    }

    fn set_period(&mut self, period: &str, cx: &mut Context<Self>) {
        if self.period == period {
            return;
        }
        self.period = period.to_string();
        let Some(symbol) = self.symbol.clone() else {
            return;
        };
        let gen = self.gen;
        self.candles.clear();
        self.sync_chart(cx);
        self.load_kline(symbol, period.to_string(), gen, cx);
        cx.notify();
    }

    fn subscribe_streams(&mut self, symbol: String, gen: u64, cx: &mut Context<Self>) {
        let sym = normalize_symbol(&symbol);

        let (mut rx, guard) = self.backend.subscribe_realtime(vec![sym.clone()]);
        self.guards.push(guard);
        let target = sym.clone();
        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                let value = match parse_stream(msg) {
                    Ok(Some(value)) => Some(value),
                    Ok(None) => None,
                    Err(e) => {
                        let _ = this.update(cx, |view, cx| {
                            if view.gen == gen {
                                view.stream_error = Some(e);
                                cx.notify();
                            }
                        });
                        None
                    }
                };
                if let Some(value) = value {
                    if let Some(quote) = pick_symbol_payload(&value, &target) {
                        let _ = this.update(cx, |view, cx| {
                            if view.gen == gen {
                                view.quote = Some(quote);
                                view.stream_error = None;
                                let preclose = view.preclose_value();
                                view.chart.update(cx, |chart, cx| {
                                    chart.set_preclose(preclose, cx);
                                });
                                cx.notify();
                            }
                        });
                    }
                }
            }
        })
        .detach();

        let (mut rx, guard) = self.backend.subscribe_order_book(vec![sym.clone()]);
        self.guards.push(guard);
        let target = sym;
        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                let value = match parse_stream(msg) {
                    Ok(Some(value)) => value,
                    _ => continue,
                };
                if let Some(book) = pick_symbol_payload(&value, &target) {
                    let _ = this.update(cx, |view, cx| {
                        if view.gen == gen {
                            view.orderbook = Some(book);
                            let preclose = view.preclose_value();
                            view.chart.update(cx, |chart, cx| {
                                chart.set_preclose(preclose, cx);
                            });
                            cx.notify();
                        }
                    });
                }
            }
        })
        .detach();
    }

    fn render_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let Some(symbol) = self.symbol.clone() else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .p(px(24.))
                .child(common::empty_block(
                    "当前未选择股票",
                    Some("从自选或行情榜单里点一只股票查看详情".into()),
                    Some(IconName::ChartCandlestick),
                ))
                .into_any_element();
        };
        let display_name = if self.name.trim().is_empty() {
            self.quote
                .as_ref()
                .and_then(|q| q.get("name").and_then(Value::as_str))
                .unwrap_or(&symbol)
                .to_string()
        } else {
            self.name.clone()
        };

        let quote = self.quote.clone().unwrap_or(Value::Null);
        let last_px = num_at(&quote, "last_px");
        let change_pct = num_at(&quote, "px_change_rate");
        let px_change = num_at(&quote, "px_change");
        let price_color = c.pct(change_pct);

        let header = v_flex()
            .w_full()
            .gap(px(6.))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(10.))
                    .items_center()
                    .child(div().text_xl().font_semibold().child(display_name))
                    .child(div().text_xs().text_color(c.muted_fg).child(symbol.clone()))
                    .when_some(self.stream_error.clone(), |this, _err| {
                        this.child(common::chip("行情流异常", c.warning, c.muted))
                    }),
            )
            .child(
                h_flex()
                    .gap(px(12.))
                    .items_baseline()
                    .child(
                        div()
                            .text_2xl()
                            .font_semibold()
                            .text_color(price_color)
                            .child(
                                last_px
                                    .map(|v| format!("{v:.2}"))
                                    .unwrap_or_else(|| "—".into()),
                            ),
                    )
                    .child(div().text_sm().text_color(price_color).child(
                        match (px_change, change_pct) {
                            (Some(chg), Some(pct)) => {
                                format!(
                                    "{} {}",
                                    if chg >= 0. { "+" } else { "" },
                                    format!("{chg:.2}")
                                ) + &format!("  {}", format::fmt_pct(pct))
                            }
                            (None, Some(pct)) => format::fmt_pct(pct),
                            _ => "—".into(),
                        },
                    ))
                    .when_some(
                        quote.get("trade_status").and_then(Value::as_str),
                        |this, status| {
                            if status != "TRADE" {
                                this.child(common::chip("非交易状态", c.warning, c.muted))
                            } else {
                                this
                            }
                        },
                    ),
            );

        let book = self.orderbook.as_ref();
        let prev_close = quote
            .get("preclose_px")
            .and_then(Value::as_f64)
            .or_else(|| book.and_then(|b| b.get("prev_close").and_then(Value::as_f64)));
        let limit_up = book.and_then(|b| b.get("limit_up").and_then(Value::as_f64));
        let limit_down = book.and_then(|b| b.get("limit_down").and_then(Value::as_f64));

        let rel = |value: Option<f64>| -> Option<f64> {
            match (value, prev_close) {
                (Some(v), Some(pc)) if v > 0. && pc > 0. => Some(v - pc),
                _ => None,
            }
        };
        let up_limit = limit_up.filter(|v| *v > 0.);
        let down_limit = limit_down.filter(|v| *v > 0.);
        let metrics: Vec<(&str, String, Option<f64>)> = vec![
            (
                "今开",
                fmt_opt(num_at(&quote, "open_px"), 2),
                rel(num_at(&quote, "open_px")),
            ),
            ("昨收", fmt_opt(num_at(&quote, "preclose_px"), 2), None),
            (
                "最高",
                fmt_opt(num_at(&quote, "high_px"), 2),
                rel(num_at(&quote, "high_px")),
            ),
            (
                "最低",
                fmt_opt(num_at(&quote, "low_px"), 2),
                rel(num_at(&quote, "low_px")),
            ),
            ("涨停", fmt_opt(up_limit, 2), up_limit.map(|_| 1.0)),
            ("跌停", fmt_opt(down_limit, 2), down_limit.map(|_| -1.0)),
            ("振幅", fmt_opt(num_at(&quote, "amplitude"), 2), None),
            (
                "换手率",
                fmt_pct_opt(num_at(&quote, "turnover_ratio")),
                None,
            ),
            ("量比", fmt_opt(num_at(&quote, "volume_ratio"), 2), None),
            (
                "市盈率",
                fmt_opt(
                    num_at(&quote, "dyn_pe").or_else(|| num_at(&quote, "pe_rate")),
                    2,
                ),
                None,
            ),
            ("市净率", fmt_opt(num_at(&quote, "dyn_pb_rate"), 2), None),
            (
                "总市值",
                format::fmt_compact(num_at(&quote, "market_value")),
                None,
            ),
            (
                "流通市值",
                format::fmt_compact(num_at(&quote, "circulation_value")),
                None,
            ),
            (
                "成交额",
                format::fmt_compact(num_at(&quote, "turnover_value")),
                None,
            ),
        ];
        let metrics_grid =
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(px(0.))
                .children(metrics.into_iter().map(|(label, value, trend)| {
                    v_flex()
                        .w(px(130.))
                        .gap(px(2.))
                        .px(px(8.))
                        .py(px(6.))
                        .child(div().text_xs().text_color(c.muted_fg).child(label))
                        .child(div().text_sm().text_color(c.pct(trend)).child(value))
                }));

        let kline_title = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(div().text_sm().font_medium().text_color(c.fg).child("K 线"))
            .child(
                ToggleGroup::new("kline-period")
                    .small()
                    .outline()
                    .segmented()
                    .single()
                    .accessibility_label("K 线周期")
                    .children(
                        [
                            ("minute", "分时"),
                            ("day", "日K"),
                            ("week", "周K"),
                            ("month", "月K"),
                        ]
                        .into_iter()
                        .map(|(key, label)| {
                            Toggle::new(format!("period-{key}"))
                                .label(label)
                                .checked(self.period == key)
                        }),
                    )
                    .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                        if let Some(idx) = checked.iter().position(|v| *v) {
                            let key = ["minute", "day", "week", "month"][idx];
                            this.set_period(key, cx);
                        }
                    })),
            );
        let kline_section = GroupBox::new()
            .outline()
            .title(kline_title)
            .when_some(self.kline_error.clone(), |this, err| {
                this.child(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .child(div().text_xs().text_color(c.danger).child(err))
                        .when(self.candles.is_empty(), |this| {
                            this.child(
                                Button::new("retry-kline")
                                    .outline()
                                    .xsmall()
                                    .label("重试")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reload_kline(cx);
                                    })),
                            )
                        }),
                )
            })
            .when(self.kline_loading && self.candles.is_empty(), |this| {
                this.child(div().text_xs().text_color(c.muted_fg).child("K 线加载中…"))
            })
            .when(!self.candles.is_empty(), |this| {
                this.child(div().w_full().h(px(380.)).child(self.chart.clone()))
            });

        let orderbook_section = render_orderbook(self.orderbook.as_ref(), prev_close, cx, c);

        let sectors_section = {
            let items = self.sectors.clone();
            GroupBox::new()
                .outline()
                .title(
                    div()
                        .text_sm()
                        .font_medium()
                        .text_color(c.fg)
                        .child("所属板块"),
                )
                .when(items.is_empty(), |this| {
                    this.child(div().text_xs().text_color(c.muted_fg).child("暂无板块数据"))
                })
                .children(items.into_iter().take(8).map(|item| {
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("—")
                        .to_string();
                    let pct = num_at(&item, "change_percent");
                    let leader = item
                        .get("leading_stock")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    h_flex()
                        .w_full()
                        .gap(px(8.))
                        .items_center()
                        .text_sm()
                        .child(div().flex_1().min_w_0().truncate().child(name))
                        .when(!leader.is_empty(), |this| {
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(c.muted_fg)
                                    .child(format!("领涨 {leader}")),
                            )
                        })
                        .child(
                            div()
                                .w(px(72.))
                                .text_right()
                                .text_color(c.pct(pct))
                                .child(pct.map(format::fmt_pct).unwrap_or_else(|| "—".into())),
                        )
                }))
        };

        let fund_section = {
            let items = self.fund_daily.clone();
            let latest: Vec<&Value> = items.iter().rev().take(8).collect();
            GroupBox::new()
                .outline()
                .title(
                    div()
                        .text_sm()
                        .font_medium()
                        .text_color(c.fg)
                        .child("主力资金（近 8 日）"),
                )
                .when(latest.is_empty(), |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child("暂无资金流数据"),
                    )
                })
                .child(
                    h_flex()
                        .gap(px(8.))
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(div().w(px(76.)).child("日期"))
                        .child(div().w(px(60.)).child("收盘"))
                        .child(div().w(px(66.)).child("涨跌"))
                        .child(div().w(px(86.)).child("主力净额"))
                        .child(div().w(px(60.)).child("占比")),
                )
                .children(latest.into_iter().map(|row| {
                    let date = row
                        .get("date")
                        .and_then(Value::as_str)
                        .unwrap_or("—")
                        .to_string();
                    let close = num_at(row, "close");
                    let pct = num_at(row, "change_percent");
                    let main_net = num_at(row, "main_net");
                    let ratio = num_at(row, "main_net_ratio");
                    h_flex()
                        .gap(px(8.))
                        .text_xs()
                        .items_center()
                        .child(div().w(px(76.)).text_color(c.muted_fg).child(date))
                        .child(div().w(px(60.)).child(fmt_opt(close, 2)))
                        .child(
                            div()
                                .w(px(66.))
                                .text_color(c.pct(pct))
                                .child(pct.map(format::fmt_pct).unwrap_or_else(|| "—".into())),
                        )
                        .child(
                            div()
                                .w(px(86.))
                                .text_color(c.pct(main_net))
                                .child(format::fmt_compact(main_net)),
                        )
                        .child(
                            div()
                                .w(px(60.))
                                .text_color(c.pct(ratio))
                                .child(ratio.map(format::fmt_pct).unwrap_or_else(|| "—".into())),
                        )
                }))
        };

        v_flex()
            .id("stock-detail-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .p(px(16.))
            .gap(px(12.))
            .child(header)
            .when(
                matches!(self.section, DetailSection::All | DetailSection::Metrics),
                |this| this.child(metrics_grid),
            )
            .when(self.section == DetailSection::All, |this| {
                this.child(kline_section)
            })
            .when(
                matches!(self.section, DetailSection::All | DetailSection::Orderbook),
                |this| this.child(orderbook_section),
            )
            .when(
                matches!(self.section, DetailSection::All | DetailSection::Sectors),
                |this| this.child(sectors_section),
            )
            .when(self.section == DetailSection::All, |this| {
                this.child(fund_section)
            })
            .into_any_element()
    }
}

impl Render for StockDetailView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        v_flex()
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
            .child(self.render_body(cx))
    }
}

fn render_orderbook(
    book: Option<&Value>,
    prev_close: Option<f64>,
    cx: &mut Context<StockDetailView>,
    c: crate::theme::Palette,
) -> AnyElement {
    let _ = cx;
    let levels = |key: &str| -> Vec<(f64, f64)> {
        book.and_then(|b| b.get(key))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        let price = item.get("price").and_then(Value::as_f64)?;
                        let volume = item.get("volume").and_then(Value::as_f64).unwrap_or(0.);
                        Some((price, volume))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let asks = levels("asks");
    let bids = levels("bids");
    let color_for = |price: f64| -> gpui::Hsla {
        match prev_close {
            Some(pc) if price > pc => c.up,
            Some(pc) if price < pc => c.down,
            _ => c.fg,
        }
    };
    let row = |label: String, price: f64, volume: f64| {
        h_flex()
            .w_full()
            .text_xs()
            .items_center()
            .child(div().w(px(42.)).text_color(c.muted_fg).child(label))
            .child(
                div()
                    .flex_1()
                    .text_color(color_for(price))
                    .child(if price > 0. {
                        format!("{price:.2}")
                    } else {
                        "—".into()
                    }),
            )
            .child(div().w(px(84.)).text_right().child(if price > 0. {
                format!("{volume:.0}")
            } else {
                "—".into()
            }))
    };
    let mut rows: Vec<AnyElement> = Vec::new();
    for i in (0..asks.len().min(5)).rev() {
        let (price, volume) = asks[i];
        rows.push(row(format!("卖{}", i + 1), price, volume).into_any_element());
    }
    for i in 0..bids.len().min(5) {
        let (price, volume) = bids[i];
        rows.push(row(format!("买{}", i + 1), price, volume).into_any_element());
    }
    GroupBox::new()
        .outline()
        .title(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .font_medium()
                        .text_color(c.fg)
                        .child("五档盘口"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("价格 / 挂单量（手）"),
                ),
        )
        .when(rows.is_empty(), |this| {
            this.child(div().text_xs().text_color(c.muted_fg).child("暂无盘口数据"))
        })
        .children(rows)
        .into_any_element()
}

fn parse_stream(msg: StreamMsg) -> Result<Option<Value>, String> {
    match msg {
        Ok(text) => {
            let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if value.get("error").is_some() {
                return Err(value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("行情流错误")
                    .to_string());
            }
            Ok(Some(value))
        }
        Err(e) => Err(e),
    }
}

fn num_at(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

fn fmt_opt(value: Option<f64>, digits: usize) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{:.*}", digits, v),
        _ => "—".into(),
    }
}

fn fmt_pct_opt(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.2}%"),
        _ => "—".into(),
    }
}
