//! 行情页：市场总览 + 11 个行情视图 + 右侧个股详情。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, App, ClickEvent, Context, Entity, Hsla, IntoElement, ParentElement as _,
    Render, SharedString, Styled, Subscription, WeakEntity, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _, Toggle, ToggleGroup, ToggleVariants as _},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    tab::{Tab, TabBar},
    table::{Table, TableCell, TableRow},
    v_flex, Sizable as _, StyledExt as _,
};
use gpui_kit::*;
use serde_json::Value;

use crate::backend::Backend;
use crate::format;
use crate::state::ActiveStockState;
use crate::theme::{palette, Palette};
use crate::ui::common;
use crate::ui::stock_detail::StockDetailView;
use crate::ui::streams::normalize_symbol;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TabKey {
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

    pub(crate) fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    pub(crate) fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(TabKey::Strong)
    }
}

pub struct MarketView {
    backend: Arc<Backend>,
    active_stock: Entity<ActiveStockState>,
    detail: Option<Entity<StockDetailView>>,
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
            detail: Some(detail),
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

    pub fn new_pane(
        _window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
        tab_index: usize,
    ) -> Self {
        let sub = cx.observe(&active_stock, |_, _, cx| cx.notify());
        let tab = TabKey::from_index(tab_index);
        let mut view = Self {
            backend,
            active_stock,
            detail: None,
            active_tab: tab,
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
        if tab == TabKey::Sentiment {
            view.load_overview(cx);
        }
        view.load_tab(tab, cx);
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
                    let (today, yesterday) =
                        futures::future::join(backend.limit_up(), backend.yesterday_limit_up())
                            .await;
                    (vec!["today", "yesterday"], vec![today, yesterday])
                }
                TabKey::PlateRanking => {
                    (vec!["data"], vec![backend.plate_rankings(plate_type).await])
                }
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
                TabKey::Sentiment => (vec!["data"], vec![backend.sentiment_history().await]),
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
                if tab == TabKey::Replay && view.replay_date.is_none() {
                    if let Some(date) = first_replay_day(&value) {
                        view.replay_date = Some(date);
                        view.load_tab(TabKey::Replay, cx);
                    }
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
            .child(common_stat("炸板率", format!("{:.1}%", bomb * 100.0), c.fg))
            .child(common_stat("情绪温度", format!("{temp:.1}"), c.primary))
            .child(common_stat("风险", risk.to_string(), c.warning))
            .when(!date.is_empty(), |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(date.to_string()),
                )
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
                .child(common::loading_state("加载中…", cx))
                .into_any_element();
        }
        if let Some(err) = self.errors.get(&tab).cloned() {
            if !self.data.contains_key(&tab) {
                let tab_copy = tab;
                return v_flex()
                    .p(px(24.))
                    .gap(px(8.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(c.danger)
                            .child(format!("加载失败：{err}")),
                    )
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
        if items.is_empty() {
            return empty_hint("暂无强势股数据");
        }
        let weak = cx.weak_entity();
        let mut rows: Vec<TableRow> = Vec::new();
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
            rows.push(stock_row(
                &weak,
                "strong",
                idx,
                &symbol,
                &name,
                &symbol,
                if reason.is_empty() {
                    None
                } else {
                    Some(reason)
                },
                vec![
                    (format::fmt_price(price), c.pct(pct), 78.),
                    (
                        pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                        c.pct(pct),
                        78.,
                    ),
                    (
                        days.map(|d| format!("{d:.0}板"))
                            .unwrap_or_else(|| "—".into()),
                        if days.unwrap_or(0.) >= 2. { c.up } else { c.fg },
                        60.,
                    ),
                    (
                        turnover
                            .map(|v| format!("{v:.1}%"))
                            .unwrap_or_else(|| "—".into()),
                        c.fg,
                        72.,
                    ),
                    (format::fmt_compact(capital), c.fg, 92.),
                    (
                        breaks
                            .map(|v| format!("{v:.0}"))
                            .unwrap_or_else(|| "—".into()),
                        c.muted_fg,
                        58.,
                    ),
                ],
                c,
            ));
        }
        table_view(
            "strong-table",
            &[
                ("名称 / 代码", 0.0),
                ("现价", 78.),
                ("涨幅", 78.),
                ("连板", 60.),
                ("换手", 72.),
                ("总市值", 92.),
                ("炸板", 58.),
            ],
            rows,
        )
    }

    fn render_promotion(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let Some(value) = self.data.get(&TabKey::Promotion).cloned() else {
            return empty_hint("暂无数据");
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
        let yesterday_symbols: HashSet<String> = yesterday
            .iter()
            .filter_map(|i| {
                i.get("symbol")
                    .and_then(Value::as_str)
                    .map(normalize_symbol)
            })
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
        if today.is_empty() {
            return empty_hint("暂无今日涨停数据");
        }
        let weak = cx.weak_entity();
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, item) in today.iter().enumerate() {
            let symbol = s(item, "symbol").to_string();
            let name = s(item, "stock_chi_name").to_string();
            let pct = num(item, "change_percent");
            let days = num(item, "limit_up_days");
            let is_promoted = promoted
                .iter()
                .any(|p| normalize_symbol(s(p, "symbol")) == normalize_symbol(&symbol));
            let mut day_color = c.up;
            if is_promoted {
                day_color = c.primary;
            }
            rows.push(stock_row(
                &weak,
                "promo",
                idx,
                &symbol,
                &name,
                &symbol,
                if is_promoted {
                    Some("昨日涨停晋级".into())
                } else {
                    None
                },
                vec![
                    (format::fmt_price(num(item, "price")), c.pct(pct), 78.),
                    (
                        pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                        c.pct(pct),
                        78.,
                    ),
                    (
                        days.map(|d| format!("{d:.0}板"))
                            .unwrap_or_else(|| "—".into()),
                        day_color,
                        60.,
                    ),
                    (
                        num(item, "turnover_ratio")
                            .map(|v| format!("{v:.1}%"))
                            .unwrap_or_else(|| "—".into()),
                        c.fg,
                        72.,
                    ),
                ],
                c,
            ));
        }
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .w_full()
                    .gap(px(20.))
                    .px(px(20.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(c.border)
                    .child(common_stat("昨日涨停", format!("{y_count}"), c.fg))
                    .child(common_stat("今日晋级", format!("{}", promoted.len()), c.up))
                    .child(common_stat("晋级率", format!("{rate:.1}%"), c.primary)),
            )
            .child(scroll_table(table_view(
                "promo-table",
                &[
                    ("名称 / 代码", 0.0),
                    ("现价", 78.),
                    ("涨幅", 78.),
                    ("连板", 60.),
                    ("换手", 72.),
                ],
                rows,
            )))
            .into_any_element()
    }

    fn render_plate_ranking(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let selected_type = self.plate_rank_type;
        let controls = h_flex()
            .w_full()
            .gap(px(6.))
            .px(px(20.))
            .py(px(10.))
            .child(
                ToggleGroup::new("plate-type")
                    .small()
                    .outline()
                    .segmented()
                    .single()
                    .accessibility_label("板块类型")
                    .children([(0u8, "全部"), (1, "概念"), (2, "行业")].into_iter().map(
                        |(t, label)| {
                            Toggle::new(SharedString::from(format!("plate-type-{t}")))
                                .label(label)
                                .checked(selected_type == t)
                        },
                    ))
                    .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                        if let Some(idx) = checked.iter().position(|v| *v) {
                            let t = idx as u8;
                            if this.plate_rank_type != t {
                                this.plate_rank_type = t;
                                this.data.remove(&TabKey::PlateRanking);
                                this.load_tab(TabKey::PlateRanking, cx);
                            }
                        }
                    })),
            )
            .into_any_element();
        let Some(value) = self.data.get(&TabKey::PlateRanking).cloned() else {
            return v_flex()
                .size_full()
                .child(controls)
                .child(empty_hint("暂无板块数据"))
                .into_any_element();
        };
        let gainers = value
            .get("gainers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let losers = value
            .get("losers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let column = |title: &'static str, items: Vec<Value>| -> AnyElement {
            let mut rows: Vec<AnyElement> = Vec::new();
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
                                    this.child(
                                        div().text_xs().text_color(c.muted_fg).child(leaders),
                                    )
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
                rows.push(empty_hint("暂无数据"));
            }
            v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .id(SharedString::from(format!("plate-col-{title}")))
                .overflow_y_scrollbar()
                .border_1()
                .border_color(c.border)
                .rounded(px(8.))
                .bg(c.elevated)
                .child(
                    div()
                        .px(px(14.))
                        .py(px(10.))
                        .text_sm()
                        .font_medium()
                        .child(title),
                )
                .children(rows)
                .into_any_element()
        };
        let cols = h_flex()
            .flex_1()
            .min_h_0()
            .gap(px(12.))
            .px(px(20.))
            .pb(px(16.))
            .child(column("领涨板块", gainers))
            .child(column("领跌板块", losers));
        v_flex()
            .size_full()
            .child(controls)
            .child(cols)
            .into_any_element()
    }

    fn render_board_flow(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let kind = self.board_flow_kind;
        let order = self.board_flow_order;
        let controls = h_flex()
            .w_full()
            .gap(px(8.))
            .items_center()
            .px(px(20.))
            .py(px(10.))
            .child(
                ToggleGroup::new("board-kind")
                    .small()
                    .outline()
                    .segmented()
                    .single()
                    .accessibility_label("板块类型")
                    .children([("industry", "行业"), ("concept", "概念")].into_iter().map(
                        |(k, label)| {
                            Toggle::new(SharedString::from(format!("board-kind-{k}")))
                                .label(label)
                                .checked(kind == k)
                        },
                    ))
                    .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                        if let Some(idx) = checked.iter().position(|v| *v) {
                            let next = if idx == 0 { "industry" } else { "concept" };
                            if this.board_flow_kind != next {
                                this.board_flow_kind = next;
                                this.data.remove(&TabKey::BoardFundFlow);
                                this.load_tab(TabKey::BoardFundFlow, cx);
                            }
                        }
                    })),
            )
            .child(
                ToggleGroup::new("board-order")
                    .small()
                    .outline()
                    .segmented()
                    .single()
                    .accessibility_label("资金方向")
                    .children(
                        [("inflow", "主力净流入"), ("outflow", "主力净流出")]
                            .into_iter()
                            .map(|(o, label)| {
                                Toggle::new(SharedString::from(format!("board-order-{o}")))
                                    .label(label)
                                    .checked(order == o)
                            }),
                    )
                    .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                        if let Some(idx) = checked.iter().position(|v| *v) {
                            let next = if idx == 0 { "inflow" } else { "outflow" };
                            if this.board_flow_order != next {
                                this.board_flow_order = next;
                                this.data.remove(&TabKey::BoardFundFlow);
                                this.load_tab(TabKey::BoardFundFlow, cx);
                            }
                        }
                    })),
            )
            .into_any_element();
        let items: Vec<Value> = self
            .data
            .get(&TabKey::BoardFundFlow)
            .and_then(|v| v.get("items"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let name = s(item, "name").to_string();
            let pct = num(item, "change_percent");
            let net = num(item, "main_net");
            let ratio = num(item, "main_net_ratio");
            let rise = num(item, "rise_count").unwrap_or(0.);
            let fall = num(item, "fall_count").unwrap_or(0.);
            let leader = s(item, "leading_stock").to_string();
            let leader_pct = num(item, "leading_stock_pct");
            let cells = vec![
                common::cell_stacked(name, String::new(), None, c.fg, c.muted_fg),
                common::cell_text(
                    pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                    c.pct(pct),
                    84.,
                    true,
                ),
                common::cell_text(
                    format::fmt_yuan_compact(net.unwrap_or(0.)),
                    c.pct(net),
                    100.,
                    true,
                ),
                common::cell_text(
                    ratio
                        .map(|r| format!("{r:.2}%"))
                        .unwrap_or_else(|| "—".into()),
                    c.pct(ratio),
                    78.,
                    true,
                ),
                common::cell_text(format!("{rise:.0}/{fall:.0}"), c.muted_fg, 84., true),
                common::cell_text(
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
                    true,
                ),
            ];
            rows.push(common::table_row(
                SharedString::from(format!("boardflow-{idx}")),
                c.hover,
                cells,
            ));
        }
        v_flex()
            .size_full()
            .child(controls)
            .when(items.is_empty(), |this| {
                this.child(empty_hint("暂无板块资金数据"))
            })
            .when(!items.is_empty(), |this| {
                this.child(scroll_table(table_view(
                    "board-flow-table",
                    &[
                        ("板块", 0.0),
                        ("涨跌幅", 84.),
                        ("主力净额", 100.),
                        ("净占比", 78.),
                        ("涨/跌", 84.),
                        ("领涨股", 120.),
                    ],
                    rows,
                )))
            })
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
            .gap(px(8.))
            .px(px(20.))
            .py(px(10.))
            .items_center()
            .child(
                ToggleGroup::new("rank-order")
                    .small()
                    .outline()
                    .segmented()
                    .single()
                    .accessibility_label("排行方向")
                    .children(
                        [("gainers", "涨幅榜"), ("losers", "跌幅榜")]
                            .into_iter()
                            .map(|(o, label)| {
                                Toggle::new(SharedString::from(format!("rank-order-{o}")))
                                    .label(label)
                                    .checked(order == o)
                            }),
                    )
                    .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                        if let Some(idx) = checked.iter().position(|v| *v) {
                            let next = if idx == 0 { "gainers" } else { "losers" };
                            if this.stock_rank_order != next {
                                this.stock_rank_order = next;
                                this.data.remove(&TabKey::StockRanking);
                                this.load_tab(TabKey::StockRanking, cx);
                            }
                        }
                    })),
            )
            .child(
                ToggleGroup::new("rank-market")
                    .small()
                    .outline()
                    .segmented()
                    .single()
                    .accessibility_label("市场板块")
                    .children(
                        [
                            ("all", "全部"),
                            ("main", "主板"),
                            ("chinext", "创业板"),
                            ("star", "科创板"),
                        ]
                        .into_iter()
                        .map(|(m, label)| {
                            Toggle::new(SharedString::from(format!("rank-market-{m}")))
                                .label(label)
                                .checked(market == m)
                        }),
                    )
                    .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                        if let Some(idx) = checked.iter().position(|v| *v) {
                            let next = ["all", "main", "chinext", "star"][idx];
                            if this.stock_rank_market != next {
                                this.stock_rank_market = next;
                                this.data.remove(&TabKey::StockRanking);
                                this.load_tab(TabKey::StockRanking, cx);
                            }
                        }
                    })),
            )
            .child(
                Toggle::new("rank-exclude-st")
                    .small()
                    .outline()
                    .checked(exclude_st)
                    .label(if exclude_st {
                        "已排除 ST"
                    } else {
                        "包含 ST"
                    })
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.stock_rank_exclude_st = *checked;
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
        let weak = cx.weak_entity();
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let code = s(item, "symbol").to_string();
            let name = s(item, "name").to_string();
            let pct = num(item, "change_percent");
            let symbol_display = s(item, "code").to_string();
            rows.push(stock_row(
                &weak,
                "rank",
                idx,
                &code,
                &name,
                &symbol_display,
                None,
                vec![
                    (format::fmt_price(num(item, "price")), c.pct(pct), 74.),
                    (
                        pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                        c.pct(pct),
                        78.,
                    ),
                    (
                        num(item, "turnover_rate")
                            .map(|v| format!("{v:.2}%"))
                            .unwrap_or_else(|| "—".into()),
                        c.fg,
                        68.,
                    ),
                    (
                        format::fmt_compact(num(item, "total_market_cap")),
                        c.fg,
                        88.,
                    ),
                    (
                        format::fmt_compact(num(item, "float_market_cap")),
                        c.fg,
                        92.,
                    ),
                ],
                c,
            ));
        }
        v_flex()
            .size_full()
            .child(controls)
            .when(items.is_empty(), |this| {
                this.child(empty_hint("暂无排行数据"))
            })
            .when(!items.is_empty(), |this| {
                this.child(scroll_table(table_view(
                    "stock-rank-table",
                    &[
                        ("名称 / 代码", 0.0),
                        ("现价", 74.),
                        ("涨跌幅", 78.),
                        ("换手", 68.),
                        ("总市值", 88.),
                        ("流通市值", 92.),
                    ],
                    rows,
                )))
            })
            .into_any_element()
    }

    fn render_stock_flow(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let order = self.stock_flow_order;
        let controls = h_flex()
            .w_full()
            .gap(px(8.))
            .items_center()
            .px(px(20.))
            .py(px(10.))
            .child(
                ToggleGroup::new("flow-order")
                    .small()
                    .outline()
                    .segmented()
                    .single()
                    .accessibility_label("资金方向")
                    .children(
                        [("inflow", "主力净流入"), ("outflow", "主力净流出")]
                            .into_iter()
                            .map(|(o, label)| {
                                Toggle::new(SharedString::from(format!("flow-order-{o}")))
                                    .label(label)
                                    .checked(order == o)
                            }),
                    )
                    .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                        if let Some(idx) = checked.iter().position(|v| *v) {
                            let next = if idx == 0 { "inflow" } else { "outflow" };
                            if this.stock_flow_order != next {
                                this.stock_flow_order = next;
                                this.data.remove(&TabKey::StockFundFlow);
                                this.load_tab(TabKey::StockFundFlow, cx);
                            }
                        }
                    })),
            )
            .into_any_element();
        let items: Vec<Value> = self
            .data
            .get(&TabKey::StockFundFlow)
            .and_then(|v| v.get("items"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let weak = cx.weak_entity();
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let code = s(item, "symbol").to_string();
            let name = s(item, "name").to_string();
            let display_code = s(item, "code").to_string();
            let pct = num(item, "change_percent");
            rows.push(stock_row(
                &weak,
                "flow",
                idx,
                &code,
                &name,
                &display_code,
                None,
                vec![
                    (format::fmt_price(num(item, "price")), c.pct(pct), 72.),
                    (
                        pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                        c.pct(pct),
                        76.,
                    ),
                    (
                        format::fmt_yuan_compact(num(item, "main_net").unwrap_or(0.)),
                        c.pct(num(item, "main_net")),
                        96.,
                    ),
                    (
                        num(item, "main_net_ratio")
                            .map(|v| format!("{v:.2}%"))
                            .unwrap_or_else(|| "—".into()),
                        c.pct(num(item, "main_net_ratio")),
                        74.,
                    ),
                    (
                        format::fmt_yuan_compact(num(item, "super_large_net").unwrap_or(0.)),
                        c.pct(num(item, "super_large_net")),
                        88.,
                    ),
                    (
                        format::fmt_yuan_compact(num(item, "large_net").unwrap_or(0.)),
                        c.pct(num(item, "large_net")),
                        88.,
                    ),
                ],
                c,
            ));
        }
        v_flex()
            .size_full()
            .child(controls)
            .when(items.is_empty(), |this| {
                this.child(empty_hint("暂无个股资金数据"))
            })
            .when(!items.is_empty(), |this| {
                this.child(scroll_table(table_view(
                    "stock-flow-table",
                    &[
                        ("名称 / 代码", 0.0),
                        ("现价", 72.),
                        ("涨跌幅", 76.),
                        ("主力净额", 96.),
                        ("净占比", 74.),
                        ("超大单", 88.),
                        ("大单", 88.),
                    ],
                    rows,
                )))
            })
            .into_any_element()
    }

    fn render_dragon_tiger(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let Some(value) = self.data.get(&TabKey::DragonTiger).cloned() else {
            return empty_hint("暂无龙虎榜数据");
        };
        let date = s(&value, "date").to_string();
        let items: Vec<Value> = value
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if items.is_empty() {
            return empty_hint("暂无龙虎榜数据");
        }
        let weak = cx.weak_entity();
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let name = s(item, "name").to_string();
            let code = s(item, "code").to_string();
            let trade_date = s(item, "trade_date").to_string();
            let pct = num(item, "change_rate");
            let net = num(item, "billboard_net_amt");
            let deal = num(item, "billboard_deal_amt");
            let turnover = num(item, "turnover_rate");
            let reason = s(item, "explanation").to_string();
            rows.push(stock_row(
                &weak,
                "lhb",
                idx,
                &format!("{code}.{}", exchange_suffix(&code)),
                &name,
                &trade_date,
                if reason.is_empty() {
                    None
                } else {
                    Some(reason)
                },
                vec![
                    (format::fmt_price(num(item, "close_price")), c.pct(pct), 70.),
                    (
                        pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                        c.pct(pct),
                        78.,
                    ),
                    (
                        format::fmt_yuan_compact(net.unwrap_or(0.)),
                        c.pct(net),
                        100.,
                    ),
                    (format::fmt_compact(deal), c.fg, 90.),
                    (
                        turnover
                            .map(|v| format!("{v:.2}%"))
                            .unwrap_or_else(|| "—".into()),
                        c.fg,
                        64.,
                    ),
                ],
                c,
            ));
        }
        v_flex()
            .size_full()
            .when(!date.is_empty(), |this| {
                this.child(
                    h_flex()
                        .w_full()
                        .px(px(20.))
                        .py(px(10.))
                        .gap(px(8.))
                        .items_center()
                        .child(div().text_sm().font_medium().child("龙虎榜"))
                        .child(
                            div()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child(format!("交易日 {date}")),
                        ),
                )
            })
            .child(scroll_table(table_view(
                "lhb-table",
                &[
                    ("名称 / 代码", 0.0),
                    ("收盘", 70.),
                    ("涨跌幅", 78.),
                    ("龙虎榜净额", 100.),
                    ("成交额", 90.),
                    ("换手", 64.),
                ],
                rows,
            )))
            .into_any_element()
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
            return empty_hint("暂无大盘异动");
        }
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let title = s(item, "title").to_string();
            let created = num(item, "created_at")
                .map(|v| format::fmt_i64_ts(v as i64))
                .unwrap_or_else(|| "—".into());
            let kind = num(item, "bk_yi_dong_type").unwrap_or(0.);
            let cells = vec![
                common::cell_text(created, c.muted_fg, 96., false),
                TableCell::new().w(px(54.)).child(common::chip(
                    format!("{kind:.0}"),
                    c.primary,
                    c.muted,
                )),
                common::cell_text(title, c.fg, 0., false),
            ];
            rows.push(common::table_row(
                SharedString::from(format!("timeline-{idx}")),
                c.hover,
                cells,
            ));
        }
        scroll_table(table_view(
            "timeline-table",
            &[("时间", 96.), ("类型", 54.), ("异动", 0.)],
            rows,
        ))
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
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let date = s(item, "date").to_string();
            let sentiment = num(item, "sentiment");
            let limit_up = num(item, "limit_up_count");
            let bomb = num(item, "bomb_rate");
            let ratio = num(item, "rise_ratio");
            let cells = vec![
                common::cell_text(date, c.fg, 110., false),
                common::cell_text(
                    sentiment
                        .map(|v| format!("{v:.1}"))
                        .unwrap_or_else(|| "—".into()),
                    c.primary,
                    100.,
                    true,
                ),
                common::cell_text(
                    limit_up
                        .map(|v| format!("{v:.0}"))
                        .unwrap_or_else(|| "—".into()),
                    c.up,
                    84.,
                    true,
                ),
                common::cell_text(
                    bomb.map(|v| format!("{:.1}%", v * 100.0))
                        .unwrap_or_else(|| "—".into()),
                    c.warning,
                    90.,
                    true,
                ),
                common::cell_text(
                    ratio
                        .map(|v| format!("{v:.2}"))
                        .unwrap_or_else(|| "—".into()),
                    c.fg,
                    90.,
                    true,
                ),
            ];
            rows.push(common::table_row(
                SharedString::from(format!("sentiment-{idx}")),
                c.hover,
                cells,
            ));
        }
        let mut header: Vec<AnyElement> = Vec::new();
        if let Some(o) = overview {
            let temp = num(&o, "market_temperature").unwrap_or(0.);
            let bomb = num(&o, "bomb_rate").unwrap_or(0.);
            let risk = s(&o, "risk_level");
            let summary = s(&o, "decision_summary");
            header.push(
                v_flex()
                    .w_full()
                    .gap(px(6.))
                    .px(px(20.))
                    .py(px(12.))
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
                        this.child(
                            div()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child(summary.to_string()),
                        )
                    })
                    .into_any_element(),
            );
        }
        if items.is_empty() {
            return empty_hint("暂无情绪数据");
        }
        v_flex()
            .size_full()
            .children(header)
            .child(scroll_table(table_view(
                "sentiment-table",
                &[
                    ("日期", 110.),
                    ("情绪温度", 100.),
                    ("涨停数", 84.),
                    ("炸板率", 90.),
                    ("涨跌比", 90.),
                ],
                rows,
            )))
            .into_any_element()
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
            return empty_hint("暂无资讯");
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
                GroupBox::new()
                    .outline()
                    .content_style(gpui::StyleRefinement::default().p_2())
                    .child(
                        v_flex()
                            .w_full()
                            .gap(px(4.))
                            .child(
                                h_flex()
                                    .gap(px(8.))
                                    .items_center()
                                    .when(!level.is_empty(), |this| {
                                        this.child(common::chip(
                                            level.clone(),
                                            level_color,
                                            level_bg,
                                        ))
                                    })
                                    .child(div().text_xs().text_color(c.muted_fg).child(time)),
                            )
                            .child(div().text_sm().child(text)),
                    )
                    .into_any_element()
            }))
            .into_any_element();
        div()
            .id("news-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .child(rows)
            .into_any_element()
    }

    fn render_replay(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let Some(value) = self.data.get(&TabKey::Replay).cloned() else {
            return empty_hint("暂无行情回放数据");
        };
        let days: Vec<Value> = value
            .get("days")
            .and_then(|d| d.get("days").or(Some(d)))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let dates: Vec<String> = days
            .iter()
            .take(30)
            .filter_map(|day| {
                let date = if let Some(d) = day.as_str() {
                    d.to_string()
                } else {
                    s(day, "date").to_string()
                };
                (!date.is_empty()).then_some(date)
            })
            .collect();
        let selected_idx = self
            .replay_date
            .as_ref()
            .and_then(|d| dates.iter().position(|date| date == d))
            .unwrap_or(0);
        let dates_for_click = dates.clone();
        let date_tabs = TabBar::new("replay-days")
            .small()
            .menu(true)
            .selected_index(selected_idx)
            .on_click(cx.listener(move |this, ix: &usize, _window, cx| {
                if let Some(date) = dates_for_click.get(*ix) {
                    if this.replay_date.as_deref() != Some(date.as_str()) {
                        this.replay_date = Some(date.clone());
                        this.load_tab(TabKey::Replay, cx);
                    }
                }
            }))
            .children(dates.iter().map(|date| Tab::new().label(date.clone())));
        let detail = value.get("day").cloned().unwrap_or(Value::Null);
        let timeline = detail
            .get("events")
            .or_else(|| detail.get("timeline"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut rows: Vec<TableRow> = Vec::new();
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
            let cells = vec![
                common::cell_text(time, c.muted_fg, 96., false),
                common::cell_text(title, c.fg, 0., false),
            ];
            rows.push(common::table_row(
                SharedString::from(format!("replay-ev-{idx}")),
                c.hover,
                cells,
            ));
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
                    .when(!dates.is_empty(), |this| this.child(date_tabs)),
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
                        .overflow_y_scrollbar()
                        .child(table_view(
                            "replay-table",
                            &[("时间", 96.), ("事件", 0.)],
                            rows,
                        )),
                )
            })
            .into_any_element()
    }
}

impl Render for MarketView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        if self.detail.is_none() {
            let body = self.render_tab_body(cx);
            return v_flex()
                .size_full()
                .min_h_0()
                .bg(c.bg)
                .text_color(c.fg)
                .child(body);
        }
        let detail = self.detail.clone();
        let has_active = self.active_stock.read(cx).stock.is_some() && detail.is_some();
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
            .menu(true)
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
            .when_some(detail.filter(|_| has_active), |this, detail| {
                this.child(
                    v_flex()
                        .w(px(520.))
                        .h_full()
                        .flex_shrink_0()
                        .border_l_1()
                        .border_color(c.border)
                        .child(detail),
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

fn common_stat(label: &'static str, value: String, color: Hsla) -> AnyElement {
    v_flex()
        .gap(px(1.))
        .child(div().text_xs().text_color(color).child(value))
        .child(div().text_xs().child(label))
        .into_any_element()
}

fn empty_hint(text: &'static str) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .child(common::empty_block(text, None, None))
        .into_any_element()
}

fn table_view(id: &'static str, cols: &[(&str, f32)], rows: Vec<TableRow>) -> AnyElement {
    Table::new()
        .id(id)
        .child(common::table_header(cols))
        .child(common::table_body(rows))
        .into_any_element()
}

fn scroll_table(child: AnyElement) -> AnyElement {
    div()
        .id("market-scroll")
        .w_full()
        .flex_1()
        .min_h_0()
        .overflow_y_scrollbar()
        .child(child)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn stock_row(
    weak: &WeakEntity<MarketView>,
    prefix: &'static str,
    idx: usize,
    code: &str,
    name: &str,
    code_display: &str,
    subtitle: Option<String>,
    cells: Vec<(String, Hsla, f32)>,
    c: Palette,
) -> TableRow {
    let code = code.to_string();
    let name = name.to_string();
    let make_handler = || {
        let weak = weak.clone();
        let code = code.clone();
        let name = name.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            if let Some(view) = weak.upgrade() {
                view.update(cx, |this, cx| this.open_stock(&code, &name, cx));
            }
        }
    };
    let first_content = v_flex()
        .min_w_0()
        .gap(px(1.))
        .child(div().text_sm().child(name.clone()))
        .child(
            div()
                .text_xs()
                .text_color(c.muted_fg)
                .child(code_display.to_string()),
        )
        .when_some(subtitle, |this, sub| {
            this.child(div().text_xs().text_color(c.muted_fg).truncate().child(sub))
        });
    let mut table_cells = vec![common::cell_clickable(
        SharedString::from(format!("{prefix}-{idx}-name")),
        first_content,
        0.0,
        false,
        make_handler(),
    )];
    for (col, (text, color, width)) in cells.into_iter().enumerate() {
        table_cells.push(common::cell_clickable(
            SharedString::from(format!("{prefix}-{idx}-c{col}")),
            div().text_sm().text_color(color).child(text),
            width,
            true,
            make_handler(),
        ));
    }
    common::table_row(
        SharedString::from(format!("{prefix}-row-{idx}")),
        c.hover,
        table_cells,
    )
}

fn first_replay_day(value: &Value) -> Option<String> {
    let days = value
        .get("days")
        .and_then(|d| d.get("days").or(Some(d)))
        .and_then(Value::as_array)?;
    for day in days {
        let date = if let Some(d) = day.as_str() {
            d.to_string()
        } else {
            s(day, "date").to_string()
        };
        if !date.is_empty() {
            return Some(date);
        }
    }
    None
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
