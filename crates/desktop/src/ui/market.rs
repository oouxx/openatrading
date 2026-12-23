//! 行情页：市场总览 + 11 个行情视图 + 右侧个股详情。

use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    tab::{Tab, TabBar},
    v_flex,
};
use gpui_kit::*;
use serde_json::Value;

use crate::backend::Backend;
use crate::format;
use crate::state::ActiveStockState;
use crate::theme::{palette, Palette};
use crate::ui::common;
use crate::ui::stock_detail::StockDetailView;
use crate::ui::streams::{encode_path_segment, normalize_symbol};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum TabKey {
    Strong,
    Promotion,
    PlateRanking,
    BoardFundFlow,
    StockRanking,
    StockFundFlow,
    DragonTiger,
    Timeline,
    Sentiment,
    News,
    Replay,
}

impl TabKey {
    const ALL: [TabKey; 11] = [
        TabKey::Strong,
        TabKey::Promotion,
        TabKey::PlateRanking,
        TabKey::BoardFundFlow,
        TabKey::StockRanking,
        TabKey::StockFundFlow,
        TabKey::DragonTiger,
        TabKey::Timeline,
        TabKey::Sentiment,
        TabKey::News,
        TabKey::Replay,
    ];

    fn label(self) -> &'static str {
        match self {
            TabKey::Strong => "强势股",
            TabKey::Promotion => "晋级分析",
            TabKey::PlateRanking => "板块排行",
            TabKey::BoardFundFlow => "板块资金",
            TabKey::StockRanking => "个股排行",
            TabKey::StockFundFlow => "个股资金",
            TabKey::DragonTiger => "龙虎榜",
            TabKey::Timeline => "时间线",
            TabKey::Sentiment => "情绪筹码",
            TabKey::News => "资讯",
            TabKey::Replay => "行情回放",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(TabKey::Strong)
    }
}

pub struct MarketView {
    backend: Arc<Backend>,
    active_stock: Entity<ActiveStockState>,
    detail: Entity<StockDetailView>,
    active_tab: TabKey,
    overview: Option<Value>,
    overview_error: Option<String>,
    data: HashMap<TabKey, Value>,
    errors: HashMap<TabKey, String>,
    loading: Option<TabKey>,
    gen: u64,
    // Filters
    plate_rank_type: u8,
    board_flow_kind: &'static str,
    board_flow_order: &'static str,
    stock_rank_order: &'static str,
    stock_rank_market: &'static str,
    stock_rank_exclude_st: bool,
    stock_flow_order: &'static str,
    replay_date: Option<String>,
    _subs: Vec<Subscription>,
}

impl MarketView {
    pub fn new(
        _window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
        detail: Entity<StockDetailView>,
    ) -> Self {
        let sub = cx.observe(&active_stock, |_, _, cx| cx.notify());
        let mut view = Self {
            backend,
            active_stock,
            detail,
            active_tab: TabKey::Strong,
            overview: None,
            overview_error: None,
            data: HashMap::new(),
            errors: HashMap::new(),
            loading: None,
            gen: 0,
            plate_rank_type: 0,
            board_flow_kind: "industry",
            board_flow_order: "inflow",
            stock_rank_order: "gainers",
            stock_rank_market: "all",
            stock_rank_exclude_st: false,
            stock_flow_order: "inflow",
            replay_date: None,
            _subs: vec![sub],
        };
        view.load_overview(cx);
        view.load_tab(TabKey::Strong, cx);
        view
    }

    fn load_overview(&mut self, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.overview().await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(value) => {
                        view.overview = Some(value);
                        view.overview_error = None;
                    }
                    Err(e) => view.overview_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_tab(&mut self, tab: TabKey, cx: &mut Context<Self>) {
        self.active_tab = tab;
        if tab == TabKey::Sentiment && self.overview.is_none() {
            self.load_overview(cx);
        }
        if !self.data.contains_key(&tab) {
            self.load_tab(tab, cx);
        }
        cx.notify();
    }

    fn refresh_active(&mut self, cx: &mut Context<Self>) {
        self.load_overview(cx);
        let tab = self.active_tab;
        self.load_tab(tab, cx);
        cx.notify();
    }

    fn load_tab(&mut self, tab: TabKey, cx: &mut Context<Self>) {
        self.gen = self.gen.wrapping_add(1);
        let gen = self.gen;
        let backend = self.backend.clone();
        self.loading = Some(tab);
        self.errors.remove(&tab);
        let plate_type = self.plate_rank_type;
        let board_kind = self.board_flow_kind.to_string();
        let board_order = self.board_flow_order.to_string();
        let rank_order = self.stock_rank_order.to_string();
        let rank_market = self.stock_rank_market.to_string();
        let exclude_st = self.stock_rank_exclude_st;
        let flow_order = self.stock_flow_order.to_string();
        let replay_date = self.replay_date.clone();
        cx.spawn(async move |this, cx| {
            let (names, results): (Vec<&'static str>, Vec<Result<Value, String>>) = match tab {
                TabKey::Strong => (vec!["data"], vec![backend.limit_up().await]),
                TabKey::Promotion => {
                    let (today, yesterday) = futures::future::join(
                        backend.limit_up(),
                        backend.yesterday_limit_up(),
                    )
                    .await;
                    (vec!["today", "yesterday"], vec![today, yesterday])
                }
                TabKey::PlateRanking => (
                    vec!["data"],
                    vec![backend.plate_rankings(plate_type).await],
                ),
                TabKey::BoardFundFlow => (
                    vec!["data"],
                    vec![backend.board_fund_flow(board_kind, board_order, 20).await],
                ),
                TabKey::StockRanking => (
                    vec!["data"],
                    vec![
                        backend
                            .stock_rankings(rank_order, rank_market, exclude_st, 0, 50)
                            .await,
                    ],
                ),
                TabKey::StockFundFlow => (
                    vec!["data"],
                    vec![backend.stock_fund_flow(flow_order, 20).await],
                ),
                TabKey::DragonTiger => (vec!["data"], vec![backend.dragon_tiger_detail().await]),
                TabKey::Timeline => (vec!["data"], vec![backend.dapan_abnormal().await]),
                TabKey::Sentiment => (
                    vec!["data"],
                    vec![backend.sentiment_history().await],
                ),
                TabKey::News => (vec!["data"], vec![backend.telegraph().await]),
                TabKey::Replay => {
                    if let Some(date) = replay_date {
                        let (days, day) = futures::future::join(
                            backend.replay_days(),
                            backend.replay_day(Some(date)),
                        )
                        .await;
                        (vec!["days", "day"], vec![days, day])
                    } else {
                        (vec!["days"], vec![backend.replay_days().await])
                    }
                }
            };
            let _ = this.update(cx, |view, cx| {
                if view.gen != gen {
                    return;
                }
                view.loading = None;
                let mut first_error = None;
                let value = if names.len() == 1 && names[0] == "data" {
                    match results.into_iter().next().unwrap_or(Err("empty".into())) {
                        Ok(v) => v,
                        Err(e) => {
                            first_error = Some(e);
                            Value::Null
                        }
                    }
                } else {
                    let mut map = serde_json::Map::new();
                    for (name, res) in names.into_iter().zip(results.into_iter()) {
                        match res {
                            Ok(v) => {
                                map.insert(name.to_string(), v);
                            }
                            Err(e) => {
                                if first_error.is_none() {
                                    first_error = Some(e);
                                }
                            }
                        }
                    }
                    Value::Object(map)
                };
                if let Some(err) = first_error {
                    view.errors.insert(tab, err);
                }
                if !value.is_null() {
                    view.data.insert(tab, value);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_stock(&self, code: &str, name: &str, cx: &mut Context<Self>) {
        let normalized = normalize_symbol(code);
        let name = name.to_string();
        self.active_stock.update(cx, |state, cx| {
            state.set(normalized, name, cx);
        });
    }

    fn render_overview(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let Some(o) = self.overview.clone() else {
            return h_flex()
                .gap(px(8.))
                .items_center()
                .when_some(self.overview_error.clone(), |this, err| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(c.warning)
                            .child(format!("总览加载失败：{err}")),
                    )
                })
                .into_any_element();
        };
        let f = |k: &str| o.get(k).and_then(Value::as_f64);
        let rise = f("rise_count").unwrap_or(0.);
        let fall = f("fall_count").unwrap_or(0.);
        let limit_up = f("limit_up_count").unwrap_or(0.);
        let limit_down = f("limit_down_count").unwrap_or(0.);
        let bomb = f("bomb_rate").unwrap_or(0.);
        let risk = o.get("risk_level").and_then(Value::as_str).unwrap_or("—");
        let temp = f("market_temperature").unwrap_or(0.);
        let date = o.get("date").and_then(Value::as_str).unwrap_or("");

        h_flex()
            .gap(px(14.))
            .items_center()
            .flex_wrap()
            .child(common_stat("上涨", format!("{rise:.0}"), c.up))
            .child(common_stat("下跌", format!("{fall:.0}"), c.down))
            .child(common_stat("涨停", format!("{limit_up:.0}"), c.up))
            .child(common_stat("跌停", format!("{limit_down:.0}"), c.down))
            .child(common_stat(
                "炸板率",
                format!("{:.1}%", bomb * 100.0),
                c.fg,
            ))
            .child(common_stat("情绪温度", format!("{temp:.1}"), c.primary))
            .child(common_stat("风险", risk.to_string(), c.warning))
            .when(!date.is_empty(), |this| {
                this.child(div().text_xs().text_color(c.muted_fg).child(date.to_string()))
            })
            .into_any_element()
    }

    fn render_tab_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let tab = self.active_tab;
        if self.loading == Some(tab) && !self.data.contains_key(&tab) {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(div().text_sm().text_color(c.muted_fg).child("加载中…"))
                .into_any_element();
        }
        if let Some(err) = self.errors.get(&tab).cloned() {
            if !self.data.contains_key(&tab) {
                let tab_copy = tab;
                return v_flex()
                    .p(px(24.))
                    .gap(px(8.))
                    .child(div().text_sm().text_color(c.danger).child(format!("加载失败：{err}")))
                    .child(
                        Button::new("retry-market-tab")
                            .outline()
                            .small()
                            .label("重试")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.load_tab(tab_copy, cx);
                            })),
                    )
                    .into_any_element();
            }
        }
        match tab {
            TabKey::Strong => self.render_limit_up(cx),
            TabKey::Promotion => self.render_promotion(cx),
            TabKey::PlateRanking => self.render_plate_ranking(cx),
            TabKey::BoardFundFlow => self.render_board_flow(cx),
            TabKey::StockRanking => self.render_stock_ranking(cx),
            TabKey::StockFundFlow => self.render_stock_flow(cx),
            TabKey::DragonTiger => self.render_dragon_tiger(cx),
            TabKey::Timeline => self.render_timeline(cx),
            TabKey::Sentiment => self.render_sentiment(cx),
            TabKey::News => self.render_news(cx),
            TabKey::Replay => self.render_replay(cx),
        }
    }

    fn render_limit_up(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let items: Vec<Value> = self
            .data
            .get(&TabKey::Strong)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(table_head(
            &[
                ("名称 / 代码", 0.0),
                ("现价", 78.),
                ("涨幅", 78.),
                ("连板", 60.),
                ("换手", 72.),
                ("总市值", 92.),
                ("炸板", 58.),
            ],
            c,
        ));
        for (idx, item) in items.iter().enumerate() {
            let symbol = s(item, "symbol").to_string();
            let name = s(item, "stock_chi_name").to_string();
            let price = num(item, "price");
            let pct = num(item, "change_percent");
            let days = num(item, "limit_up_days");
            let turnover = num(item, "turnover_ratio");
            let capital = num(item, "total_capital");
            let breaks = num(item, "break_limit_up_times");
            let reason = item
                .pointer("/surge_reason/stock_reason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            rows.push(clickable_stock_row(
                cx,
                "strong",
                idx,
                &symbol,
                &name,
                &symbol,
                vec![
                    (format::fmt_price(price), c.pct(pct), 78.),
                    (pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()), c.pct(pct), 78.),
                    (
                        days.map(|d| format!("{d:.0}板")).unwrap_or_else(|| "—".into()),
                        if days.unwrap_or(0.) >= 2. { c.up } else { c.fg },
                        60.,
                    ),
                    (
                        turnover.map(|v| format!("{v:.1}%")).unwrap_or_else(|| "—".into()),
                        c.fg,
                        72.,
                    ),
                    (format::fmt_compact(capital), c.fg, 92.),
                    (
                        breaks.map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".into()),
                        c.muted_fg,
                        58.,
                    ),
                ],
                if reason.is_empty() { None } else { Some(reason) },
            ));
        }
        if items.is_empty() {
            return empty_hint("暂无强势股数据", c);
        }
        scroll_table(rows)
    }

    fn render_promotion(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let Some(value) = self.data.get(&TabKey::Promotion).cloned() else {
            return empty_hint("暂无数据", c);
        };
        let today: Vec<Value> = value
            .get("today")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let yesterday: Vec<Value> = value
            .get("yesterday")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let yesterday_symbols: std::collections::HashSet<String> = yesterday
            .iter()
            .filter_map(|i| i.get("symbol").and_then(Value::as_str).map(normalize_symbol))
            .collect();
        let promoted: Vec<&Value> = today
            .iter()
            .filter(|item| {
                let sym = normalize_symbol(s(item, "symbol"));
                yesterday_symbols.contains(&sym)
            })
            .collect();
        let y_count = yesterday.len();
        let rate = if y_count == 0 {
            0.
        } else {
            promoted.len() as f64 / y_count as f64 * 100.
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            h_flex()
                .w_full()
                .gap(px(20.))
                .p(px(14.))
                .border_b_1()
                .border_color(c.border)
                .child(common_stat("昨日涨停", format!("{y_count}"), c.fg))
                .child(common_stat("今日晋级", format!("{}", promoted.len()), c.up))
                .child(common_stat("晋级率", format!("{rate:.1}%"), c.primary))
                .into_any_element(),
        );
        rows.push(table_head(
            &[
                ("名称 / 代码", 0.0),
                ("现价", 78.),
                ("涨幅", 78.),
                ("连板", 60.),
                ("换手", 72.),
            ],
            c,
        ));
        for (idx, item) in today.iter().enumerate() {
            let symbol = s(item, "symbol").to_string();
            let name = s(item, "stock_chi_name").to_string();
            let pct = num(item, "change_percent");
            let days = num(item, "limit_up_days");
            let is_promoted = promoted
                .iter()
                .any(|p| normalize_symbol(s(p, "symbol")) == normalize_symbol(&symbol));
            let mut data = vec![
                (format::fmt_price(num(item, "price")), c.pct(pct), 78.),
                (pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()), c.pct(pct), 78.),
                (
                    days.map(|d| format!("{d:.0}板")).unwrap_or_else(|| "—".into()),
                    c.up,
                    60.,
                ),
                (
                    num(item, "turnover_ratio")
                        .map(|v| format!("{v:.1}%"))
                        .unwrap_or_else(|| "—".into()),
                    c.fg,
                    72.,
                ),
            ];
            if is_promoted {
                data[2].1 = c.primary;
            }
            rows.push(clickable_stock_row(
                cx,
                "promo",
                idx,
                &symbol,
                &name,
                &symbol,
                data,
                if is_promoted { Some("昨日涨停晋级".into()) } else { None },
            ));
        }
        if today.is_empty() {
            return empty_hint("暂无今日涨停数据", c);
        }
        scroll_table(rows)
    }

    fn render_plate_ranking(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let selected_type = self.plate_rank_type;
        let controls = h_flex()
            .gap(px(6.))
            .p(px(12.))
            .px(px(20.))
            .children([(0u8, "全部"), (1, "概念"), (2, "行业")].into_iter().map(|(t, label)| {
                Button::new(format!("plate-type-{t}"))
                    .small()
                    .when(selected_type == t, |b| b.primary())
                    .when(selected_type != t, |b| b.ghost())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.plate_rank_type != t {
                            this.plate_rank_type = t;
                            this.data.remove(&TabKey::PlateRanking);
                            this.load_tab(TabKey::PlateRanking, cx);
                        }
                    }))
            }))
            .into_any_element();
        let Some(value) = self.data.get(&TabKey::PlateRanking).cloned() else {
            return v_flex().size_full().child(controls).child(empty_hint("暂无板块数据", c)).into_any_element();
        };
        let gainers = value.get("gainers").and_then(Value::as_array).cloned().unwrap_or_default();
        let losers = value.get("losers").and_then(Value::as_array).cloned().unwrap_or_default();
        let column = |title: &'static str, items: Vec<Value>, cx: &mut Context<Self>| -> AnyElement {
            let mut rows: Vec<AnyElement> = Vec::new();
            rows.push(
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .text_sm()
                    .font_medium()
                    .child(title)
                    .into_any_element(),
            );
            for (idx, item) in items.iter().enumerate() {
                let name = s(item, "plate_name").to_string();
                let pcp = num(item, "pcp");
                let leaders = item
                    .pointer("/top_n_stocks/items")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .take(3)
                            .filter_map(|x| x.get("stock_chi_name").and_then(Value::as_str))
                            .collect::<Vec<_>>()
                            .join("、")
                    })
                    .unwrap_or_default();
                let row_id = SharedString::from(format!("plate-{title}-{idx}"));
                rows.push(
                    h_flex()
                        .id(row_id)
                        .w_full()
                        .gap(px(8.))
                        .items_center()
                        .px(px(14.))
                        .py(px(8.))
                        .border_b_1()
                        .border_color(c.hairline)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.))
                                .child(div().text_sm().child(name))
                                .when(!leaders.is_empty(), |this| {
                                    this.child(div().text_xs().text_color(c.muted_fg).child(leaders))
                                }),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(c.pct(pcp))
                                .child(pcp.map(format::fmt_pct).unwrap_or_else(|| "—".into())),
                        )
                        .into_any_element(),
                );
            }
            if items.is_empty() {
                rows.push(empty_hint("暂无数据", c));
            }
            v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .id(SharedString::from(format!("plate-col-{title}")))
                .overflow_y_scroll()
                .border_1()
                .border_color(c.border)
                .rounded(px(8.))
                .bg(c.elevated)
                .children(rows)
                .into_any_element()
        };
        let cols = h_flex()
            .flex_1()
            .min_h_0()
            .gap(px(12.))
            .px(px(20.))
            .pb(px(16.))
            .child(column("领涨板块", gainers, cx))
            .child(column("领跌板块", losers, cx));
        v_flex().size_full().child(controls).child(cols).into_any_element()
    }

    fn render_board_flow(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let kind = self.board_flow_kind;
        let order = self.board_flow_order;
        let controls = h_flex()
            .gap(px(6.))
            .px(px(20.))
            .py(px(10.))
            .children([("industry", "行业"), ("concept", "概念")].into_iter().map(|(k, label)| {
                Button::new(format!("board-kind-{k}"))
                    .small()
                    .when(kind == k, |b| b.primary())
                    .when(kind != k, |b| b.ghost())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.board_flow_kind != k {
                            this.board_flow_kind = k;
                            this.data.remove(&TabKey::BoardFundFlow);
                            this.load_tab(TabKey::BoardFundFlow, cx);
                        }
                    }))
            }))
            .child(div().w(px(8.)))
            .children([("inflow", "主力净流入"), ("outflow", "主力净流出")].into_iter().map(|(o, label)| {
                Button::new(format!("board-order-{o}"))
                    .small()
                    .when(order == o, |b| b.primary())
                    .when(order != o, |b| b.ghost())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.board_flow_order != o {
                            this.board_flow_order = o;
                            this.data.remove(&TabKey::BoardFundFlow);
                            this.load_tab(TabKey::BoardFundFlow, cx);
                        }
                    }))
            }))
            .into_any_element();
        let items: Vec<Value> = self
            .data
            .get(&TabKey::BoardFundFlow)
            .and_then(|v| v.get("items"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut rows = vec![table_head(
            &[
                ("板块", 0.0),
                ("涨跌幅", 84.),
                ("主力净额", 100.),
                ("净占比", 78.),
                ("涨/跌", 84.),
                ("领涨股", 120.),
            ],
            c,
        )];
        for (idx, item) in items.iter().enumerate() {
            let name = s(item, "name").to_string();
            let pct = num(item, "change_percent");
            let net = num(item, "main_net");
            let ratio = num(item, "main_net_ratio");
            let rise = num(item, "rise_count").unwrap_or(0.);
            let fall = num(item, "fall_count").unwrap_or(0.);
            let leader = s(item, "leading_stock").to_string();
            let leader_pct = num(item, "leading_stock_pct");
            let row = table_row(
                format!("boardflow-{idx}"),
                c,
                Some((name, String::new(), 0.0)),
                vec![
                    (pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()), c.pct(pct), 84.),
                    (format::fmt_yuan_compact(net.unwrap_or(0.)), c.pct(net), 100.),
                    (
                        ratio.map(|r| format!("{r:.2}%")).unwrap_or_else(|| "—".into()),
                        c.pct(ratio),
                        78.,
                    ),
                    (format!("{rise:.0}/{fall:.0}"), c.muted_fg, 84.),
                    (
                        if leader.is_empty() {
                            "—".into()
                        } else {
                            format!(
                                "{leader} {}",
                                leader_pct.map(format::fmt_pct).unwrap_or_default()
                            )
                        },
                        c.pct(leader_pct),
                        120.,
                    ),
                ],
                None,
            );
            rows.push(row.into_any_element());
        }
        v_flex()
            .size_full()
            .child(controls)
            .when(items.is_empty(), |this| this.child(empty_hint("暂无板块资金数据", c)))
            .when(!items.is_empty(), |this| this.child(scroll_table(rows)))
            .into_any_element()
    }

    fn render_stock_ranking(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let order = self.stock_rank_order;
        let market = self.stock_rank_market;
        let exclude_st = self.stock_rank_exclude_st;
        let controls = h_flex()
            .w_full()
            .flex_wrap()
            .gap(px(6.))
            .px(px(20.))
            .py(px(10.))
            .items_center()
            .children([("gainers", "涨幅榜"), ("losers", "跌幅榜")].into_iter().map(|(o, label)| {
                Button::new(format!("rank-order-{o}"))
                    .small()
                    .when(order == o, |b| b.primary())
                    .when(order != o, |b| b.ghost())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.stock_rank_order != o {
                            this.stock_rank_order = o;
                            this.data.remove(&TabKey::StockRanking);
                            this.load_tab(TabKey::StockRanking, cx);
                        }
                    }))
            }))
            .child(div().w(px(8.)))
            .children(
                [("all", "全部"), ("main", "主板"), ("chinext", "创业板"), ("star", "科创板")]
                    .into_iter()
                    .map(|(m, label)| {
                        Button::new(format!("rank-market-{m}"))
                            .small()
                            .when(market == m, |b| b.primary())
                            .when(market != m, |b| b.ghost())
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.stock_rank_market != m {
                                    this.stock_rank_market = m;
                                    this.data.remove(&TabKey::StockRanking);
                                    this.load_tab(TabKey::StockRanking, cx);
                                }
                            }))
                    }),
            )
            .child(div().w(px(8.)))
            .child(
                Button::new("rank-exclude-st")
                    .small()
                    .when(exclude_st, |b| b.primary())
                    .when(!exclude_st, |b| b.ghost())
                    .label(if exclude_st { "已排除 ST" } else { "包含 ST" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.stock_rank_exclude_st = !this.stock_rank_exclude_st;
                        this.data.remove(&TabKey::StockRanking);
                        this.load_tab(TabKey::StockRanking, cx);
                    })),
            )
            .into_any_element();
        let items: Vec<Value> = self
            .data
            .get(&TabKey::StockRanking)
            .and_then(|v| v.get("items"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut rows = vec![table_head(
            &[
                ("名称 / 代码", 0.0),
                ("现价", 74.),
                ("涨跌幅", 78.),
                ("换手", 68.),
                ("总市值", 88.),
                ("流通市值", 92.),
            ],
            c,
        )];
        for (idx, item) in items.iter().enumerate() {
            let code = s(item, "symbol").to_string();
            let name = s(item, "name").to_string();
            let pct = num(item, "change_percent");
            let symbol_display = s(item, "code").to_string();
            rows.push(clickable_stock_row(
                cx,
                "rank",
                idx,
                &code,
                &name,
                &symbol_display,
                vec![
                    (format::fmt_price(num(item, "price")), c.pct(pct), 74.),
                    (pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()), c.pct(pct), 78.),
                    (
                        num(item, "turnover_rate")
                            .map(|v| format!("{v:.2}%"))
                            .unwrap_or_else(|| "—".into()),
                        c.fg,
                        68.,
                    ),
                    (format::fmt_compact(num(item, "total_market_cap")), c.fg, 88.),
                    (format::fmt_compact(num(item, "float_market_cap")), c.fg, 92.),
                ],
                None,
            ));
        }
        v_flex()
            .size_full()
            .child(controls)
            .when(items.is_empty(), |this| this.child(empty_hint("暂无排行数据", c)))
            .when(!items.is_empty(), |this| this.child(scroll_table(rows)))
            .into_any_element()
    }

    fn render_stock_flow(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let order = self.stock_flow_order;
        let controls = h_flex()
            .gap(px(6.))
            .px(px(20.))
            .py(px(10.))
            .children([("inflow", "主力净流入"), ("outflow", "主力净流出")].into_iter().map(|(o, label)| {
                Button::new(format!("flow-order-{o}"))
                    .small()
                    .when(order == o, |b| b.primary())
                    .when(order != o, |b| b.ghost())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.stock_flow_order != o {
                            this.stock_flow_order = o;
                            this.data.remove(&TabKey::StockFundFlow);
                            this.load_tab(TabKey::StockFundFlow, cx);
                        }
                    }))
            }))
            .into_any_element();
        let items: Vec<Value> = self
            .data
            .get(&TabKey::StockFundFlow)
            .and_then(|v| v.get("items"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut rows = vec![table_head(
            &[
                ("名称 / 代码", 0.0),
                ("现价", 72.),
                ("涨跌幅", 76.),
                ("主力净额", 96.),
                ("净占比", 74.),
                ("超大单", 88.),
                ("大单", 88.),
            ],
            c,
        )];
        for (idx, item) in items.iter().enumerate() {
            let code = s(item, "symbol").to_string();
            let name = s(item, "name").to_string();
            let display_code = s(item, "code").to_string();
            let pct = num(item, "change_percent");
            rows.push(clickable_stock_row(
                cx,
                "flow",
                idx,
                &code,
                &name,
                &display_code,
                vec![
                    (format::fmt_price(num(item, "price")), c.pct(pct), 72.),
                    (pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()), c.pct(pct), 76.),
                    (format::fmt_yuan_compact(num(item, "main_net").unwrap_or(0.)), c.pct(num(item, "main_net")), 96.),
                    (
                        num(item, "main_net_ratio")
                            .map(|v| format!("{v:.2}%"))
                            .unwrap_or_else(|| "—".into()),
                        c.pct(num(item, "main_net_ratio")),
                        74.,
                    ),
                    (format::fmt_yuan_compact(num(item, "super_large_net").unwrap_or(0.)), c.pct(num(item, "super_large_net")), 88.),
                    (format::fmt_yuan_compact(num(item, "large_net").unwrap_or(0.)), c.pct(num(item, "large_net")), 88.),
                ],
                None,
            ));
        }
        v_flex()
            .size_full()
            .child(controls)
            .when(items.is_empty(), |this| this.child(empty_hint("暂无个股资金数据", c)))
            .when(!items.is_empty(), |this| this.child(scroll_table(rows)))
            .into_any_element()
    }

    fn render_dragon_tiger(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let Some(value) = self.data.get(&TabKey::DragonTiger).cloned() else {
            return empty_hint("暂无龙虎榜数据", c);
        };
        let date = s(&value, "date").to_string();
        let items: Vec<Value> = value
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut rows = vec![
            h_flex()
                .w_full()
                .px(px(20.))
                .py(px(10.))
                .gap(px(8.))
                .items_center()
                .child(div().text_sm().font_medium().child("龙虎榜"))
                .when(!date.is_empty(), |this| {
                    this.child(div().text_xs().text_color(c.muted_fg).child(format!("交易日 {date}")))
                })
                .into_any_element(),
            table_head(
                &[
                    ("名称 / 代码", 0.0),
                    ("收盘", 70.),
                    ("涨跌幅", 78.),
                    ("龙虎榜净额", 100.),
                    ("成交额", 90.),
                    ("换手", 64.),
                ],
                c,
            ),
        ];
        for (idx, item) in items.iter().enumerate() {
            let name = s(item, "name").to_string();
            let code = s(item, "code").to_string();
            let trade_date = s(item, "trade_date").to_string();
            let pct = num(item, "change_rate");
            let net = num(item, "billboard_net_amt");
            let deal = num(item, "billboard_deal_amt");
            let turnover = num(item, "turnover_rate");
            let reason = s(item, "explanation").to_string();
            rows.push(clickable_stock_row(
                cx,
                "lhb",
                idx,
                &format!("{code}.{}", exchange_suffix(&code)),
                &name,
                &trade_date,
                vec![
                    (format::fmt_price(num(item, "close_price")), c.pct(pct), 70.),
                    (pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()), c.pct(pct), 78.),
                    (format::fmt_yuan_compact(net.unwrap_or(0.)), c.pct(net), 100.),
                    (format::fmt_compact(deal), c.fg, 90.),
                    (
                        turnover.map(|v| format!("{v:.2}%")).unwrap_or_else(|| "—".into()),
                        c.fg,
                        64.,
                    ),
                ],
                if reason.is_empty() { None } else { Some(reason) },
            ));
        }
        if items.is_empty() {
            return empty_hint("暂无龙虎榜数据", c);
        }
        scroll_table(rows)
    }

    fn render_timeline(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let items: Vec<Value> = self
            .data
            .get(&TabKey::Timeline)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if items.is_empty() {
            return empty_hint("暂无大盘异动", c);
        }
        let rows = v_flex()
            .w_full()
            .gap(px(0.))
            .p(px(16.))
            .children(items.iter().map(|item| {
                let title = s(item, "title").to_string();
                let created = num(item, "created_at")
                    .map(|v| format::fmt_i64_ts(v as i64))
                    .unwrap_or_else(|| "—".into());
                let kind = num(item, "bk_yi_dong_type").unwrap_or(0.);
                h_flex()
                    .w_full()
                    .gap(px(12.))
                    .py(px(8.))
                    .items_start()
                    .border_b_1()
                    .border_color(c.hairline)
                    .child(
                        div()
                            .w(px(88.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(created),
                    )
                    .child(
                        div()
                            .w(px(40.))
                            .flex_shrink_0()
                            .child(common_chip(
                                &format!("{kind:.0}"),
                                c.primary,
                                c.muted,
                            )),
                    )
                    .child(div().flex_1().min_w_0().text_sm().child(title))
            }))
            .into_any_element();
        div()
            .id("timeline-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(rows)
            .into_any_element()
    }

    fn render_sentiment(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let items: Vec<Value> = self
            .data
            .get(&TabKey::Sentiment)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let overview = self.overview.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(o) = overview {
            let temp = num(&o, "market_temperature").unwrap_or(0.);
            let bomb = num(&o, "bomb_rate").unwrap_or(0.);
            let risk = s(&o, "risk_level");
            let summary = s(&o, "decision_summary");
            rows.push(
                v_flex()
                    .w_full()
                    .gap(px(6.))
                    .p(px(14.))
                    .border_b_1()
                    .border_color(c.border)
                    .child(
                        h_flex()
                            .gap(px(16.))
                            .items_center()
                            .child(common_stat("情绪温度", format!("{temp:.1}"), c.primary))
                            .child(common_stat(
                                "炸板率",
                                format!("{:.1}%", bomb * 100.0),
                                c.warning,
                            ))
                            .child(common_stat("风险等级", risk.to_string(), c.fg)),
                    )
                    .when(!summary.is_empty(), |this| {
                        this.child(div().text_xs().text_color(c.muted_fg).child(summary.to_string()))
                    })
                    .into_any_element(),
            );
        }
        rows.push(table_head(
            &[
                ("日期", 110.),
                ("情绪温度", 100.),
                ("涨停数", 84.),
                ("炸板率", 90.),
                ("涨跌比", 90.),
            ],
            c,
        ));
        for (idx, item) in items.iter().enumerate() {
            let date = s(item, "date").to_string();
            let sentiment = num(item, "sentiment");
            let limit_up = num(item, "limit_up_count");
            let bomb = num(item, "bomb_rate");
            let ratio = num(item, "rise_ratio");
            rows.push(
                table_row(
                    format!("sentiment-{idx}"),
                    c,
                    None,
                    vec![
                        (date, c.fg, 110.),
                        (
                            sentiment.map(|v| format!("{v:.1}")).unwrap_or_else(|| "—".into()),
                            c.primary,
                            100.,
                        ),
                        (
                            limit_up.map(|v| format!("{v:.0}")).unwrap_or_else(|| "—".into()),
                            c.up,
                            84.,
                        ),
                        (
                            bomb.map(|v| format!("{:.1}%", v * 100.0)).unwrap_or_else(|| "—".into()),
                            c.warning,
                            90.,
                        ),
                        (
                            ratio.map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into()),
                            c.fg,
                            90.,
                        ),
                    ],
                    None,
                )
                .into_any_element(),
            );
        }
        if items.is_empty() {
            return empty_hint("暂无情绪数据", c);
        }
        scroll_table(rows)
    }

    fn render_news(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let items: Vec<Value> = self
            .data
            .get(&TabKey::News)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if items.is_empty() {
            return empty_hint("暂无资讯", c);
        }
        let _ = cx;
        let rows = v_flex()
            .w_full()
            .p(px(16.))
            .gap(px(10.))
            .children(items.iter().take(80).map(|item| {
                let level = s(item, "level").to_string();
                let time = item
                    .get("ctime")
                    .and_then(Value::as_i64)
                    .map(format::fmt_i64_ts)
                    .unwrap_or_else(|| "—".into());
                let title = s(item, "title").to_string();
                let brief = s(item, "brief").to_string();
                let content = s(item, "content").to_string();
                let text = if !title.is_empty() {
                    title
                } else if !brief.is_empty() {
                    brief
                } else {
                    content
                };
                let (level_color, level_bg) = match level.as_str() {
                    "A" => (c.danger, c.muted),
                    "B" => (c.warning, c.muted),
                    "C" => (c.info, c.muted),
                    _ => (c.muted_fg, c.muted),
                };
                v_flex()
                    .w_full()
                    .gap(px(4.))
                    .p(px(10.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(c.hairline)
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_center()
                            .when(!level.is_empty(), |this| {
                                this.child(common_chip(&level, level_color, level_bg))
                            })
                            .child(div().text_xs().text_color(c.muted_fg).child(time)),
                    )
                    .child(div().text_sm().child(text))
                    .into_any_element()
            }))
            .into_any_element();
        div()
            .id("news-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(rows)
            .into_any_element()
    }

    fn render_replay(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let Some(value) = self.data.get(&TabKey::Replay).cloned() else {
            return empty_hint("暂无行情回放数据", c);
        };
        let days: Vec<Value> = value
            .get("days")
            .and_then(|d| d.get("days").or(Some(d)))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut date_buttons: Vec<AnyElement> = Vec::new();
        for day in days.iter().take(30) {
            let date = if let Some(d) = day.as_str() {
                d.to_string()
            } else {
                s(day, "date").to_string()
            };
            if date.is_empty() {
                continue;
            }
            let selected = self.replay_date.as_deref() == Some(date.as_str());
            let d = date.clone();
            date_buttons.push(
                Button::new(format!("replay-day-{date}"))
                    .small()
                    .when(selected, |b| b.primary())
                    .when(!selected, |b| b.outline())
                    .label(date)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.replay_date = Some(d.clone());
                        this.load_tab(TabKey::Replay, cx);
                    }))
                    .into_any_element(),
            );
        }
        let detail = value.get("day").cloned().unwrap_or(Value::Null);
        let timeline = detail
            .get("events")
            .or_else(|| detail.get("timeline"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (idx, item) in timeline.iter().take(120).enumerate() {
            let time = item
                .get("time")
                .or_else(|| item.get("created_at"))
                .and_then(Value::as_i64)
                .map(format::fmt_i64_ts)
                .unwrap_or_else(|| "—".into());
            let title = s(item, "title")
                .to_string()
                .chars()
                .take(80)
                .collect::<String>();
            let title = if title.is_empty() {
                item.to_string().chars().take(120).collect()
            } else {
                title
            };
            rows.push(
                h_flex()
                    .w_full()
                    .id(format!("replay-ev-{idx}"))
                    .gap(px(10.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(c.hairline)
                    .child(div().w(px(90.)).text_xs().text_color(c.muted_fg).child(time))
                    .child(div().flex_1().min_w_0().text_sm().child(title))
                    .into_any_element(),
            );
        }
        v_flex()
            .size_full()
            .gap(px(10.))
            .p(px(16.))
            .child(
                v_flex()
                    .gap(px(6.))
                    .child(div().text_sm().font_medium().child("行情回放"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child("选择已采集的交易日查看当日事件"),
                    )
                    .child(h_flex().gap(px(6.)).flex_wrap().children(date_buttons)),
            )
            .when(self.replay_date.is_some(), |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(if timeline.is_empty() {
                            "当日暂无事件数据".to_string()
                        } else {
                            format!("共 {} 条事件（最多展示 120 条）", timeline.len())
                        }),
                )
            })
            .when(!rows.is_empty(), |this| {
                this.child(
                    v_flex()
                        .id("replay-events")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(rows),
                )
            })
            .into_any_element()
    }
}

impl Render for MarketView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        let has_active = self.active_stock.read(cx).stock.is_some();
        let active_index = self.active_tab.index();
        let overview = self.render_overview(cx);

        let header = v_flex()
            .w_full()
            .gap(px(8.))
            .px(px(20.))
            .pt(px(18.))
            .pb(px(8.))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().text_xl().font_semibold().child("行情"))
                    .child(
                        Button::new("refresh-market")
                            .ghost()
                            .small()
                            .icon(IconName::RefreshCw)
                            .label("刷新")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_active(cx))),
                    ),
            )
            .child(overview);

        let tabs = TabBar::new("market-tabs")
            .w_full()
            .underline()
            .selected_index(active_index)
            .on_click(cx.listener(|this, ix: &usize, _window, cx| {
                this.set_tab(TabKey::from_index(*ix), cx);
            }))
            .children(TabKey::ALL.iter().map(|tab| Tab::new().label(tab.label())));

        let body = self.render_tab_body(cx);
        let main = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(header)
            .child(div().px(px(8.)).child(tabs))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(body),
            );

        h_flex()
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
            .child(main)
            .when(has_active, |this| {
                this.child(
                    v_flex()
                        .w(px(520.))
                        .h_full()
                        .flex_shrink_0()
                        .border_l_1()
                        .border_color(c.border)
                        .child(self.detail.clone()),
                )
            })
    }
}

// ── 渲染辅助 ────────────────────────────────────────────────────────────────

fn s<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn num(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

fn common_stat(label: &'static str, value: String, color: gpui::Hsla) -> AnyElement {
    v_flex()
        .gap(px(1.))
        .child(div().text_xs().text_color(color).text_color(color).child(value))
        .child(div().text_xs().child(label))
        .into_any_element()
}

fn common_chip(text: &str, color: gpui::Hsla, bg: gpui::Hsla) -> AnyElement {
    common::chip(text.to_string(), color, bg).into_any_element()
}

fn empty_hint(text: &'static str, _c: Palette) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .child(common::empty_block(text, None, None))
        .into_any_element()
}

fn scroll_table(rows: Vec<AnyElement>) -> AnyElement {
    v_flex()
        .id("market-scroll")
        .size_full()
        .overflow_y_scroll()
        .child(v_flex().w_full().gap(px(0.)).children(rows))
        .into_any_element()
}

fn table_head(cols: &[(&str, f32)], c: Palette) -> AnyElement {
    h_flex()
        .w_full()
        .px(px(20.))
        .h(px(34.))
        .gap(px(8.))
        .items_center()
        .border_b_1()
        .border_color(c.border)
        .text_xs()
        .text_color(c.muted_fg)
        .children(cols.iter().map(|(label, width)| {
            if *width == 0.0 {
                div().flex_1().min_w_0().child(label.to_string()).into_any_element()
            } else {
                div().w(px(*width)).text_right().child(label.to_string()).into_any_element()
            }
        }))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn clickable_stock_row(
    cx: &mut Context<MarketView>,
    prefix: &'static str,
    idx: usize,
    code: &str,
    name: &str,
    code_display: &str,
    cells: Vec<(String, gpui::Hsla, f32)>,
    subtitle: Option<String>,
) -> AnyElement {
    let c = palette(cx);
    let code = code.to_string();
    let name = name.to_string();
    let click_code = code.clone();
    let click_name = name.clone();
    let row_id = SharedString::from(format!("{prefix}-row-{idx}"));
    let mut row = h_flex()
        .id(row_id)
        .w_full()
        .px(px(20.))
        .py(px(8.))
        .gap(px(8.))
        .items_center()
        .border_b_1()
        .border_color(c.hairline)
        .cursor_pointer()
        .hover(|style| style.bg(c.hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.open_stock(&click_code, &click_name, cx);
        }))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(1.))
                .child(div().text_sm().child(name))
                .child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(code_display.to_string()),
                )
                .when_some(subtitle, |this, sub| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .truncate()
                            .child(sub),
                    )
                }),
        );
    for (text, color, width) in cells {
        row = row.child(
            div()
                .w(px(width))
                .flex_shrink_0()
                .text_right()
                .text_sm()
                .text_color(color)
                .child(text),
        );
    }
    row.into_any_element()
}

fn table_row(
    id: String,
    c: Palette,
    first: Option<(String, String, f32)>,
    cells: Vec<(String, gpui::Hsla, f32)>,
    _subtitle: Option<String>,
) -> impl IntoElement {
    let mut row = h_flex()
        .id(SharedString::from(format!("trow-{id}")))
        .w_full()
        .px(px(20.))
        .py(px(8.))
        .gap(px(8.))
        .items_center()
        .border_b_1()
        .border_color(c.hairline);
    if let Some((name, code, _)) = first {
        row = row.child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_sm().child(name))
                .when(!code.is_empty(), |this| {
                    this.child(div().text_xs().text_color(c.muted_fg).child(code))
                }),
        );
    } else {
        row = row.child(div().flex_1());
    }
    for (text, color, width) in cells {
        row = row.child(
            div()
                .w(px(width))
                .flex_shrink_0()
                .text_right()
                .text_sm()
                .text_color(color)
                .child(text),
        );
    }
    row
}

fn exchange_suffix(code: &str) -> &'static str {
    let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    match digits.get(..3) {
        Some("600") | Some("601") | Some("603") | Some("605") | Some("688") => "SS",
        Some("000") | Some("001") | Some("002") | Some("003") | Some("300") | Some("301") => "SZ",
        Some("430") | Some("830") | Some("870") | Some("920") => "BJ",
        _ => "SZ",
    }
}
