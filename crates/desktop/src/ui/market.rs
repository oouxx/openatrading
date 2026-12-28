//! 行情页：市场总览 + 11 个行情视图 + 右侧个股详情。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, App, ClickEvent, Context, Entity, Hsla, IntoElement, ParentElement as _,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled, Subscription,
    WeakEntity, Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{
        Button, ButtonVariants as _, DropdownButton, Toggle, ToggleGroup, ToggleVariants as _,
    },
    calendar::Date as PickerDate,
    chart::LineChart,
    checkbox::Checkbox,
    date_picker::{DatePicker, DatePickerEvent, DatePickerState},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::PopupMenuItem,
    scroll::ScrollableElement as _,
    slider::{Slider, SliderEvent, SliderState},
    tab::{Tab, TabBar},
    table::{TableCell, TableRow},
    tooltip::Tooltip,
    v_flex, Disableable as _, Sizable as _, StyledExt as _,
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
use crate::ui::table_cols;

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

    pub(crate) fn key(self) -> &'static str {
        match self {
            TabKey::Strong => "strong",
            TabKey::Promotion => "promotion",
            TabKey::PlateRanking => "plate-ranking",
            TabKey::BoardFundFlow => "board-fund-flow",
            TabKey::StockRanking => "stock-ranking",
            TabKey::StockFundFlow => "stock-fund-flow",
            TabKey::DragonTiger => "dragon-tiger",
            TabKey::Timeline => "timeline",
            TabKey::Sentiment => "sentiment",
            TabKey::News => "news",
            TabKey::Replay => "replay",
        }
    }

    pub(crate) fn from_key(value: &str) -> Self {
        match value {
            "promotion" => TabKey::Promotion,
            "plate-ranking" => TabKey::PlateRanking,
            "board-fund-flow" => TabKey::BoardFundFlow,
            "stock-ranking" => TabKey::StockRanking,
            "stock-fund-flow" => TabKey::StockFundFlow,
            "dragon-tiger" => TabKey::DragonTiger,
            "timeline" => TabKey::Timeline,
            "sentiment" => TabKey::Sentiment,
            "news" => TabKey::News,
            "replay" => TabKey::Replay,
            _ => TabKey::Strong,
        }
    }

    /// 各行情视图的自动刷新间隔（仅列表视图）。
    fn poll_interval(self) -> Option<Duration> {
        match self {
            TabKey::Strong => Some(Duration::from_secs(15)),
            TabKey::Promotion => Some(Duration::from_secs(30)),
            TabKey::PlateRanking => Some(Duration::from_secs(30)),
            TabKey::BoardFundFlow => Some(Duration::from_secs(120)),
            TabKey::StockRanking => Some(Duration::from_secs(10)),
            TabKey::StockFundFlow => Some(Duration::from_secs(120)),
            TabKey::Timeline => Some(Duration::from_secs(30)),
            TabKey::Sentiment => Some(Duration::from_secs(60)),
            TabKey::News => Some(Duration::from_secs(30)),
            TabKey::Replay => Some(Duration::from_secs(60)),
            TabKey::DragonTiger => None,
        }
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
    /// 上次成功发起/完成当前页签请求的时间，用于自动轮询。
    last_loaded_at: Instant,
    /// 轻量刷新（保留分页/滚动位置）是否进行中。
    soft_refreshing: bool,
    strong_pool: &'static str,
    plate_rank_type: u8,
    board_flow_kind: &'static str,
    board_flow_order: &'static str,
    stock_rank_order: &'static str,
    stock_rank_market: &'static str,
    stock_rank_exclude_st: bool,
    stock_rank_loading_more: bool,
    stock_rank_scroll: ScrollHandle,
    stock_flow_order: &'static str,
    replay_date: Option<String>,
    replay_cursor: i32,
    replay_playing: bool,
    replay_speed: i32,
    replay_direction: &'static str,
    replay_min_pct: f64,
    replay_selected: Option<i64>,
    replay_show_all_plates: bool,
    replay_visible_count: usize,
    replay_gen: u64,
    replay_slider: Entity<SliderState>,
    replay_refreshing: bool,
    replay_refresh_error: Option<String>,
    promotion_hide_st: bool,
    promotion_status: &'static str,
    promotion_board: u8,
    promotion_selected_board: Option<u8>,
    dragon_date: Option<String>,
    dragon_date_picker: Entity<DatePickerState>,
    dragon_picker_sync: Option<String>,
    dragon_search_input: Entity<InputState>,
    dragon_search_text: String,
    dragon_dept: Option<String>,
    stock_flow_selected: Option<Value>,
    stock_flow_detail: Option<Value>,
    stock_flow_detail_loading: bool,
    stock_flow_detail_error: Option<String>,
    stock_flow_detail_gen: u64,
    news_loading_more: bool,
    news_exhausted: bool,
    news_scroll: ScrollHandle,
    plate_detail_code: Option<String>,
    plate_detail_name: String,
    plate_detail: Option<Value>,
    plate_detail_loading: bool,
    plate_detail_error: Option<String>,
    plate_detail_gen: u64,
    dragon_detail: Option<Value>,
    dragon_buy_seats: Vec<Value>,
    dragon_sell_seats: Vec<Value>,
    dragon_seats_loading: bool,
    dragon_seats_error: Option<String>,
    dragon_seat_date: Option<String>,
    dragon_seat_gen: u64,
    _subs: Vec<Subscription>,
}

impl MarketView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
        detail: Entity<StockDetailView>,
    ) -> Self {
        let initial_tab = TabKey::from_key(&crate::prefs::UiPrefs::load().market_tab);
        let sub = cx.observe(&active_stock, |_, _, cx| cx.notify());
        let replay_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(240.0)
                .step(1.0)
                .default_value(240.0)
        });
        let slider_sub = cx.subscribe(&replay_slider, |this, _, event: &SliderEvent, cx| {
            let value = match event {
                SliderEvent::Change(v) | SliderEvent::Release(v) => v.start(),
            };
            let next = (value.round() as i32).clamp(0, 240);
            if this.replay_cursor != next {
                this.replay_cursor = next;
                this.replay_playing = false;
                this.replay_gen = this.replay_gen.wrapping_add(1);
                cx.notify();
            }
        });
        let dragon_date_picker = cx.new(|cx| {
            DatePickerState::new(window, cx)
                .date_format("%Y-%m-%d")
                .first_day_of_week(jiff::civil::Weekday::Monday)
        });
        let dragon_picker_sub = Self::subscribe_dragon_date_picker(&dragon_date_picker, window, cx);
        let dragon_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("名称或代码…"));
        let dragon_search_sub = cx.subscribe_in(
            &dragon_search_input,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.dragon_search_text = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let mut view = Self {
            backend,
            active_stock,
            detail: Some(detail),
            active_tab: initial_tab,
            overview: None,
            overview_error: None,
            data: HashMap::new(),
            errors: HashMap::new(),
            loading: None,
            gen: 0,
            last_loaded_at: Instant::now(),
            soft_refreshing: false,
            strong_pool: "limit-up",
            plate_rank_type: 0,
            board_flow_kind: "industry",
            board_flow_order: "inflow",
            stock_rank_order: "gainers",
            stock_rank_market: "all",
            stock_rank_exclude_st: false,
            stock_rank_loading_more: false,
            stock_rank_scroll: ScrollHandle::new(),
            stock_flow_order: "inflow",
            replay_date: None,
            replay_cursor: 240,
            replay_playing: false,
            replay_speed: 5,
            replay_direction: "all",
            replay_min_pct: 2.0,
            replay_selected: None,
            replay_show_all_plates: false,
            replay_visible_count: 80,
            replay_gen: 0,
            replay_slider,
            replay_refreshing: false,
            replay_refresh_error: None,
            promotion_hide_st: true,
            promotion_status: "all",
            promotion_board: 0,
            promotion_selected_board: None,
            dragon_date: None,
            dragon_date_picker,
            dragon_picker_sync: None,
            dragon_search_input,
            dragon_search_text: String::new(),
            dragon_dept: None,
            stock_flow_selected: None,
            stock_flow_detail: None,
            stock_flow_detail_loading: false,
            stock_flow_detail_error: None,
            stock_flow_detail_gen: 0,
            news_loading_more: false,
            news_exhausted: false,
            news_scroll: ScrollHandle::new(),
            plate_detail_code: None,
            plate_detail_name: String::new(),
            plate_detail: None,
            plate_detail_loading: false,
            plate_detail_error: None,
            plate_detail_gen: 0,
            dragon_detail: None,
            dragon_buy_seats: Vec::new(),
            dragon_sell_seats: Vec::new(),
            dragon_seats_loading: false,
            dragon_seats_error: None,
            dragon_seat_date: None,
            dragon_seat_gen: 0,
            _subs: vec![sub, slider_sub, dragon_picker_sub, dragon_search_sub],
        };
        view.load_overview(cx);
        view.load_tab(initial_tab, cx);
        view
    }

    pub fn new_pane(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
        tab_index: usize,
    ) -> Self {
        let sub = cx.observe(&active_stock, |_, _, cx| cx.notify());
        let replay_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(240.0)
                .step(1.0)
                .default_value(240.0)
        });
        let slider_sub = cx.subscribe(&replay_slider, |this, _, event: &SliderEvent, cx| {
            let value = match event {
                SliderEvent::Change(v) | SliderEvent::Release(v) => v.start(),
            };
            let next = (value.round() as i32).clamp(0, 240);
            if this.replay_cursor != next {
                this.replay_cursor = next;
                this.replay_playing = false;
                this.replay_gen = this.replay_gen.wrapping_add(1);
                cx.notify();
            }
        });
        let dragon_date_picker = cx.new(|cx| {
            DatePickerState::new(window, cx)
                .date_format("%Y-%m-%d")
                .first_day_of_week(jiff::civil::Weekday::Monday)
        });
        let dragon_picker_sub = Self::subscribe_dragon_date_picker(&dragon_date_picker, window, cx);
        let dragon_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("名称或代码…"));
        let dragon_search_sub = cx.subscribe_in(
            &dragon_search_input,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.dragon_search_text = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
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
            last_loaded_at: Instant::now(),
            soft_refreshing: false,
            strong_pool: "limit-up",
            plate_rank_type: 0,
            board_flow_kind: "industry",
            board_flow_order: "inflow",
            stock_rank_order: "gainers",
            stock_rank_market: "all",
            stock_rank_exclude_st: false,
            stock_rank_loading_more: false,
            stock_rank_scroll: ScrollHandle::new(),
            stock_flow_order: "inflow",
            replay_date: None,
            replay_cursor: 240,
            replay_playing: false,
            replay_speed: 5,
            replay_direction: "all",
            replay_min_pct: 2.0,
            replay_selected: None,
            replay_show_all_plates: false,
            replay_visible_count: 80,
            replay_gen: 0,
            replay_slider,
            replay_refreshing: false,
            replay_refresh_error: None,
            promotion_hide_st: true,
            promotion_status: "all",
            promotion_board: 0,
            promotion_selected_board: None,
            dragon_date: None,
            dragon_date_picker,
            dragon_picker_sync: None,
            dragon_search_input,
            dragon_search_text: String::new(),
            dragon_dept: None,
            stock_flow_selected: None,
            stock_flow_detail: None,
            stock_flow_detail_loading: false,
            stock_flow_detail_error: None,
            stock_flow_detail_gen: 0,
            news_loading_more: false,
            news_exhausted: false,
            news_scroll: ScrollHandle::new(),
            plate_detail_code: None,
            plate_detail_name: String::new(),
            plate_detail: None,
            plate_detail_loading: false,
            plate_detail_error: None,
            plate_detail_gen: 0,
            dragon_detail: None,
            dragon_buy_seats: Vec::new(),
            dragon_sell_seats: Vec::new(),
            dragon_seats_loading: false,
            dragon_seats_error: None,
            dragon_seat_date: None,
            dragon_seat_gen: 0,
            _subs: vec![sub, slider_sub, dragon_picker_sub, dragon_search_sub],
        };
        if tab == TabKey::Sentiment {
            view.load_overview(cx);
        }
        view.load_tab(tab, cx);
        view
    }

    fn subscribe_dragon_date_picker(
        picker: &Entity<DatePickerState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            picker,
            window,
            |this, _, event: &DatePickerEvent, _window, cx| {
                let DatePickerEvent::Change(datetime) = event;
                if let Some(date) = datetime.format("%Y-%m-%d") {
                    this.select_dragon_date(date.to_string(), cx);
                }
            },
        )
    }

    fn select_dragon_date(&mut self, date: String, cx: &mut Context<Self>) {
        self.dragon_date = Some(date);
        self.dragon_picker_sync = None;
        self.dragon_dept = None;
        self.dragon_detail = None;
        self.data.remove(&TabKey::DragonTiger);
        self.errors.remove(&TabKey::DragonTiger);
        self.load_tab(TabKey::DragonTiger, cx);
    }

    fn set_dragon_picker_date(
        &self,
        date: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = date
            .and_then(parse_picker_date)
            .map_or(PickerDate::Single(None), PickerDate::from);
        self.dragon_date_picker.update(cx, |state, cx| {
            state.set_date(value, window, cx);
        });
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
        let changed = self.active_tab != tab;
        self.active_tab = tab;
        if changed && self.detail.is_some() {
            let mut prefs = crate::prefs::UiPrefs::load();
            prefs.market_tab = tab.key().to_string();
            prefs.save();
        }
        if tab == TabKey::Sentiment && self.overview.is_none() {
            self.load_overview(cx);
        }
        if !self.data.contains_key(&tab) {
            self.load_tab(tab, cx);
        }
        cx.notify();
    }

    /// Esc 退出当前面板里的下一层页面（龙虎榜详情 / 个股资金流详情 / 板块详情）。
    pub(crate) fn escape_back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.dragon_detail.is_some() {
            self.dragon_detail = None;
            self.dragon_buy_seats.clear();
            self.dragon_sell_seats.clear();
            self.dragon_seats_error = None;
            cx.notify();
            return true;
        }
        if self.stock_flow_selected.is_some() {
            self.close_stock_flow_detail(cx);
            return true;
        }
        if self.plate_detail_code.is_some() {
            self.plate_detail_code = None;
            self.plate_detail = None;
            self.plate_detail_loading = false;
            self.plate_detail_error = None;
            cx.notify();
            return true;
        }
        false
    }

    pub(crate) fn refresh_active(&mut self, cx: &mut Context<Self>) {
        self.load_overview(cx);
        let tab = self.active_tab;
        self.load_tab(tab, cx);
        cx.notify();
    }

    /// 供外壳定时器调用：按查询间隔自动刷新当前可见页签。
    pub(crate) fn poll_refresh(&mut self, cx: &mut Context<Self>) {
        if self.soft_refreshing || self.loading == Some(self.active_tab) {
            return;
        }
        let Some(interval) = self.active_tab.poll_interval() else {
            return;
        };
        if self.last_loaded_at.elapsed() < interval {
            return;
        }
        if self.stock_rank_loading_more || self.news_loading_more {
            return;
        }
        // 正在看下一层页面时只刷新底层列表。
        match self.active_tab {
            TabKey::News => self.soft_refresh_news(cx),
            TabKey::StockRanking => self.soft_refresh_stock_ranking(cx),
            TabKey::Sentiment => {
                self.load_overview(cx);
                self.load_tab(TabKey::Sentiment, cx);
            }
            TabKey::Replay => {
                if !self.replay_refreshing {
                    self.load_tab(TabKey::Replay, cx);
                }
            }
            tab => self.load_tab(tab, cx),
        }
    }

    fn soft_refresh_news(&mut self, cx: &mut Context<Self>) {
        self.soft_refreshing = true;
        self.last_loaded_at = Instant::now();
        let backend = self.backend.clone();
        let gen = self.gen;
        cx.spawn(async move |this, cx| {
            let res = backend.telegraph().await;
            let _ = this.update(cx, |view, cx| {
                if view.gen == gen {
                    if let Ok(value) = res {
                        let incoming = value.as_array().cloned().unwrap_or_default();
                        if !incoming.is_empty() {
                            if let Some(existing) = view
                                .data
                                .get_mut(&TabKey::News)
                                .and_then(Value::as_array_mut)
                            {
                                let existing_ids: HashSet<i64> = existing
                                    .iter()
                                    .filter_map(|item| item.get("id").and_then(Value::as_i64))
                                    .collect();
                                let mut fresh: Vec<Value> = incoming
                                    .into_iter()
                                    .filter(|item| {
                                        item.get("id")
                                            .and_then(Value::as_i64)
                                            .map_or(true, |id| !existing_ids.contains(&id))
                                    })
                                    .collect();
                                if !fresh.is_empty() {
                                    fresh.append(existing);
                                    *existing = fresh;
                                }
                            }
                        }
                    }
                }
                view.soft_refreshing = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn soft_refresh_stock_ranking(&mut self, cx: &mut Context<Self>) {
        let loaded = self
            .data
            .get(&TabKey::StockRanking)
            .and_then(|v| v.get("items"))
            .and_then(Value::as_array)
            .map_or(30, Vec::len);
        let limit = loaded.clamp(30, 500);
        self.soft_refreshing = true;
        self.last_loaded_at = Instant::now();
        let backend = self.backend.clone();
        let order = self.stock_rank_order.to_string();
        let market = self.stock_rank_market.to_string();
        let exclude_st = self.stock_rank_exclude_st;
        let gen = self.gen;
        cx.spawn(async move |this, cx| {
            let res = backend
                .stock_rankings(order, market, exclude_st, 0, limit)
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.gen == gen && view.active_tab == TabKey::StockRanking {
                    if let Ok(value) = res {
                        if let Some(existing) = view.data.get_mut(&TabKey::StockRanking) {
                            if let Some(obj) = existing.as_object_mut() {
                                if let Some(items) = value.get("items") {
                                    obj.insert("items".into(), items.clone());
                                }
                                if let Some(next) = value.get("next_offset") {
                                    obj.insert("next_offset".into(), next.clone());
                                }
                                if let Some(stale) = value.get("stale") {
                                    obj.insert("stale".into(), stale.clone());
                                }
                                if let Some(generated) = value.get("generated_at") {
                                    obj.insert("generated_at".into(), generated.clone());
                                }
                            }
                        }
                    }
                }
                view.soft_refreshing = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn load_tab(&mut self, tab: TabKey, cx: &mut Context<Self>) {
        self.gen = self.gen.wrapping_add(1);
        let gen = self.gen;
        self.stock_rank_loading_more = false;
        if tab == TabKey::StockRanking {
            self.stock_rank_scroll
                .set_offset(gpui::point(px(0.), px(0.)));
        }
        if tab == TabKey::News {
            self.news_loading_more = false;
            self.news_exhausted = false;
            self.news_scroll.set_offset(gpui::point(px(0.), px(0.)));
        }
        let backend = self.backend.clone();
        self.loading = Some(tab);
        self.errors.remove(&tab);
        let strong_pool = self.strong_pool;
        let plate_type = self.plate_rank_type;
        let board_kind = self.board_flow_kind.to_string();
        let board_order = self.board_flow_order.to_string();
        let rank_order = self.stock_rank_order.to_string();
        let rank_market = self.stock_rank_market.to_string();
        let exclude_st = self.stock_rank_exclude_st;
        let flow_order = self.stock_flow_order.to_string();
        let replay_date = self.replay_date.clone();
        let dragon_date = self.dragon_date.clone();
        cx.spawn(async move |this, cx| {
            let (names, results): (Vec<&'static str>, Vec<Result<Value, String>>) = match tab {
                TabKey::Strong => (
                    vec!["data"],
                    vec![if strong_pool == "super" {
                        backend.super_stock().await
                    } else {
                        backend.limit_up().await
                    }],
                ),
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
                    vec![backend.board_fund_flow(board_kind, board_order, 30).await],
                ),
                TabKey::StockRanking => (
                    vec!["data"],
                    vec![
                        backend
                            .stock_rankings(rank_order, rank_market, exclude_st, 0, 30)
                            .await,
                    ],
                ),
                TabKey::StockFundFlow => (
                    vec!["data"],
                    vec![backend.stock_fund_flow(flow_order, 30).await],
                ),
                TabKey::DragonTiger => (
                    vec!["data"],
                    vec![backend.dragon_tiger_detail_for(dragon_date).await],
                ),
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
                    for (name, res) in names.into_iter().zip(results) {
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
                if tab == TabKey::DragonTiger {
                    if let Some(date) = value.get("date").and_then(Value::as_str) {
                        view.dragon_picker_sync = Some(date.to_string());
                    }
                }
                if !value.is_null() {
                    view.data.insert(tab, value);
                }
                view.last_loaded_at = Instant::now();
                view.soft_refreshing = false;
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

    fn open_plate_detail(&mut self, code: String, name: String, cx: &mut Context<Self>) {
        self.plate_detail_code = Some(code.clone());
        self.plate_detail_name = name;
        self.plate_detail = None;
        self.plate_detail_loading = true;
        self.plate_detail_error = None;
        self.plate_detail_gen = self.plate_detail_gen.wrapping_add(1);
        let gen = self.plate_detail_gen;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.plate_detail(code).await;
            let _ = this.update(cx, |view, cx| {
                if view.plate_detail_gen != gen {
                    return;
                }
                view.plate_detail_loading = false;
                match res {
                    Ok(value) => {
                        view.plate_detail = Some(value);
                        view.plate_detail_error = None;
                    }
                    Err(e) => view.plate_detail_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_dragon_detail(&mut self, item: Value, cx: &mut Context<Self>) {
        let code = s(&item, "code").to_string();
        let date = s(&item, "trade_date").chars().take(10).collect::<String>();
        self.dragon_detail = Some(item);
        self.dragon_buy_seats.clear();
        self.dragon_sell_seats.clear();
        self.dragon_seats_error = None;
        self.load_dragon_seats(code, date, cx);
        cx.notify();
    }

    fn load_dragon_seats(&mut self, code: String, date: String, cx: &mut Context<Self>) {
        self.dragon_seat_date = Some(date.clone());
        self.dragon_buy_seats.clear();
        self.dragon_sell_seats.clear();
        self.dragon_seats_loading = true;
        self.dragon_seats_error = None;
        self.dragon_seat_gen = self.dragon_seat_gen.wrapping_add(1);
        let gen = self.dragon_seat_gen;
        let query_date: String = date.chars().filter(|c| *c != '-').take(8).collect();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let (buy, sell) = futures::future::join(
                backend.dragon_tiger_stock_seat(code.clone(), query_date.clone(), "buy".into()),
                backend.dragon_tiger_stock_seat(code, query_date, "sell".into()),
            )
            .await;
            let _ = this.update(cx, |view, cx| {
                if view.dragon_seat_gen != gen {
                    return;
                }
                view.dragon_seats_loading = false;
                let mut errors = Vec::new();
                match buy {
                    Ok(Value::Array(items)) => view.dragon_buy_seats = items,
                    Ok(_) => {}
                    Err(e) => errors.push(e),
                }
                match sell {
                    Ok(Value::Array(items)) => view.dragon_sell_seats = items,
                    Ok(_) => {}
                    Err(e) => errors.push(e),
                }
                if !errors.is_empty() {
                    view.dragon_seats_error = Some(errors.join("；"));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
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
            .child(common_stat("上涨", format!("{rise:.0}"), c.up, c.muted_fg))
            .child(common_stat(
                "下跌",
                format!("{fall:.0}"),
                c.down,
                c.muted_fg,
            ))
            .child(common_stat(
                "涨停",
                format!("{limit_up:.0}"),
                c.up,
                c.muted_fg,
            ))
            .child(common_stat(
                "跌停",
                format!("{limit_down:.0}"),
                c.down,
                c.muted_fg,
            ))
            .child(common_stat(
                "炸板率",
                format!("{:.1}%", bomb * 100.0),
                c.fg,
                c.muted_fg,
            ))
            .child(common_stat(
                "情绪温度",
                format!("{temp:.1}"),
                c.primary,
                c.muted_fg,
            ))
            .child(common_stat("风险", risk.to_string(), c.warning, c.muted_fg))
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
        let pool = self.strong_pool;
        let cols = common::TableCols::new(
            "strong-table",
            &[
                ("名称", 0.0),
                ("代码", 64.),
                ("现价", 78.),
                ("涨幅", 78.),
                ("连板", 60.),
                ("换手", 72.),
                ("总市值", 92.),
                ("炸板", 58.),
            ],
        );
        let controls = h_flex()
            .w_full()
            .gap(px(8.))
            .items_center()
            .flex_wrap()
            .px(px(12.))
            .py(px(6.))
            .child(
                ToggleGroup::new("strong-pool")
                    .small()
                    .outline()
                    .segmented()
                    .single()
                    .accessibility_label("股票池类型")
                    .children(
                        [("limit-up", "涨停股"), ("super", "强势股")]
                            .into_iter()
                            .map(|(value, label)| {
                                Toggle::new(SharedString::from(format!("strong-pool-{value}")))
                                    .label(label)
                                    .checked(pool == value)
                            }),
                    )
                    .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                        if let Some(idx) = checked.iter().position(|v| *v) {
                            let next = if idx == 0 { "limit-up" } else { "super" };
                            if this.strong_pool != next {
                                this.strong_pool = next;
                                this.data.remove(&TabKey::Strong);
                                this.load_tab(TabKey::Strong, cx);
                            }
                        }
                    })),
            )
            .into_any_element();
        let items: Vec<Value> = self
            .data
            .get(&TabKey::Strong)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if items.is_empty() {
            return v_flex()
                .size_full()
                .child(controls)
                .child(empty_hint(if pool == "super" {
                    "暂无强势股数据"
                } else {
                    "暂无涨停股数据"
                }))
                .into_any_element();
        }
        let weak = cx.weak_entity();
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let symbol = s(item, "symbol").to_string();
            let name = s(item, "stock_chi_name").to_string();
            let price = num(item, "price");
            let pct = num(item, "change_percent").map(|v| v * 100.0);
            let days = num(item, "limit_up_days");
            let turnover = num(item, "turnover_ratio").map(|v| v * 100.0);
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
                cols.w(1),
                vec![
                    (format::fmt_price(price), c.pct(pct), cols.w(2)),
                    (
                        pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                        c.pct(pct),
                        cols.w(3),
                    ),
                    (
                        days.map(|d| format!("{d:.0}板"))
                            .unwrap_or_else(|| "—".into()),
                        if days.unwrap_or(0.) >= 2. { c.up } else { c.fg },
                        cols.w(4),
                    ),
                    (
                        turnover
                            .map(|v| format!("{v:.1}%"))
                            .unwrap_or_else(|| "—".into()),
                        c.fg,
                        cols.w(5),
                    ),
                    (format::fmt_compact(capital), c.fg, cols.w(6)),
                    (
                        breaks
                            .map(|v| format!("{v:.0}"))
                            .unwrap_or_else(|| "—".into()),
                        c.muted_fg,
                        cols.w(7),
                    ),
                ],
                c,
            ));
        }
        v_flex()
            .size_full()
            .child(controls)
            .child(scroll_table("strong-table", cols.view(c, rows, weak)))
            .into_any_element()
    }

    fn render_promotion(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
        if today.is_empty() {
            if let Some(err) = self.errors.get(&TabKey::Promotion).cloned() {
                return v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .p(px(24.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(c.danger)
                            .child(format!("涨停数据加载失败：{err}")),
                    )
                    .child(
                        Button::new("retry-promotion")
                            .outline()
                            .small()
                            .label("重试")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_tab(TabKey::Promotion, cx);
                            })),
                    )
                    .into_any_element();
            }
            return empty_hint("今日暂无涨停数据");
        }
        let has_yesterday = !yesterday.is_empty();
        let all_items = build_promotion_items(&today, &yesterday);
        if all_items.is_empty() {
            return empty_hint("今日暂无涨停数据");
        }
        let st_count = all_items
            .iter()
            .filter(|item| promotion_is_st(&item.name))
            .count();
        let non_st: Vec<PromotionItem> = if self.promotion_hide_st {
            all_items
                .iter()
                .filter(|item| !promotion_is_st(&item.name))
                .cloned()
                .collect()
        } else {
            all_items.clone()
        };
        let status_filtered: Vec<PromotionItem> = non_st
            .iter()
            .filter(|item| self.promotion_status == "all" || item.status == self.promotion_status)
            .cloned()
            .collect();
        let board_matches = |item: &PromotionItem| -> bool {
            match self.promotion_board {
                0 => true,
                4 => item.yesterday_days >= 4,
                board => item.yesterday_days == board,
            }
        };
        let ladder_items: Vec<PromotionItem> = status_filtered
            .iter()
            .filter(|item| item.status != "first" && board_matches(item))
            .cloned()
            .collect();
        let ladder = build_promotion_ladder(&ladder_items);
        let mut first_board: Vec<PromotionItem> = status_filtered
            .iter()
            .filter(|item| item.status == "first")
            .cloned()
            .collect();
        first_board.sort_by(|a, b| b.capital.unwrap_or(0.).total_cmp(&a.capital.unwrap_or(0.)));
        let visible_count: usize =
            ladder.iter().map(|row| row.details.len()).sum::<usize>() + first_board.len();
        let filtered_promoted = ladder_items
            .iter()
            .filter(|item| item.status == "promoted")
            .count();
        let filtered_rate = if ladder_items.is_empty() {
            None
        } else {
            Some(filtered_promoted as f64 / ladder_items.len() as f64)
        };

        let promoted_count = non_st
            .iter()
            .filter(|item| item.status == "promoted")
            .count();
        let broken_count = non_st.iter().filter(|item| item.status == "broken").count();
        let first_count = non_st.iter().filter(|item| item.status == "first").count();
        let today_total = promoted_count + first_count;
        let yesterday_total = promoted_count + broken_count;
        let overall_rate =
            (yesterday_total > 0).then(|| promoted_count as f64 / yesterday_total as f64);
        let ladder_all = build_promotion_ladder(&non_st);
        let find_row = |days: u8| ladder_all.iter().find(|row| row.yesterday_days == days);
        let l1 = find_row(1);
        let l2 = find_row(2);
        let l3_promoted: usize = ladder_all
            .iter()
            .filter(|row| row.yesterday_days >= 3)
            .map(|row| row.promoted_count)
            .sum();
        let l3_total: usize = ladder_all
            .iter()
            .filter(|row| row.yesterday_days >= 3)
            .map(|row| row.yesterday_count)
            .sum();
        let l3_rate = (l3_total > 0).then(|| l3_promoted as f64 / l3_total as f64);
        let rate_color = |rate: Option<f64>| -> Hsla {
            match rate {
                Some(value) if value >= 0.5 => c.up,
                Some(_) => c.warning,
                None => c.muted_fg,
            }
        };

        let mut content: Vec<AnyElement> = Vec::new();
        if !has_yesterday {
            let partial_err = self.errors.get(&TabKey::Promotion).cloned();
            let mut banner = h_flex()
                .w_full()
                .gap(px(8.))
                .items_center()
                .px(px(10.))
                .py(px(6.))
                .rounded(px(6.))
                .border_1()
                .border_color(c.warning)
                .bg(c.muted)
                .child(
                    div()
                        .text_xs()
                        .text_color(c.warning)
                        .child(if partial_err.is_some() {
                            "昨日涨停数据刷新失败，晋级/断板统计可能不完整"
                        } else {
                            "未获取到昨日涨停列表，断板数据可能缺失"
                        }),
                );
            if partial_err.is_some() {
                banner = banner.child(
                    Button::new("retry-promotion-yesterday")
                        .outline()
                        .xsmall()
                        .label("重试")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load_tab(TabKey::Promotion, cx);
                        })),
                );
            }
            content.push(banner.into_any_element());
        }

        let stat_cards = h_flex()
            .w_full()
            .flex_wrap()
            .gap(px(8.))
            .child(promotion_stat_card(
                "今日涨停",
                format!("{today_total}"),
                format!("晋级 {promoted_count} + 新进 {first_count}"),
                c.primary,
                c,
            ))
            .child(promotion_stat_card(
                "1→2 晋级率",
                promotion_format_rate(l1.map(|row| row.rate())),
                format!(
                    "{}/{}",
                    l1.map(|row| row.promoted_count).unwrap_or(0),
                    l1.map(|row| row.yesterday_count).unwrap_or(0)
                ),
                rate_color(l1.map(|row| row.rate())),
                c,
            ))
            .child(promotion_stat_card(
                "2→3 晋级率",
                promotion_format_rate(l2.map(|row| row.rate())),
                format!(
                    "{}/{}",
                    l2.map(|row| row.promoted_count).unwrap_or(0),
                    l2.map(|row| row.yesterday_count).unwrap_or(0)
                ),
                rate_color(l2.map(|row| row.rate())),
                c,
            ))
            .child(promotion_stat_card(
                "3→4+ 晋级率",
                promotion_format_rate(l3_rate),
                format!("{l3_promoted}/{l3_total}"),
                rate_color(l3_rate),
                c,
            ))
            .child(promotion_stat_card(
                "整体晋级率",
                promotion_format_rate(overall_rate),
                format!("{promoted_count}/{yesterday_total}"),
                rate_color(overall_rate),
                c,
            ))
            .child(promotion_stat_card(
                "断板 / 新进",
                format!("{broken_count} / {first_count}"),
                if yesterday_total > 0 {
                    format!(
                        "断板率 {:.1}%",
                        broken_count as f64 / yesterday_total as f64 * 100.
                    )
                } else {
                    "断板率 —".into()
                },
                c.primary,
                c,
            ));
        content.push(stat_cards.into_any_element());

        let hide_label = if self.promotion_hide_st && st_count > 0 {
            format!("隐藏ST · {st_count}只")
        } else {
            "隐藏ST".to_string()
        };
        let status_filter = self.promotion_status;
        let board_filter = self.promotion_board;
        let filters = v_flex()
            .w_full()
            .gap(px(8.))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(12.))
                    .items_center()
                    .flex_wrap()
                    .child(
                        Checkbox::new("promo-hide-st")
                            .label(SharedString::from(hide_label))
                            .checked(self.promotion_hide_st)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.promotion_hide_st = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        ToggleGroup::new("promo-status")
                            .small()
                            .outline()
                            .segmented()
                            .single()
                            .accessibility_label("晋级状态筛选")
                            .children(
                                [
                                    ("all", "全部"),
                                    ("promoted", "晋级"),
                                    ("broken", "断板"),
                                    ("first", "新进"),
                                ]
                                .into_iter()
                                .map(|(value, label)| {
                                    Toggle::new(format!("promo-status-{value}"))
                                        .label(label)
                                        .checked(status_filter == value)
                                }),
                            )
                            .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    this.promotion_status =
                                        ["all", "promoted", "broken", "first"][idx];
                                    if this.promotion_status == "first" {
                                        this.promotion_board = 0;
                                    }
                                    this.promotion_selected_board = None;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(format!("显示 {visible_count} 只")),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_center()
                    .flex_wrap()
                    .child(div().text_xs().text_color(c.muted_fg).child("昨日板级"))
                    .child(
                        ToggleGroup::new("promo-board")
                            .small()
                            .outline()
                            .segmented()
                            .single()
                            .accessibility_label("昨日连板筛选")
                            .children(
                                [
                                    (0_u8, "全部"),
                                    (1, "1板"),
                                    (2, "2板"),
                                    (3, "3板"),
                                    (4, "4板+"),
                                ]
                                .into_iter()
                                .map(|(value, label)| {
                                    Toggle::new(format!("promo-board-{value}"))
                                        .label(label)
                                        .checked(board_filter == value)
                                }),
                            )
                            .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    this.promotion_board = [0, 1, 2, 3, 4][idx];
                                    if this.promotion_board != 0 && this.promotion_status == "first"
                                    {
                                        this.promotion_status = "all";
                                    }
                                    this.promotion_selected_board = None;
                                    cx.notify();
                                }
                            })),
                    )
                    .when(board_filter != 0, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child("仅作用于连板梯队"),
                        )
                    })
                    .when(status_filter != "all" || board_filter != 0, |this| {
                        this.child(
                            Button::new("promo-clear-filters")
                                .ghost()
                                .xsmall()
                                .label("清除筛选")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.promotion_status = "all";
                                    this.promotion_board = 0;
                                    this.promotion_selected_board = None;
                                    cx.notify();
                                })),
                        )
                    }),
            );
        content.push(filters.into_any_element());

        if visible_count == 0 {
            content.push(
                v_flex()
                    .w_full()
                    .items_center()
                    .py(px(24.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.surface)
                    .child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child("当前筛选下无数据"),
                    )
                    .into_any_element(),
            );
        } else {
            let weak = cx.weak_entity();
            let ladder_cols = common::TableCols::new(
                "promo-ladder-table",
                &[
                    ("名称", 0.),
                    ("代码", 64.),
                    ("昨板→今板", 104.),
                    ("换手率", 70.),
                    ("流通市值", 86.),
                    ("状态", 54.),
                ],
            );
            let first_cols = common::TableCols::new(
                "promo-first-table",
                &[
                    ("名称", 0.),
                    ("代码", 64.),
                    ("现价", 72.),
                    ("涨跌幅", 76.),
                    ("换手率", 70.),
                    ("流通市值", 86.),
                    ("板块", 0.),
                ],
            );
            if !ladder.is_empty() {
                let mut ladder_rows: Vec<AnyElement> = Vec::new();
                for row in &ladder {
                    let days = row.yesterday_days;
                    let expanded = self.promotion_selected_board == Some(days);
                    let rate = row.rate();
                    let rate_color = rate_color(Some(rate));
                    let bar_color = if rate >= 0.5 { c.up } else { c.warning };
                    let mut card = v_flex()
                        .w_full()
                        .border_b_1()
                        .border_color(c.hairline)
                        .child(
                            h_flex()
                                .id(SharedString::from(format!("promo-ladder-{days}")))
                                .w_full()
                                .gap(px(8.))
                                .items_center()
                                .flex_wrap()
                                .px(px(12.))
                                .py(px(8.))
                                .cursor_pointer()
                                .hover(|style| style.bg(c.hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.promotion_selected_board =
                                        if this.promotion_selected_board == Some(days) {
                                            None
                                        } else {
                                            Some(days)
                                        };
                                    cx.notify();
                                }))
                                .child(common::chip(format!("昨{days}板"), c.secondary_fg, c.muted))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(c.muted_fg)
                                        .child(format!("{}只", row.yesterday_count)),
                                )
                                .child(div().text_xs().text_color(c.muted_fg).child("→"))
                                .child(common::chip(
                                    format!("今{}板", days + 1),
                                    c.primary,
                                    c.muted,
                                ))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(c.primary)
                                        .child(format!("{}只", row.promoted_count)),
                                )
                                .child(div().text_xs().text_color(c.muted_fg).child("晋级率"))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(rate_color)
                                        .child(promotion_format_rate(Some(rate))),
                                )
                                .child(div().flex_1())
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(c.muted_fg)
                                        .child(format!("断板 {}只", row.broken_count)),
                                ),
                        )
                        .child(
                            div().w_full().px(px(12.)).pb(px(8.)).child(
                                div().w_full().h(px(4.)).rounded(px(2.)).bg(c.muted).child(
                                    div()
                                        .h(px(4.))
                                        .rounded(px(2.))
                                        .w(gpui::relative(rate as f32))
                                        .bg(bar_color),
                                ),
                            ),
                        );
                    if expanded {
                        let mut detail_rows: Vec<TableRow> = Vec::new();
                        for (idx, item) in row.details.iter().enumerate() {
                            let pct_color = if item.status == "promoted" {
                                c.up
                            } else {
                                c.muted_fg
                            };
                            let board_text = if item.status == "promoted" {
                                format!("{}板 → {}板", item.yesterday_days, item.today_days)
                            } else {
                                format!("{}板 → 断板", item.yesterday_days)
                            };
                            let status_text = if item.status == "promoted" {
                                "晋级"
                            } else {
                                "断板"
                            };
                            detail_rows.push(stock_row(
                                &weak,
                                "promo-ladder",
                                idx,
                                &item.symbol,
                                &item.name,
                                &item.symbol,
                                None,
                                ladder_cols.w(1),
                                vec![
                                    (board_text, pct_color, ladder_cols.w(2)),
                                    (
                                        item.turnover
                                            .map(|v| format!("{v:.2}%"))
                                            .unwrap_or_else(|| "—".into()),
                                        c.fg,
                                        ladder_cols.w(3),
                                    ),
                                    (format::fmt_compact(item.capital), c.fg, ladder_cols.w(4)),
                                    (status_text.into(), pct_color, ladder_cols.w(5)),
                                ],
                                c,
                            ));
                        }
                        card = card.child(
                            div().w_full().px(px(8.)).pb(px(6.)).child(ladder_cols.view(
                                c,
                                detail_rows,
                                weak.clone(),
                            )),
                        );
                    }
                    ladder_rows.push(card.into_any_element());
                }
                content.push(
                    v_flex()
                        .w_full()
                        .gap(px(6.))
                        .child(
                            h_flex()
                                .w_full()
                                .gap(px(8.))
                                .items_baseline()
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_medium()
                                        .text_color(c.fg)
                                        .child("连板晋级梯队"),
                                )
                                .child(div().text_xs().text_color(c.muted_fg).child(format!(
                                    "昨 {} 只 → 今 {filtered_promoted} 只 · 综合晋级率 {}",
                                    ladder_items.len(),
                                    promotion_format_rate(filtered_rate)
                                ))),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(c.border)
                                .bg(c.surface)
                                .children(ladder_rows),
                        )
                        .into_any_element(),
                );
            } else if board_filter != 0 && !first_board.is_empty() {
                content.push(
                    v_flex()
                        .w_full()
                        .items_center()
                        .py(px(14.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(c.border)
                        .bg(c.surface)
                        .child(
                            div()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child("该板级暂无连板数据"),
                        )
                        .into_any_element(),
                );
            }
            if !first_board.is_empty() {
                let mut rows: Vec<TableRow> = Vec::new();
                for (idx, item) in first_board.iter().enumerate() {
                    let pct_color = c.pct(item.pct);
                    rows.push(stock_row(
                        &weak,
                        "promo-first",
                        idx,
                        &item.symbol,
                        &item.name,
                        &item.symbol,
                        None,
                        first_cols.w(1),
                        vec![
                            (format::fmt_price(item.price), c.fg, first_cols.w(2)),
                            (
                                item.pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                                pct_color,
                                first_cols.w(3),
                            ),
                            (
                                item.turnover
                                    .map(|v| format!("{v:.2}%"))
                                    .unwrap_or_else(|| "—".into()),
                                c.fg,
                                first_cols.w(4),
                            ),
                            (format::fmt_compact(item.capital), c.fg, first_cols.w(5)),
                            (
                                if item.reason.is_empty() {
                                    "—".into()
                                } else {
                                    item.reason.clone()
                                },
                                c.muted_fg,
                                first_cols.w(6),
                            ),
                        ],
                        c,
                    ));
                }
                content.push(
                    v_flex()
                        .w_full()
                        .gap(px(6.))
                        .child(
                            h_flex()
                                .w_full()
                                .gap(px(8.))
                                .items_baseline()
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_medium()
                                        .text_color(c.fg)
                                        .child("首板新进"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(c.muted_fg)
                                        .child(format!("共 {} 只", first_board.len())),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(c.muted_fg)
                                        .child("按流通市值排序"),
                                ),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(c.border)
                                .bg(c.surface)
                                .child(first_cols.view(c, rows, weak.clone())),
                        )
                        .into_any_element(),
                );
            }
        }

        div()
            .id("promotion-scroll")
            .size_full()
            .overflow_scrollbar()
            .child(v_flex().w_full().p(px(12.)).gap(px(8.)).children(content))
            .into_any_element()
    }

    fn toggle_replay_play(&mut self, cx: &mut Context<Self>) {
        if self.replay_playing {
            self.replay_playing = false;
            self.replay_gen = self.replay_gen.wrapping_add(1);
            cx.notify();
            return;
        }
        if self.replay_cursor >= 240 {
            self.replay_cursor = 0;
        }
        self.replay_playing = true;
        self.replay_gen = self.replay_gen.wrapping_add(1);
        let gen = self.replay_gen;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(220))
                .await;
            let keep = this
                .update(cx, |view, cx| {
                    if view.replay_gen != gen || !view.replay_playing {
                        return false;
                    }
                    let next = (view.replay_cursor + view.replay_speed).min(240);
                    view.replay_cursor = next;
                    if next >= 240 {
                        view.replay_playing = false;
                    }
                    cx.notify();
                    view.replay_playing
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    fn replay_step(&mut self, delta: i32, cx: &mut Context<Self>) {
        self.replay_playing = false;
        self.replay_gen = self.replay_gen.wrapping_add(1);
        self.replay_cursor = (self.replay_cursor + delta).clamp(0, 240);
        cx.notify();
    }

    fn replay_jump(&mut self, minute: i32, selected: Option<i64>, cx: &mut Context<Self>) {
        self.replay_playing = false;
        self.replay_gen = self.replay_gen.wrapping_add(1);
        self.replay_cursor = minute.clamp(0, 240);
        self.replay_selected = selected;
        cx.notify();
    }

    fn set_replay_date(&mut self, date: String, cx: &mut Context<Self>) {
        if self.replay_date.as_deref() == Some(date.as_str()) {
            return;
        }
        self.replay_date = Some(date);
        self.replay_cursor = 240;
        self.replay_selected = None;
        self.replay_playing = false;
        self.replay_gen = self.replay_gen.wrapping_add(1);
        self.replay_visible_count = 80;
        self.replay_refresh_error = None;
        self.data.remove(&TabKey::Replay);
        self.load_tab(TabKey::Replay, cx);
        cx.notify();
    }

    fn refresh_replay(&mut self, cx: &mut Context<Self>) {
        if self.replay_refreshing {
            return;
        }
        let Some(date) = self.replay_date.clone() else {
            return;
        };
        self.replay_refreshing = true;
        self.replay_refresh_error = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.refresh_replay_day(date).await;
            let _ = this.update(cx, |view, cx| {
                view.replay_refreshing = false;
                match res {
                    Ok(_) => {
                        view.data.remove(&TabKey::Replay);
                        view.load_tab(TabKey::Replay, cx);
                    }
                    Err(e) => {
                        view.replay_refresh_error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn render_plate_ranking(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        if self.plate_detail_code.is_some() {
            return self.render_plate_detail(cx);
        }
        let selected_type = self.plate_rank_type;
        let controls = h_flex()
            .w_full()
            .gap(px(6.))
            .px(px(12.))
            .py(px(6.))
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
                                this.plate_detail_code = None;
                                this.plate_detail = None;
                                this.data.remove(&TabKey::PlateRanking);
                                this.load_tab(TabKey::PlateRanking, cx);
                            }
                        }
                    })),
            )
            .child(div().flex_1())
            .child(data_freshness(self.data.get(&TabKey::PlateRanking), c))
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
        let weak_plate = cx.weak_entity();
        let column = |title: &'static str, items: Vec<Value>| -> AnyElement {
            let mut rows: Vec<AnyElement> = Vec::new();
            for (idx, item) in items.iter().enumerate() {
                let name = s(item, "plate_name").to_string();
                let plate_code = item
                    .get("plate_code")
                    .or_else(|| item.get("code"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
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
                let weak_click = weak_plate.clone();
                let code_click = plate_code.clone();
                let name_click = name.clone();
                rows.push(
                    h_flex()
                        .id(row_id)
                        .w_full()
                        .gap(px(8.))
                        .items_center()
                        .px(px(10.))
                        .py(px(5.))
                        .border_b_1()
                        .border_color(c.hairline)
                        .cursor_pointer()
                        .hover(|style| style.bg(c.hover))
                        .on_click(move |_, _, cx| {
                            if let Some(view) = weak_click.upgrade() {
                                let code = code_click.clone();
                                let name = name_click.clone();
                                view.update(cx, |this, cx| {
                                    this.open_plate_detail(code, name, cx);
                                });
                            }
                        })
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.))
                                .child(div().min_w_0().truncate().text_sm().child(name))
                                .when(!leaders.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .text_color(c.muted_fg)
                                            .child(leaders),
                                    )
                                }),
                        )
                        .child(
                            div().text_sm().text_color(c.pct(pcp)).child(
                                pcp.map(|v| format::fmt_pct(v * 100.0))
                                    .unwrap_or_else(|| "—".into()),
                            ),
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
                // id 要给到 `Scrollable` 上（写在它前面那个 id 是底层 div 的，会被内容节点
                // 顶掉）。两个列在同一处调用 `overflow_y_scrollbar`，默认的调用点 id 相同，
                // 不给显式 id 就会共用一个滚动句柄——滚一个另一列跟着动。
                .overflow_y_scrollbar()
                .id(SharedString::from(format!("plate-col-{title}")))
                .border_1()
                .border_color(c.border)
                .rounded(px(8.))
                .bg(c.elevated)
                .child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .text_xs()
                        .font_medium()
                        .child(title),
                )
                .children(rows)
                .into_any_element()
        };
        let cols = h_flex()
            .flex_1()
            .min_h_0()
            .gap(px(8.))
            .px(px(12.))
            .pb(px(12.))
            .child(column("领涨板块", gainers))
            .child(column("领跌板块", losers));
        v_flex()
            .size_full()
            .child(controls)
            .child(cols)
            .into_any_element()
    }

    fn render_plate_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let code = self.plate_detail_code.clone().unwrap_or_default();
        let name = self.plate_detail_name.clone();
        let mut header = h_flex()
            .w_full()
            .gap(px(8.))
            .items_center()
            .px(px(12.))
            .py(px(6.))
            .child(
                Button::new("plate-detail-back")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronLeft)
                    .label("返回板块排行")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.plate_detail_code = None;
                        this.plate_detail = None;
                        this.plate_detail_loading = false;
                        this.plate_detail_error = None;
                        cx.notify();
                    })),
            )
            .child(div().text_sm().font_medium().child(name));
        if self.plate_detail_loading {
            return v_flex()
                .size_full()
                .child(header)
                .child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .child(common::loading_state("加载板块成分股…", cx)),
                )
                .into_any_element();
        }
        if let Some(err) = self.plate_detail_error.clone() {
            let retry_name = self.plate_detail_name.clone();
            return v_flex()
                .size_full()
                .child(header)
                .child(
                    v_flex()
                        .flex_1()
                        .p(px(12.))
                        .gap(px(8.))
                        .child(
                            div()
                                .text_sm()
                                .text_color(c.danger)
                                .child(format!("板块成分股加载失败：{err}")),
                        )
                        .child(
                            Button::new("retry-plate-detail")
                                .outline()
                                .small()
                                .label("重试")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_plate_detail(code.clone(), retry_name.clone(), cx);
                                })),
                        ),
                )
                .into_any_element();
        }
        let stocks: Vec<Value> = self
            .plate_detail
            .as_ref()
            .and_then(|v| v.get("stocks"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        header = header.child(
            div()
                .text_xs()
                .text_color(c.muted_fg)
                .child(format!("{} 只成分股", stocks.len())),
        );
        if stocks.is_empty() {
            return v_flex()
                .size_full()
                .child(header)
                .child(empty_hint("暂无成分股数据"))
                .into_any_element();
        }
        let weak = cx.weak_entity();
        let cols = common::TableCols::new(
            "plate-detail-table",
            &[
                ("名称", 0.0),
                ("代码", 64.),
                ("最新价", 76.),
                ("涨跌幅", 78.),
                ("换手", 68.),
                ("总市值", 88.),
                ("流通市值", 92.),
            ],
        );
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, item) in stocks.iter().enumerate() {
            let symbol = s(item, "symbol").to_string();
            let name = s(item, "name").to_string();
            let pct = num(item, "px_change_rate");
            rows.push(stock_row(
                &weak,
                "plate-stock",
                idx,
                &symbol,
                &name,
                &symbol,
                None,
                cols.w(1),
                vec![
                    (
                        format::fmt_price(num(item, "last_px")),
                        c.pct(pct),
                        cols.w(2),
                    ),
                    (
                        pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                        c.pct(pct),
                        cols.w(3),
                    ),
                    (
                        num(item, "turnover_ratio")
                            .map(|v| format!("{v:.2}%"))
                            .unwrap_or_else(|| "—".into()),
                        c.fg,
                        cols.w(4),
                    ),
                    (
                        format::fmt_compact(num(item, "market_value")),
                        c.fg,
                        cols.w(5),
                    ),
                    (
                        format::fmt_compact(num(item, "circulation_value")),
                        c.fg,
                        cols.w(6),
                    ),
                ],
                c,
            ));
        }
        v_flex()
            .size_full()
            .child(header)
            .child(scroll_table("plate-detail-table", cols.view(c, rows, weak)))
            .into_any_element()
    }

    fn render_board_flow(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let cols = common::TableCols::new(
            "board-flow-table",
            &[
                ("板块", 0.0),
                ("涨跌幅", 84.),
                ("主力净额", 100.),
                ("净占比", 78.),
                ("涨/跌", 84.),
                ("领涨股", 220.),
            ],
        );
        let kind = self.board_flow_kind;
        let order = self.board_flow_order;
        let controls = h_flex()
            .w_full()
            .gap(px(8.))
            .items_center()
            .px(px(12.))
            .py(px(6.))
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
            .child(div().flex_1())
            .child(data_freshness(self.data.get(&TabKey::BoardFundFlow), c))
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
                    cols.w(1),
                    true,
                ),
                common::cell_text(
                    format::fmt_yuan_compact(net.unwrap_or(0.)),
                    c.pct(net),
                    cols.w(2),
                    true,
                ),
                common::cell_text(
                    ratio
                        .map(|r| format!("{r:.2}%"))
                        .unwrap_or_else(|| "—".into()),
                    c.pct(ratio),
                    cols.w(3),
                    true,
                ),
                common::cell_text(format!("{rise:.0}/{fall:.0}"), c.muted_fg, cols.w(4), true),
                common::cell_box(cols.w(5)).child(
                    div()
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .text_right()
                        .text_xs()
                        .text_color(c.pct(leader_pct))
                        .child(if leader.is_empty() {
                            "—".to_string()
                        } else {
                            format!(
                                "{leader} {}",
                                leader_pct.map(format::fmt_pct).unwrap_or_default()
                            )
                        }),
                ),
            ];
            rows.push(common::table_row(
                SharedString::from(format!("boardflow-{idx}")),
                c.hover,
                cells,
            ));
        }
        let table = cols.view(c, rows, cx.weak_entity());
        v_flex()
            .size_full()
            .child(controls)
            .when(items.is_empty(), |this| {
                this.child(empty_hint("暂无板块资金数据"))
            })
            .when(!items.is_empty(), |this| {
                this.child(scroll_table("board-flow-table", table))
            })
            .into_any_element()
    }

    fn maybe_load_more_stock_ranking(&mut self, cx: &mut Context<Self>) {
        if scroll_near_bottom(&self.stock_rank_scroll) {
            self.load_more_stock_ranking(cx);
        }
    }

    fn maybe_load_more_news(&mut self, cx: &mut Context<Self>) {
        if scroll_near_bottom(&self.news_scroll) {
            self.load_more_news(cx);
        }
    }

    fn load_more_stock_ranking(&mut self, cx: &mut Context<Self>) {
        if self.stock_rank_loading_more {
            return;
        }
        let Some(next_offset) = self
            .data
            .get(&TabKey::StockRanking)
            .and_then(|v| v.get("next_offset"))
            .and_then(Value::as_u64)
            .map(|v| v as usize)
        else {
            return;
        };
        self.stock_rank_loading_more = true;
        let backend = self.backend.clone();
        let order = self.stock_rank_order.to_string();
        let market = self.stock_rank_market.to_string();
        let exclude_st = self.stock_rank_exclude_st;
        cx.spawn(async move |this, cx| {
            let order_for_sort = order.clone();
            let res = backend
                .stock_rankings(order, market, exclude_st, next_offset, 100)
                .await;
            let _ = this.update(cx, |view, cx| {
                view.stock_rank_loading_more = false;
                if let Ok(value) = res {
                    let new_items = value
                        .get("items")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if let Some(existing) = view.data.get_mut(&TabKey::StockRanking) {
                        if let Some(obj) = existing.as_object_mut() {
                            if let Some(items) = obj.get_mut("items").and_then(Value::as_array_mut)
                            {
                                items.extend(new_items);
                                dedup_and_sort_stock_ranking(items, &order_for_sort);
                            }
                            obj.insert(
                                "next_offset".into(),
                                value.get("next_offset").cloned().unwrap_or(Value::Null),
                            );
                            obj.insert(
                                "stale".into(),
                                value.get("stale").cloned().unwrap_or(Value::Bool(false)),
                            );
                            if let Some(generated) = value.get("generated_at") {
                                obj.insert("generated_at".into(), generated.clone());
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn render_stock_ranking(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let cols = common::TableCols::new(
            "stock-rank-table",
            &[
                ("名称", 0.0),
                ("代码", 64.),
                ("现价", 74.),
                ("涨跌幅", 78.),
                ("换手", 68.),
                ("总市值", 88.),
                ("流通市值", 92.),
            ],
        );
        let order = self.stock_rank_order;
        let market = self.stock_rank_market;
        let exclude_st = self.stock_rank_exclude_st;
        let controls = h_flex()
            .w_full()
            .flex_wrap()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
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
            .child(div().flex_1())
            .child(data_freshness(self.data.get(&TabKey::StockRanking), c))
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
                cols.w(1),
                vec![
                    (format::fmt_price(num(item, "price")), c.pct(pct), cols.w(2)),
                    (
                        pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                        c.pct(pct),
                        cols.w(3),
                    ),
                    (
                        num(item, "turnover_rate")
                            .map(|v| format!("{v:.2}%"))
                            .unwrap_or_else(|| "—".into()),
                        c.fg,
                        cols.w(4),
                    ),
                    (
                        format::fmt_compact(num(item, "total_market_cap")),
                        c.fg,
                        cols.w(5),
                    ),
                    (
                        format::fmt_compact(num(item, "float_market_cap")),
                        c.fg,
                        cols.w(6),
                    ),
                ],
                c,
            ));
        }
        let table = cols.view(c, rows, weak);
        let next_offset = self
            .data
            .get(&TabKey::StockRanking)
            .and_then(|v| v.get("next_offset"))
            .and_then(Value::as_u64);
        let loading_more = self.stock_rank_loading_more;
        v_flex()
            .size_full()
            .child(controls)
            .when(items.is_empty(), |this| {
                this.child(empty_hint("暂无排行数据"))
            })
            .when(!items.is_empty(), |this| {
                let footer_text = if loading_more {
                    "加载中…"
                } else if next_offset.is_some() {
                    "向下滚动加载更多"
                } else {
                    "已加载全部"
                };
                this.child(
                    div()
                        .id("stock-rank-scroll")
                        .relative()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .track_scroll(&self.stock_rank_scroll)
                        .overflow_y_scroll()
                        .on_scroll(cx.listener(|this, _, _, cx| {
                            this.maybe_load_more_stock_ranking(cx);
                        }))
                        .child(
                            v_flex().w_full().child(table).child(
                                h_flex()
                                    .w_full()
                                    .justify_center()
                                    .py(px(6.))
                                    .text_xs()
                                    .text_color(c.muted_fg)
                                    .child(footer_text),
                            ),
                        )
                        .vertical_scrollbar(&self.stock_rank_scroll),
                )
            })
            .into_any_element()
    }

    fn open_stock_flow_detail(&mut self, item: Value, cx: &mut Context<Self>) {
        self.stock_flow_selected = Some(item.clone());
        self.stock_flow_detail = None;
        self.stock_flow_detail_loading = true;
        self.stock_flow_detail_error = None;
        self.stock_flow_detail_gen = self.stock_flow_detail_gen.wrapping_add(1);
        let gen = self.stock_flow_detail_gen;
        let symbol = {
            let sym = s(&item, "symbol");
            if sym.is_empty() {
                s(&item, "code").to_string()
            } else {
                sym.to_string()
            }
        };
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.stock_fund_flow_detail(symbol).await;
            let _ = this.update(cx, |view, cx| {
                if view.stock_flow_detail_gen != gen {
                    return;
                }
                view.stock_flow_detail_loading = false;
                match res {
                    Ok(value) => {
                        view.stock_flow_detail = Some(value);
                        view.stock_flow_detail_error = None;
                    }
                    Err(e) => {
                        view.stock_flow_detail = None;
                        view.stock_flow_detail_error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn close_stock_flow_detail(&mut self, cx: &mut Context<Self>) {
        self.stock_flow_selected = None;
        self.stock_flow_detail = None;
        self.stock_flow_detail_loading = false;
        self.stock_flow_detail_error = None;
        self.stock_flow_detail_gen = self.stock_flow_detail_gen.wrapping_add(1);
        cx.notify();
    }

    fn render_stock_flow_detail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let Some(item) = self.stock_flow_selected.clone() else {
            return empty_hint("暂无个股资金数据");
        };
        let name = s(&item, "name").to_string();
        let code = s(&item, "code").to_string();
        let symbol = {
            let sym = s(&item, "symbol");
            if sym.is_empty() {
                code.clone()
            } else {
                sym.to_string()
            }
        };
        let pct = num(&item, "change_percent");
        let main_net = num(&item, "main_net");
        let ratio = num(&item, "main_net_ratio");
        let mut header = h_flex()
            .w_full()
            .gap(px(8.))
            .items_center()
            .flex_wrap()
            .child(
                Button::new("flow-detail-back")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronLeft)
                    .label("返回个股资金流")
                    .on_click(cx.listener(|this, _, _, cx| this.close_stock_flow_detail(cx))),
            )
            .child(
                Button::new("flow-detail-stock")
                    .ghost()
                    .xsmall()
                    .label(name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_stock(&symbol, &name, cx);
                    })),
            )
            .child(div().text_xs().text_color(c.muted_fg).child(code.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(c.pct(pct))
                    .child(pct.map(format::fmt_pct).unwrap_or_else(|| "—".into())),
            )
            .child(
                h_flex()
                    .gap(px(4.))
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("主力")
                    .child(
                        div()
                            .text_color(c.pct(main_net))
                            .child(format::fmt_yuan_compact(main_net.unwrap_or(0.))),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(4.))
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("净占比")
                    .child(
                        div().text_color(c.pct(ratio)).child(
                            ratio
                                .map(|v| format!("{v:+.2}%"))
                                .unwrap_or_else(|| "—".into()),
                        ),
                    ),
            );

        if self.stock_flow_detail_loading {
            return v_flex()
                .size_full()
                .p(px(12.))
                .gap(px(8.))
                .child(header)
                .child(common::loading_state("加载资金流历史…", cx))
                .into_any_element();
        }
        if let Some(err) = self.stock_flow_detail_error.clone() {
            let item_retry = item.clone();
            header = header.child(
                Button::new("flow-detail-retry")
                    .outline()
                    .xsmall()
                    .label("重试")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_stock_flow_detail(item_retry.clone(), cx);
                    })),
            );
            return v_flex()
                .size_full()
                .p(px(12.))
                .gap(px(8.))
                .child(header)
                .child(
                    div()
                        .text_sm()
                        .text_color(c.danger)
                        .child(format!("资金流历史获取失败：{err}")),
                )
                .into_any_element();
        }
        let days: Vec<Value> = self
            .stock_flow_detail
            .as_ref()
            .and_then(|v| v.get("daily"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let values: Vec<f64> = days
            .iter()
            .map(|day| num(day, "main_net").unwrap_or(0.))
            .collect();
        let max_abs = values
            .iter()
            .map(|v| v.abs())
            .fold(0.0_f64, f64::max)
            .max(1.);
        let latest = days.last();
        let mut bars: Vec<AnyElement> = Vec::new();
        for day in &days {
            let value = num(day, "main_net").unwrap_or(0.);
            let bar_height = (((value.abs() / max_abs) * 46.).max(1.)) as f32;
            let color = if value >= 0. {
                crate::theme::alpha(c.up, 0.7)
            } else {
                crate::theme::alpha(c.down, 0.7)
            };
            let mut bar = div().relative().flex_1().h(px(96.));
            bar = if value >= 0. {
                bar.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(48.))
                        .h(px(bar_height))
                        .rounded(px(2.))
                        .bg(color),
                )
            } else {
                bar.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(48.))
                        .h(px(bar_height))
                        .rounded(px(2.))
                        .bg(color),
                )
            };
            bars.push(bar.into_any_element());
        }
        let chart_card = v_flex()
            .w_full()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(c.hairline)
            .bg(c.surface)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(c.fg)
                            .child(format!("近 {} 日主力净额", days.len())),
                    )
                    .when_some(latest, |this, day| {
                        let date = s(day, "date").to_string();
                        let net = num(day, "main_net");
                        this.child(div().text_xs().text_color(c.pct(net)).child(format!(
                            "{} {}",
                            date.chars().skip(5).collect::<String>(),
                            format::fmt_yuan_compact(net.unwrap_or(0.))
                        )))
                    }),
            )
            .when(days.is_empty(), |this| {
                this.child(
                    div()
                        .py(px(20.))
                        .text_center()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("暂无资金流数据"),
                )
            })
            .when(!days.is_empty(), |this| {
                let first_date = days
                    .first()
                    .map(|d| s(d, "date").chars().skip(5).collect::<String>())
                    .unwrap_or_default();
                let last_date = days
                    .last()
                    .map(|d| s(d, "date").chars().skip(5).collect::<String>())
                    .unwrap_or_default();
                this.child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(96.))
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(px(47.))
                                .h(px(1.))
                                .bg(c.hairline),
                        )
                        .child(
                            h_flex()
                                .size_full()
                                .gap(px(1.))
                                .items_start()
                                .children(bars),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(first_date)
                        .child(format!("峰值 {}", format::fmt_compact(Some(max_abs))))
                        .child(last_date),
                )
            });

        let cols = common::TableCols::new(
            "flow-detail-table",
            &[
                ("日期", 64.),
                ("收盘", 66.),
                ("涨跌幅", 72.),
                ("主力", 88.),
                ("超大单", 88.),
            ],
        );
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, day) in days.iter().rev().enumerate() {
            let date = s(day, "date").chars().skip(5).collect::<String>();
            let close = num(day, "close");
            let change = num(day, "change_percent");
            let cells = vec![
                common::cell_text(date, c.secondary_fg, cols.w(0), false),
                common::cell_text(
                    close
                        .map(|v| format!("{v:.2}"))
                        .unwrap_or_else(|| "—".into()),
                    c.fg,
                    cols.w(1),
                    true,
                ),
                common::cell_text(
                    change.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                    c.pct(change),
                    cols.w(2),
                    true,
                ),
                common::cell_text(
                    format::fmt_yuan_compact(num(day, "main_net").unwrap_or(0.)),
                    c.pct(num(day, "main_net")),
                    cols.w(3),
                    true,
                ),
                common::cell_text(
                    format::fmt_yuan_compact(num(day, "super_large_net").unwrap_or(0.)),
                    c.pct(num(day, "super_large_net")),
                    cols.w(4),
                    true,
                ),
            ];
            rows.push(common::table_row(
                SharedString::from(format!("flow-day-{idx}")),
                c.hover,
                cells,
            ));
        }
        let table = cols.view(c, rows, cx.weak_entity());
        let detail_table = v_flex()
            .w_full()
            .gap(px(6.))
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(c.fg)
                            .child("逐日拆解"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(format!("{} 日", days.len())),
                    ),
            )
            .when(days.is_empty(), |this| {
                this.child(
                    div()
                        .py(px(16.))
                        .text_center()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("暂无逐日资金流数据"),
                )
            })
            .when(!days.is_empty(), |this| {
                this.child(
                    v_flex()
                        .w_full()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(c.border)
                        .bg(c.surface)
                        .child(table),
                )
            });

        div()
            .id("flow-detail-scroll")
            .size_full()
            .overflow_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .p(px(12.))
                    .gap(px(8.))
                    .child(header)
                    .child(chart_card)
                    .child(detail_table),
            )
            .into_any_element()
    }

    fn render_stock_flow(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.stock_flow_selected.is_some() {
            return self.render_stock_flow_detail(cx);
        }
        let c = palette(cx);
        let cols = common::TableCols::new(
            "stock-flow-table",
            &[
                ("名称", 0.0),
                ("代码", 64.),
                ("现价", 72.),
                ("涨跌幅", 76.),
                ("主力净额", 96.),
                ("净占比", 74.),
                ("超大单", 88.),
            ],
        );
        let order = self.stock_flow_order;
        let controls = h_flex()
            .w_full()
            .gap(px(8.))
            .items_center()
            .px(px(12.))
            .py(px(6.))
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
            .child(div().flex_1())
            .child(data_freshness(self.data.get(&TabKey::StockFundFlow), c))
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
            rows.push(stock_flow_row(&weak, idx, item, c, &cols));
        }
        let table = cols.view(c, rows, weak);
        v_flex()
            .size_full()
            .child(controls)
            .when(items.is_empty(), |this| {
                this.child(empty_hint("暂无个股资金数据"))
            })
            .when(!items.is_empty(), |this| {
                this.child(scroll_table("stock-flow-table", table))
            })
            .into_any_element()
    }

    fn render_dragon_tiger(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.dragon_detail.is_some() {
            return self.render_dragon_detail(cx);
        }
        let c = palette(cx);
        let value = self.data.get(&TabKey::DragonTiger).cloned();
        let all_items: Vec<Value> = value
            .as_ref()
            .and_then(|v| v.get("data"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let depts: Vec<String> = value
            .as_ref()
            .and_then(|v| v.get("depts"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let search = self.dragon_search_text.trim().to_lowercase();
        let dept = self.dragon_dept.clone();
        let filtered: Vec<Value> = all_items
            .iter()
            .filter(|item| {
                if let Some(dept) = &dept {
                    let matched = item
                        .get("dept_names")
                        .and_then(Value::as_array)
                        .map(|arr| arr.iter().any(|v| v.as_str() == Some(dept.as_str())))
                        .unwrap_or(false);
                    if !matched {
                        return false;
                    }
                }
                if !search.is_empty() {
                    let name = s(item, "name").to_lowercase();
                    let code = s(item, "code").to_lowercase();
                    if !name.contains(&search) && !code.contains(&search) {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();

        let total = filtered.len();
        let total_net: f64 = filtered
            .iter()
            .filter_map(|item| num(item, "billboard_net_amt"))
            .sum();
        let total_net_yi = if total_net.abs() < 1e-9 {
            0.0
        } else {
            total_net / 1e8
        };
        let net_buy_count = filtered
            .iter()
            .filter(|item| num(item, "billboard_net_amt").unwrap_or(0.) > 0.)
            .count();
        let net_sell_count = filtered
            .iter()
            .filter(|item| num(item, "billboard_net_amt").unwrap_or(0.) < 0.)
            .count();
        let has_filter = !search.is_empty() || dept.is_some();

        let header = h_flex()
            .w_full()
            .flex_shrink_0()
            .gap(px(8.))
            .items_center()
            .flex_wrap()
            .px(px(12.))
            .py(px(6.))
            .border_b_1()
            .border_color(c.border)
            .child(div().text_sm().font_medium().child("龙虎榜"))
            .child(
                div()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("机构与游资席位"),
            )
            .child(div().flex_1())
            .when(self.dragon_date.is_some(), |this| {
                this.child(
                    Button::new("dragon-latest")
                        .ghost()
                        .xsmall()
                        .label("最新")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.dragon_date = None;
                            this.dragon_picker_sync = None;
                            this.dragon_dept = None;
                            this.dragon_detail = None;
                            this.set_dragon_picker_date(None, window, cx);
                            this.data.remove(&TabKey::DragonTiger);
                            this.errors.remove(&TabKey::DragonTiger);
                            this.load_tab(TabKey::DragonTiger, cx);
                            cx.notify();
                        })),
                )
            })
            .child(
                div().w(px(152.)).child(
                    DatePicker::new(&self.dragon_date_picker)
                        .small()
                        .placeholder("选择交易日")
                        .accessibility_label("选择龙虎榜日期"),
                ),
            );

        let stats = h_flex()
            .w_full()
            .flex_shrink_0()
            .flex_wrap()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .child(promotion_stat_card(
                "上榜家数",
                format!("{total}"),
                if has_filter {
                    format!("筛选自 {} 只", all_items.len())
                } else {
                    "当日".into()
                },
                c.primary,
                c,
            ))
            .child(promotion_stat_card(
                "总净买入",
                format!(
                    "{}{:.2} 亿",
                    if total_net_yi > 0. { "+" } else { "" },
                    total_net_yi
                ),
                "上榜个股合计".into(),
                c.pct(Some(total_net)),
                c,
            ))
            .child(promotion_stat_card(
                "净买入家数",
                format!("{net_buy_count}"),
                format!(
                    "占比 {}%",
                    if total > 0 {
                        (net_buy_count as f64 / total as f64 * 100.).round() as i32
                    } else {
                        0
                    }
                ),
                c.primary,
                c,
            ))
            .child(promotion_stat_card(
                "净卖出家数",
                format!("{net_sell_count}"),
                format!(
                    "占比 {}%",
                    if total > 0 {
                        (net_sell_count as f64 / total as f64 * 100.).round() as i32
                    } else {
                        0
                    }
                ),
                c.primary,
                c,
            ));

        let dept_label = self
            .dragon_dept
            .clone()
            .unwrap_or_else(|| "全部营业部".into());
        let weak = cx.weak_entity();
        let dept_for_menu = self.dragon_dept.clone();
        let depts_for_menu = depts.clone();
        let dept_button = DropdownButton::new("dragon-dept")
            .small()
            .button(
                Button::new("dragon-dept-label")
                    .outline()
                    .small()
                    .label(dept_label),
            )
            .dropdown_menu(move |mut menu, _, _| {
                let weak = weak.clone();
                let dept_current = dept_for_menu.clone();
                menu = menu.item(
                    PopupMenuItem::new("全部营业部")
                        .checked(dept_current.is_none())
                        .on_click({
                            let weak = weak.clone();
                            move |_, _, cx| {
                                if let Some(view) = weak.upgrade() {
                                    view.update(cx, |this, cx| {
                                        this.dragon_dept = None;
                                        cx.notify();
                                    });
                                }
                            }
                        }),
                );
                menu = menu.separator();
                for name in depts_for_menu.iter() {
                    let weak = weak.clone();
                    let dept_name = name.clone();
                    let checked = dept_current.as_deref() == Some(name.as_str());
                    menu = menu.item(PopupMenuItem::new(name.clone()).checked(checked).on_click(
                        move |_, _, cx| {
                            if let Some(view) = weak.upgrade() {
                                let dept_name = dept_name.clone();
                                view.update(cx, |this, cx| {
                                    this.dragon_dept = Some(dept_name);
                                    cx.notify();
                                });
                            }
                        },
                    ));
                }
                menu
            })
            .menu_accessibility_label("按营业部筛选");

        let filter_bar = h_flex()
            .w_full()
            .flex_shrink_0()
            .gap(px(8.))
            .items_center()
            .flex_wrap()
            .px(px(16.))
            .py(px(8.))
            .border_b_1()
            .border_color(c.hairline)
            .child(
                div()
                    .text_xs()
                    .font_medium()
                    .text_color(c.fg)
                    .child("上榜个股"),
            )
            .child(div().text_xs().text_color(c.muted_fg).child(if has_filter {
                format!("{total} / {} 只", all_items.len())
            } else {
                format!("{total} 只")
            }))
            .child(div().flex_1())
            .child(
                div().w(px(140.)).child(
                    Input::new(&self.dragon_search_input)
                        .small()
                        .cleanable(true),
                ),
            )
            .child(dept_button)
            .when(self.dragon_dept.is_some(), |this| {
                this.child(
                    Button::new("dragon-dept-clear")
                        .ghost()
                        .xsmall()
                        .label("清除营业部")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dragon_dept = None;
                            cx.notify();
                        })),
                )
            });

        let weak_rows = cx.weak_entity();
        let cols = common::TableCols::new(
            "lhb-table",
            &[
                ("个股", 0.),
                ("净买入", 110.),
                ("涨跌幅", 84.),
                ("上榜原因", 220.),
            ],
        );
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, item) in filtered.iter().enumerate() {
            rows.push(dragon_row(&weak_rows, idx, item, c, &cols));
        }

        let body: AnyElement = if all_items.is_empty() {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .child(
                    div()
                        .text_sm()
                        .text_color(c.secondary_fg)
                        .child("当前日期暂无龙虎榜数据"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("可选择其他交易日查询历史数据"),
                )
                .into_any_element()
        } else if filtered.is_empty() {
            v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .child(
                    div()
                        .text_sm()
                        .text_color(c.secondary_fg)
                        .child("没有符合条件的个股"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("调整筛选条件再试"),
                )
                .into_any_element()
        } else {
            let table = cols.view(c, rows, weak_rows);
            div()
                .id("dragon-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_scrollbar()
                .child(table)
                .into_any_element()
        };

        v_flex()
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
            .child(header)
            .child(stats)
            .child(filter_bar)
            .child(body)
            .into_any_element()
    }

    fn render_dragon_detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let Some(item) = self.dragon_detail.clone() else {
            return empty_hint("暂无龙虎榜数据");
        };
        let name = s(&item, "name").to_string();
        let code = s(&item, "code").to_string();
        let trade_date = s(&item, "trade_date").chars().take(10).collect::<String>();
        let selected_date = self
            .dragon_seat_date
            .clone()
            .unwrap_or_else(|| trade_date.clone());
        let trade_dates: Vec<String> = item
            .get("trade_dates")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|d| d.chars().take(10).collect::<String>())
                    .collect()
            })
            .unwrap_or_default();
        let reasons: Vec<String> = item
            .get("reasons")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .filter(|arr: &Vec<String>| !arr.is_empty())
            .unwrap_or_else(|| {
                let explanation = s(&item, "explanation").to_string();
                if explanation.is_empty() {
                    Vec::new()
                } else {
                    vec![explanation]
                }
            });

        let mut header = h_flex()
            .w_full()
            .gap(px(8.))
            .items_center()
            .flex_wrap()
            .child(
                Button::new("dragon-detail-back")
                    .ghost()
                    .xsmall()
                    .icon(IconName::ChevronLeft)
                    .label("返回龙虎榜")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dragon_detail = None;
                        this.dragon_buy_seats.clear();
                        this.dragon_sell_seats.clear();
                        this.dragon_seats_error = None;
                        cx.notify();
                    })),
            )
            .child(div().text_sm().font_medium().child(name.clone()))
            .child(div().text_xs().text_color(c.muted_fg).child(code.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child(selected_date.clone()),
            );

        if trade_dates.len() > 1 {
            let mut date_row = h_flex()
                .gap(px(6.))
                .items_center()
                .child(div().text_xs().text_color(c.muted_fg).child("席位日期"));
            for date in trade_dates {
                let active = selected_date == date;
                let code_click = code.clone();
                let date_click = date.clone();
                date_row = date_row.child(
                    Button::new(SharedString::from(format!("dragon-date-{date}")))
                        .small()
                        .when(active, |b| b.primary())
                        .when(!active, |b| b.outline())
                        .label(date.chars().skip(5).collect::<String>())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.load_dragon_seats(code_click.clone(), date_click.clone(), cx);
                        })),
                );
            }
            header = header.child(div().flex_1()).child(date_row);
        }

        let pct = num(&item, "change_rate");
        let metrics = h_flex()
            .w_full()
            .gap(px(10.))
            .flex_wrap()
            .child(metric_card(
                "收盘价",
                format::fmt_price(num(&item, "close_price")),
                c.fg,
                c,
            ))
            .child(metric_card(
                "涨跌幅",
                pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                c.pct(pct),
                c,
            ))
            .child(metric_card(
                "换手率",
                num(&item, "turnover_rate")
                    .map(|v| format!("{v:.2}%"))
                    .unwrap_or_else(|| "—".into()),
                c.fg,
                c,
            ))
            .child(metric_card(
                "流通市值",
                format::fmt_compact(num(&item, "free_market_cap")),
                c.fg,
                c,
            ));

        let mut content = v_flex().w_full().gap(px(12.)).child(header).child(metrics);
        if !reasons.is_empty() {
            content = content.child(
                v_flex()
                    .w_full()
                    .gap(px(4.))
                    .child(div().text_xs().text_color(c.muted_fg).child("上榜原因"))
                    .children(reasons.into_iter().map(|reason| {
                        div()
                            .text_sm()
                            .text_color(c.fg)
                            .child(format!("· {reason}"))
                            .into_any_element()
                    })),
            );
        }
        if self.dragon_seats_loading {
            content = content.child(common::loading_state("加载席位数据…", cx));
        } else if let Some(err) = self.dragon_seats_error.clone() {
            let code_click = code.clone();
            let date_click = selected_date.clone();
            content = content.child(
                v_flex()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(c.danger)
                            .child(format!("席位加载失败：{err}")),
                    )
                    .child(
                        Button::new("retry-dragon-seats")
                            .outline()
                            .small()
                            .label("重试")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.load_dragon_seats(code_click.clone(), date_click.clone(), cx);
                            })),
                    ),
            );
        } else {
            if !self.dragon_buy_seats.is_empty() {
                content = content.child(seat_table(
                    "买方席位",
                    c.up,
                    &self.dragon_buy_seats,
                    true,
                    c,
                    cx.weak_entity(),
                ));
            }
            if !self.dragon_sell_seats.is_empty() {
                content = content.child(seat_table(
                    "卖方席位",
                    c.down,
                    &self.dragon_sell_seats,
                    false,
                    c,
                    cx.weak_entity(),
                ));
            }
            if self.dragon_buy_seats.is_empty() && self.dragon_sell_seats.is_empty() {
                content =
                    content.child(div().text_xs().text_color(c.muted_fg).child("暂无席位数据"));
            }
        }
        v_flex()
            .id("dragon-detail-scroll")
            .size_full()
            .overflow_scrollbar()
            .p(px(12.))
            .child(content)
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
        let cols = common::TableCols::new(
            "timeline-table",
            &[("时间", 96.), ("类型", 72.), ("异动", 0.), ("板块", 140.)],
        );
        let mut rows: Vec<TableRow> = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let title = s(item, "title").to_string();
            let created = num(item, "created_at")
                .map(|v| format::fmt_i64_ts(v as i64))
                .unwrap_or_else(|| "—".into());
            let kind = num(item, "bk_yi_dong_type").unwrap_or(0.);
            let (kind_label, kind_color) = if kind > 0. && kind < 1.5 {
                ("拉升", c.up)
            } else if (1.5..2.5).contains(&kind) {
                ("跳水", c.down)
            } else {
                ("异动", c.primary)
            };
            let plate = item
                .pointer("/bkj_info/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let cells = vec![
                common::cell_text(created, c.muted_fg, cols.w(0), false),
                common::cell_box(cols.w(1)).child(common::chip(kind_label, kind_color, c.muted)),
                {
                    let title_tip = title.clone();
                    TableCell::new()
                        .min_w(px(table_cols::MIN_FLEX_COL_WIDTH))
                        .child(
                            div()
                                .id(SharedString::from(format!("timeline-title-{idx}")))
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(c.fg)
                                .tooltip(move |window, cx| {
                                    Tooltip::new(title_tip.clone()).build(window, cx)
                                })
                                .child(title),
                        )
                },
                common::cell_text(
                    if plate.is_empty() {
                        "—".into()
                    } else {
                        plate.to_string()
                    },
                    c.secondary_fg,
                    cols.w(3),
                    false,
                ),
            ];
            rows.push(common::table_row(
                SharedString::from(format!("timeline-{idx}")),
                c.hover,
                cells,
            ));
        }
        let table = cols.view(c, rows, cx.weak_entity());
        v_flex()
            .size_full()
            .child(
                div()
                    .w_full()
                    .px(px(12.))
                    .py(px(6.))
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child(format!("共 {} 条异动", items.len())),
            )
            .child(scroll_table("timeline-table", table))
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

        let last = items.last();
        let current_sentiment = last
            .and_then(|item| num(item, "sentiment"))
            .unwrap_or(50.)
            .clamp(0., 100.);
        let mut hot_days = 0usize;
        for item in items.iter().rev() {
            if num(item, "sentiment").unwrap_or(0.) >= 75. {
                hot_days += 1;
            } else {
                break;
            }
        }
        let mut cold_days = 0usize;
        for item in items.iter().rev() {
            if num(item, "sentiment").unwrap_or(100.) < 50. {
                cold_days += 1;
            } else {
                break;
            }
        }
        let phase_label = if current_sentiment >= 75. {
            if hot_days > 1 {
                format!("偏热区间 第{hot_days}日")
            } else {
                "偏热区间".to_string()
            }
        } else if current_sentiment >= 50. {
            "正常区间".to_string()
        } else if cold_days > 1 {
            format!("偏冷区间 第{cold_days}日")
        } else {
            "偏冷区间".to_string()
        };
        let phase_color = if current_sentiment >= 75. {
            c.up
        } else if current_sentiment >= 50. {
            c.primary
        } else {
            c.down
        };
        let phase_advice = if current_sentiment >= 75. && hot_days >= 3 {
            "历史规律：偏热第3日后，次日大概率出现情绪降温或震荡整理。建议：今日减少新建仓，持仓者注意设好止盈位。"
        } else if current_sentiment >= 75. {
            "情绪偏热，短线赚钱效应好，但需警惕连续升温后的回调风险。"
        } else if current_sentiment >= 50. {
            "情绪正常偏暖，短线操作环境尚可，可适度参与。"
        } else if cold_days >= 3 {
            "连续偏冷，历史规律显示情绪冰点后可能迎来反弹，关注企稳信号。"
        } else {
            "情绪偏冷，建议观望为主，等待回暖信号再参与。"
        };

        let bomb_rate = overview
            .as_ref()
            .and_then(|o| num(o, "bomb_rate"))
            .map(|b| if b > 1. { b } else { b * 100. })
            .unwrap_or(0.);
        let bomb_color = if bomb_rate > 30. {
            c.up
        } else if bomb_rate > 20. {
            c.primary
        } else {
            c.down
        };
        let rise = overview
            .as_ref()
            .and_then(|o| num(o, "rise_count"))
            .unwrap_or(0.);
        let fall = overview
            .as_ref()
            .and_then(|o| num(o, "fall_count"))
            .unwrap_or(1.)
            .max(1.);
        let rise_ratio = rise / fall;
        let rise_color = if rise_ratio >= 2. {
            c.up
        } else if rise_ratio >= 1. {
            c.primary
        } else {
            c.down
        };
        let risk_hint = if current_sentiment >= 75. && bomb_rate > 25. {
            "情绪过热+炸板率高，注意风险"
        } else if current_sentiment >= 75. {
            "情绪过热，注意回调"
        } else if bomb_rate > 30. {
            "炸板率偏高，追涨风险大"
        } else if current_sentiment < 50. {
            "情绪偏冷，观望为主"
        } else {
            "暂无明显风险信号"
        };

        let phase_card = v_flex()
            .flex_1()
            .min_w(px(280.))
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(c.hairline)
            .bg(c.surface)
            .child(
                div()
                    .text_xs()
                    .font_medium()
                    .text_color(c.fg)
                    .child("市场情绪周期判断"),
            )
            .when(items.is_empty(), |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("暂无情绪历史数据"),
                )
            })
            .when(!items.is_empty(), |this| {
                this.child(common::chip(phase_label.clone(), phase_color, c.muted))
                    .child(
                        div().w_full().h(px(6.)).rounded(px(3.)).bg(c.muted).child(
                            div()
                                .h(px(6.))
                                .rounded(px(3.))
                                .w(gpui::relative((current_sentiment / 100.) as f32))
                                .bg(phase_color),
                        ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child("冷淡")
                            .child("正常")
                            .child("偏热"),
                    )
                    .child(
                        div()
                            .pt(px(4.))
                            .text_sm()
                            .text_color(c.secondary_fg)
                            .child(phase_advice),
                    )
            });

        let structure_card = v_flex()
            .flex_1()
            .min_w(px(280.))
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(c.hairline)
            .bg(c.surface)
            .child(
                div()
                    .text_xs()
                    .font_medium()
                    .text_color(c.fg)
                    .child("市场筹码结构分析"),
            )
            .when(overview.is_none(), |this| {
                this.child(div().text_xs().text_color(c.muted_fg).child("暂无市场概览"))
            })
            .when_some(overview.clone(), |this, o| {
                let limit_up = num(&o, "limit_up_count").unwrap_or(0.);
                let limit_down = num(&o, "limit_down_count").unwrap_or(0.);
                this.child(sentiment_kv("涨停家数", format!("{limit_up:.0}"), c.up, c))
                    .child(sentiment_kv(
                        "跌停家数",
                        format!("{limit_down:.0}"),
                        c.down,
                        c,
                    ))
                    .child(sentiment_kv(
                        "炸板率",
                        format!("{bomb_rate:.1}%"),
                        bomb_color,
                        c,
                    ))
                    .child(sentiment_kv(
                        "涨跌比",
                        format!("{rise_ratio:.2}"),
                        rise_color,
                        c,
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .pt(px(6.))
                            .border_t_1()
                            .border_color(c.hairline)
                            .text_xs()
                            .child(div().text_color(c.secondary_fg).child("风险提示"))
                            .child(div().text_color(c.warning).child(risk_hint)),
                    )
            });

        let top_cards = h_flex()
            .w_full()
            .gap(px(12.))
            .items_start()
            .flex_wrap()
            .child(phase_card)
            .child(structure_card);

        let start = items.len().saturating_sub(10);
        let chart_points: Vec<SentimentPoint> = items
            .iter()
            .skip(start)
            .filter_map(|item| {
                let date = s(item, "date");
                let value = num(item, "sentiment")?;
                Some(SentimentPoint {
                    label: date.chars().skip(5).collect::<String>(),
                    value,
                })
            })
            .collect();
        let chart_card = v_flex()
            .w_full()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(c.hairline)
            .bg(c.surface)
            .child(
                div()
                    .text_xs()
                    .font_medium()
                    .text_color(c.fg)
                    .child("情绪历史走势（近 10 日）"),
            )
            .when(chart_points.is_empty(), |this| {
                this.child(
                    div()
                        .py(px(20.))
                        .text_center()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("暂无情绪历史数据"),
                )
            })
            .when(!chart_points.is_empty(), |this| {
                let chart = LineChart::new(chart_points)
                    .id("sentiment-history-chart")
                    .x(|point: &SentimentPoint| point.label.clone())
                    .y(|point: &SentimentPoint| point.value)
                    .linear()
                    .dot()
                    .stroke(c.primary)
                    .y_axis(true)
                    .y_tick_count(4)
                    .x_tick_count(5)
                    .grid_columns(4)
                    .grid_dashed(true)
                    .y_padding(10., 10.)
                    .y_tick_format(|value| format!("{value:.0}"))
                    .tooltip_title(|point: &SentimentPoint| SharedString::from(point.label.clone()))
                    .tooltip_value(|point: &SentimentPoint, _| {
                        SharedString::from(format!("{:.1}", point.value))
                    });
                this.child(div().w_full().h(px(200.)).child(chart))
            });

        let mut content: Vec<AnyElement> = Vec::new();
        content.push(top_cards.into_any_element());
        content.push(chart_card.into_any_element());

        if !items.is_empty() {
            let cols = common::TableCols::new(
                "sentiment-table",
                &[
                    ("日期", 110.),
                    ("情绪温度", 100.),
                    ("涨停数", 84.),
                    ("炸板率", 90.),
                    ("涨跌比", 90.),
                ],
            );
            let mut rows: Vec<TableRow> = Vec::new();
            for (idx, item) in items.iter().rev().enumerate() {
                let date = s(item, "date").to_string();
                let sentiment = num(item, "sentiment");
                let limit_up = num(item, "limit_up_count");
                let bomb = num(item, "bomb_rate");
                let ratio = num(item, "rise_ratio");
                let cells = vec![
                    common::cell_text(date, c.fg, cols.w(0), false),
                    common::cell_text(
                        sentiment
                            .map(|v| format!("{v:.1}"))
                            .unwrap_or_else(|| "—".into()),
                        c.primary,
                        cols.w(1),
                        true,
                    ),
                    common::cell_text(
                        limit_up
                            .map(|v| format!("{v:.0}"))
                            .unwrap_or_else(|| "—".into()),
                        c.up,
                        cols.w(2),
                        true,
                    ),
                    common::cell_text(
                        bomb.map(|v| format!("{:.1}%", v * 100.0))
                            .unwrap_or_else(|| "—".into()),
                        c.warning,
                        cols.w(3),
                        true,
                    ),
                    common::cell_text(
                        ratio
                            .map(|v| format!("{v:.2}"))
                            .unwrap_or_else(|| "—".into()),
                        c.fg,
                        cols.w(4),
                        true,
                    ),
                ];
                rows.push(common::table_row(
                    SharedString::from(format!("sentiment-{idx}")),
                    c.hover,
                    cells,
                ));
            }
            let table = cols.view(c, rows, cx.weak_entity());
            content.push(
                v_flex()
                    .w_full()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(c.fg)
                            .child("历史明细"),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(c.border)
                            .bg(c.surface)
                            .child(table),
                    )
                    .into_any_element(),
            );
        }

        div()
            .id("sentiment-scroll")
            .size_full()
            .overflow_scrollbar()
            .child(v_flex().w_full().p(px(12.)).gap(px(8.)).children(content))
            .into_any_element()
    }

    fn load_more_news(&mut self, cx: &mut Context<Self>) {
        if self.news_loading_more || self.news_exhausted {
            return;
        }
        let Some(items) = self
            .data
            .get(&TabKey::News)
            .and_then(Value::as_array)
            .cloned()
        else {
            return;
        };
        let Some(cursor) = items.last().and_then(|item| {
            item.get("ctime")
                .and_then(Value::as_i64)
                .or_else(|| item.get("modified_time").and_then(Value::as_i64))
        }) else {
            self.news_exhausted = true;
            cx.notify();
            return;
        };
        self.news_loading_more = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.telegraph_page(cursor, 20).await;
            let _ = this.update(cx, |view, cx| {
                view.news_loading_more = false;
                match res {
                    Ok(value) => {
                        let new_items = value.as_array().cloned().unwrap_or_default();
                        if new_items.is_empty() {
                            view.news_exhausted = true;
                        } else if let Some(existing) = view.data.get_mut(&TabKey::News) {
                            if let Some(list) = existing.as_array_mut() {
                                let existing_ids: HashSet<i64> = list
                                    .iter()
                                    .filter_map(|item| item.get("id").and_then(Value::as_i64))
                                    .collect();
                                for item in &new_items {
                                    let id = item.get("id").and_then(Value::as_i64);
                                    if id.is_some_and(|id| existing_ids.contains(&id)) {
                                        continue;
                                    }
                                    list.push(item.clone());
                                }
                            }
                        }
                        if new_items.len() < 20 {
                            view.news_exhausted = true;
                        }
                    }
                    Err(_) => {
                        view.news_loading_more = false;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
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
        let major_count = items
            .iter()
            .filter(|item| matches!(s(item, "level"), "R" | "B"))
            .count();
        let rows = v_flex()
            .w_full()
            .p(px(12.))
            .gap(px(8.))
            .child(
                h_flex()
                    .gap(px(10.))
                    .items_center()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child(format!("{} 条资讯", items.len()))
                    .when(major_count > 0, |this| {
                        this.child(
                            h_flex()
                                .gap(px(4.))
                                .items_center()
                                .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(c.primary))
                                .child(format!("{major_count} 条重要")),
                        )
                    }),
            )
            .children(items.iter().map(|item| {
                let level = s(item, "level").to_string();
                let major = matches!(level.as_str(), "R" | "B");
                let ts = item
                    .get("ctime")
                    .and_then(Value::as_i64)
                    .or_else(|| item.get("modified_time").and_then(Value::as_i64));
                let time = ts
                    .and_then(|ts| {
                        chrono::DateTime::from_timestamp(ts, 0)
                            .map(|dt| dt.with_timezone(&chrono::Local).format("%H:%M").to_string())
                    })
                    .unwrap_or_else(|| "—".into());
                let title = s(item, "title").to_string();
                let brief = s(item, "brief").to_string();
                let content = s(item, "content").to_string();
                let main = if !brief.is_empty() {
                    brief
                } else if !title.is_empty() {
                    title.clone()
                } else {
                    content.chars().take(60).collect()
                };
                let detail = if !title.is_empty() && title != main {
                    title
                } else {
                    String::new()
                };
                GroupBox::new()
                    .outline()
                    .content_style(gpui::StyleRefinement::default().p_2())
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(8.))
                            .items_start()
                            .child(
                                div()
                                    .mt(px(5.))
                                    .w(px(6.))
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(if major { c.primary } else { c.hairline }),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(3.))
                                    .child(
                                        h_flex()
                                            .gap(px(8.))
                                            .items_center()
                                            .child(
                                                div().text_xs().text_color(c.muted_fg).child(time),
                                            )
                                            .when(major, |this| {
                                                this.child(common::chip("重要", c.primary, c.muted))
                                            }),
                                    )
                                    .child(div().text_sm().text_color(c.fg).child(main))
                                    .when(!detail.is_empty(), |this| {
                                        this.child(
                                            div().text_xs().text_color(c.muted_fg).child(detail),
                                        )
                                    }),
                            ),
                    )
                    .into_any_element()
            }))
            .when(!items.is_empty(), |this| {
                let footer = if self.news_loading_more {
                    "加载中…"
                } else if self.news_exhausted {
                    "已加载全部"
                } else {
                    "向下滚动加载更多"
                };
                this.child(
                    h_flex()
                        .w_full()
                        .justify_center()
                        .py(px(8.))
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(footer),
                )
            })
            .into_any_element();
        div()
            .id("news-scroll")
            .relative()
            .size_full()
            .track_scroll(&self.news_scroll)
            .overflow_y_scroll()
            .on_scroll(cx.listener(|this, _, _, cx| {
                this.maybe_load_more_news(cx);
            }))
            .child(rows)
            .vertical_scrollbar(&self.news_scroll)
            .into_any_element()
    }

    fn render_replay(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
        let mut dates: Vec<String> = days
            .iter()
            .filter_map(|day| {
                let date = if let Some(d) = day.as_str() {
                    d.to_string()
                } else {
                    s(day, "date").to_string()
                };
                (!date.is_empty()).then_some(date)
            })
            .collect();
        dates.sort_by(|a, b| b.cmp(a));
        dates.dedup();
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
                    this.set_replay_date(date.clone(), cx);
                }
            }))
            .children(dates.iter().map(|date| Tab::new().label(date.clone())));

        let detail = value.get("day").cloned().unwrap_or(Value::Null);
        let status = s(&detail, "status").to_string();
        let day_date = s(&detail, "date").to_string();
        let events: Vec<Value> = detail
            .get("events")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let event_count = detail
            .get("event_count")
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .unwrap_or(events.len());
        let filtered: Vec<&Value> = events
            .iter()
            .filter(|item| {
                let name = replay_event_name(item);
                if name.is_empty() {
                    return false;
                }
                let good = replay_event_good(item);
                if self.replay_direction == "good" && !good {
                    return false;
                }
                if self.replay_direction == "bad" && good {
                    return false;
                }
                replay_event_pcp(item).abs() * 100.0 >= self.replay_min_pct - 1e-9
            })
            .collect();
        let rotation = build_replay_rotation(&filtered);
        let signals = build_replay_signals(&filtered);
        let mut seen_names: HashSet<String> = HashSet::new();
        let mut top_signals: Vec<&ReplaySignal> = Vec::new();
        for sig in &signals {
            if seen_names.insert(sig.name.clone()) {
                top_signals.push(sig);
                if top_signals.len() >= 12 {
                    break;
                }
            }
        }
        let index_series = replay_index_series(&detail, c);

        let status_chip = common::chip(
            if status == "complete" {
                "完整"
            } else {
                "盘中"
            },
            if status == "complete" {
                c.success
            } else {
                c.warning
            },
            c.muted,
        );
        let date_bar = h_flex()
            .w_full()
            .flex_shrink_0()
            .gap(px(10.))
            .items_center()
            .px(px(12.))
            .py(px(6.))
            .border_b_1()
            .border_color(c.border)
            .child(div().max_w(px(420.)).min_w_0().child(date_tabs))
            .child(status_chip)
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child(format!("{event_count} 条")),
            )
            .child(
                Button::new("refresh-replay")
                    .ghost()
                    .xsmall()
                    .icon(IconName::RefreshCw)
                    .label(if self.replay_refreshing {
                        "采集中…"
                    } else {
                        "重新采集"
                    })
                    .disabled(self.replay_refreshing || self.replay_date.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_replay(cx))),
            );

        let cursor = self.replay_cursor;
        let speed = self.replay_speed;
        let direction = self.replay_direction;
        let min_pct = self.replay_min_pct;
        let controls = v_flex()
            .w_full()
            .flex_shrink_0()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .border_b_1()
            .border_color(c.border)
            .child(
                h_flex()
                    .w_full()
                    .gap(px(6.))
                    .items_center()
                    .child(
                        Button::new("replay-play")
                            .outline()
                            .xsmall()
                            .icon(if self.replay_playing {
                                IconName::Pause
                            } else {
                                IconName::Play
                            })
                            .tooltip(if self.replay_playing {
                                "暂停"
                            } else {
                                "播放 / 暂停"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_replay_play(cx))),
                    )
                    .child(
                        Button::new("replay-restart")
                            .ghost()
                            .xsmall()
                            .icon(IconName::RotateCcw)
                            .tooltip("从头回放")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.replay_jump(0, None, cx);
                                this.toggle_replay_play(cx);
                            })),
                    )
                    .child(
                        div()
                            .w(px(48.))
                            .text_sm()
                            .font_semibold()
                            .text_color(c.primary)
                            .child(replay_format_trading_minute(cursor)),
                    )
                    .child(
                        div().flex_1().min_w(px(120.)).child(
                            Slider::new(&self.replay_slider).accessibility_label("回放时间"),
                        ),
                    )
                    .child(
                        Button::new("replay-step-back-15")
                            .ghost()
                            .xsmall()
                            .label("-15")
                            .on_click(cx.listener(|this, _, _, cx| this.replay_step(-15, cx))),
                    )
                    .child(
                        Button::new("replay-step-back")
                            .ghost()
                            .xsmall()
                            .label("-1")
                            .on_click(cx.listener(|this, _, _, cx| this.replay_step(-1, cx))),
                    )
                    .child(
                        Button::new("replay-step-forward")
                            .ghost()
                            .xsmall()
                            .label("+1")
                            .on_click(cx.listener(|this, _, _, cx| this.replay_step(1, cx))),
                    )
                    .child(
                        Button::new("replay-step-forward-15")
                            .ghost()
                            .xsmall()
                            .label("+15")
                            .on_click(cx.listener(|this, _, _, cx| this.replay_step(15, cx))),
                    )
                    .child(
                        ToggleGroup::new("replay-speed")
                            .small()
                            .outline()
                            .segmented()
                            .single()
                            .accessibility_label("回放速度")
                            .children([(1, "1×"), (5, "5×"), (15, "15×")].into_iter().map(
                                |(value, label)| {
                                    Toggle::new(format!("replay-speed-{value}"))
                                        .label(label)
                                        .checked(speed == value)
                                },
                            ))
                            .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    this.replay_speed = [1, 5, 15][idx];
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_center()
                    .flex_wrap()
                    .child(
                        ToggleGroup::new("replay-direction")
                            .small()
                            .outline()
                            .segmented()
                            .single()
                            .accessibility_label("异动方向")
                            .children(
                                [("all", "全部"), ("good", "利好"), ("bad", "利空")]
                                    .into_iter()
                                    .map(|(value, label)| {
                                        Toggle::new(format!("replay-dir-{value}"))
                                            .label(label)
                                            .checked(direction == value)
                                    }),
                            )
                            .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    this.replay_direction =
                                        ["all", "good", "bad"].get(idx).copied().unwrap_or("all");
                                    this.replay_selected = None;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(div().text_xs().text_color(c.muted_fg).child("幅度≥"))
                    .child(
                        ToggleGroup::new("replay-min-pct")
                            .small()
                            .outline()
                            .segmented()
                            .single()
                            .accessibility_label("最小异动幅度")
                            .children([0.0_f64, 1.0, 2.0, 3.0, 5.0].into_iter().map(|value| {
                                Toggle::new(format!("replay-pct-{}", value as i32))
                                    .label(format!("{}%", value as i32))
                                    .checked((min_pct - value).abs() < 0.01)
                            }))
                            .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    this.replay_min_pct = [0.0, 1.0, 2.0, 3.0, 5.0][idx];
                                    this.replay_selected = None;
                                    cx.notify();
                                }
                            })),
                    ),
            );

        let mut body: Vec<AnyElement> = Vec::new();
        if let Some(err) = self.replay_refresh_error.clone() {
            body.push(
                div()
                    .w_full()
                    .px(px(16.))
                    .py(px(6.))
                    .text_xs()
                    .text_color(c.danger)
                    .child(format!("刷新失败：{err}"))
                    .into_any_element(),
            );
        }

        let index_section =
            v_flex()
                .w_full()
                .gap(px(8.))
                .pb(px(14.))
                .border_b_1()
                .border_color(c.hairline)
                .child(
                    h_flex()
                        .w_full()
                        .items_baseline()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(c.fg)
                                .child("指数 · 日内"),
                        )
                        .child(div().text_xs().text_color(c.muted_fg).child(
                            if day_date.is_empty() {
                                "—".into()
                            } else {
                                day_date.clone()
                            },
                        )),
                )
                .when(index_series.is_empty(), |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child("暂无指数分时（仅保存采集当天的数据）"),
                    )
                })
                .when(!index_series.is_empty(), |this| {
                    this.child(
                        h_flex().w_full().gap(px(16.)).items_start().children(
                            index_series
                                .iter()
                                .map(|series| replay_index_chart(series, cursor, c)),
                        ),
                    )
                });
        body.push(index_section.into_any_element());

        let mut rotation_rows: Vec<&ReplayRotationRow> = rotation.rows.iter().collect();
        if !self.replay_show_all_plates && rotation_rows.len() > 36 {
            let mut sorted = rotation_rows.clone();
            sorted.sort_by(|a, b| {
                b.total
                    .partial_cmp(&a.total)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let keep: HashSet<&str> = sorted
                .into_iter()
                .take(36)
                .map(|row| row.name.as_str())
                .collect();
            rotation_rows.retain(|row| keep.contains(row.name.as_str()));
        }
        let show_all = self.replay_show_all_plates;
        let selected_id = self.replay_selected;
        let mut heatmap_rows: Vec<AnyElement> = Vec::new();
        for (row_idx, row) in rotation_rows.iter().enumerate() {
            let mut cells: Vec<AnyElement> = Vec::with_capacity(48);
            for bucket in 0..48 {
                let cell = row.cells.get(bucket).and_then(|c| c.as_ref());
                if let Some(cell) = cell {
                    let color = if cell.good { c.up } else { c.down };
                    let alpha =
                        (0.15 + (cell.pcp.abs() / rotation.max_abs) * 0.8).clamp(0.15, 0.95) as f32;
                    let active = selected_id == Some(cell.event_id);
                    let minute = cell.minute;
                    let event_id = cell.event_id;
                    cells.push(
                        div()
                            .id(SharedString::from(format!(
                                "replay-heat-{row_idx}-{bucket}"
                            )))
                            .flex_1()
                            .h(px(12.))
                            .rounded(px(1.))
                            .bg(crate::theme::alpha(color, alpha))
                            .when(active, |d| d.border_1().border_color(c.primary))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.replay_jump(minute, Some(event_id), cx);
                            }))
                            .into_any_element(),
                    );
                } else {
                    cells.push(div().flex_1().h(px(12.)).into_any_element());
                }
            }
            let label = row.name.chars().take(6).collect::<String>();
            heatmap_rows.push(
                h_flex()
                    .w_full()
                    .gap(px(1.))
                    .items_center()
                    .when(row_idx % 2 == 0, |this| this.bg(c.muted))
                    .child(
                        div()
                            .w(px(66.))
                            .flex_shrink_0()
                            .truncate()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(label),
                    )
                    .child(h_flex().flex_1().min_w_0().gap(px(1.)).children(cells))
                    .into_any_element(),
            );
        }
        let rotation_section = v_flex()
            .w_full()
            .gap(px(6.))
            .pb(px(14.))
            .border_b_1()
            .border_color(c.hairline)
            .child(
                h_flex()
                    .w_full()
                    .items_baseline()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(c.fg)
                            .child("板块轮动热力图"),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(c.muted_fg)
                                    .child(format!("5 分钟 / 格 · {} 个板块", rotation.rows.len())),
                            )
                            .when(rotation.rows.len() > 36, |this| {
                                this.child(
                                    Button::new("replay-toggle-plates")
                                        .ghost()
                                        .xsmall()
                                        .label(if show_all { "精简" } else { "全部" })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.replay_show_all_plates =
                                                !this.replay_show_all_plates;
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
            .when(rotation.rows.is_empty(), |this| {
                this.child(
                    div()
                        .w_full()
                        .py(px(20.))
                        .text_center()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("当前筛选条件下没有板块异动"),
                )
            })
            .when(!rotation.rows.is_empty(), |this| {
                this.child(v_flex().w_full().gap(px(1.)).children(heatmap_rows))
            })
            .child(
                h_flex()
                    .w_full()
                    .gap(px(12.))
                    .items_center()
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child(
                        h_flex()
                            .gap(px(4.))
                            .items_center()
                            .child(div().w(px(6.)).h(px(6.)).rounded(px(1.)).bg(c.up))
                            .child("利好"),
                    )
                    .child(
                        h_flex()
                            .gap(px(4.))
                            .items_center()
                            .child(div().w(px(6.)).h(px(6.)).rounded(px(1.)).bg(c.down))
                            .child("利空"),
                    )
                    .child(div().flex_1())
                    .child("颜色越深 = 异动幅度越大"),
            );
        body.push(rotation_section.into_any_element());

        let mut signal_cards: Vec<AnyElement> = Vec::new();
        for sig in &top_signals {
            let id = sig.event.get("id").and_then(Value::as_i64);
            let active = id.is_some() && selected_id == id;
            let future = sig.minute > cursor;
            let color = if sig.good { c.up } else { c.down };
            let minute = sig.minute;
            let score = sig.score;
            let name = sig.name.clone();
            let pcp_text = replay_format_pct(sig.pcp);
            let breadth = (sig.breadth * 100.0).round() as i32;
            let repeat_text = if sig.repeat == 0 {
                "首次".to_string()
            } else {
                format!("第 {} 次", sig.repeat + 1)
            };
            signal_cards.push(
                v_flex()
                    .id(SharedString::from(format!(
                        "replay-signal-{}",
                        id.unwrap_or(0)
                    )))
                    .w_full()
                    .gap(px(4.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if active { c.primary } else { c.hairline })
                    .bg(c.surface)
                    .cursor_pointer()
                    .hover(|s| s.bg(c.hover))
                    .when(future, |this| this.opacity(0.6))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.replay_jump(minute, id, cx);
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(8.))
                            .items_center()
                            .child(
                                div()
                                    .w(px(28.))
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(c.primary)
                                    .child(format!("{score}")),
                            )
                            .child(
                                div()
                                    .w(px(42.))
                                    .text_xs()
                                    .text_color(c.muted_fg)
                                    .child(replay_format_trading_minute(minute)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(c.fg)
                                    .child(name),
                            )
                            .child(common::chip(
                                if sig.good { "利好" } else { "利空" },
                                color,
                                c.muted,
                            ))
                            .child(
                                div()
                                    .w(px(64.))
                                    .text_right()
                                    .text_xs()
                                    .text_color(color)
                                    .child(pcp_text),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(8.))
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(format!("广度 {breadth}%"))
                            .child(repeat_text),
                    )
                    .into_any_element(),
            );
        }
        let signals_section = v_flex()
            .w_full()
            .gap(px(6.))
            .pb(px(14.))
            .border_b_1()
            .border_color(c.hairline)
            .child(
                h_flex()
                    .w_full()
                    .items_baseline()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(c.fg)
                            .child("Top 信号"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child("幅度 · 广度 · 新鲜度 · 时段"),
                    ),
            )
            .when(top_signals.is_empty(), |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("没有满足条件的信号"),
                )
            })
            .when(!top_signals.is_empty(), |this| {
                this.child(v_flex().w_full().gap(px(6.)).children(signal_cards))
            });
        body.push(signals_section.into_any_element());

        if let Some(event) = selected_id.and_then(|id| {
            events
                .iter()
                .find(|item| item.get("id").and_then(Value::as_i64) == Some(id))
                .cloned()
        }) {
            let good = replay_event_good(&event);
            let color = if good { c.up } else { c.down };
            let name = replay_event_name(&event);
            let minute = replay_event_minute(&event);
            let pcp = replay_event_pcp(&event);
            let symbol = s(&event, "symbol").to_string();
            let kind = replay_kind_label(&event);
            let stocks: Vec<Value> = event
                .get("related_stocks")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let same = stocks
                .iter()
                .filter(|stock| {
                    let p = stock.get("pcp").and_then(Value::as_f64).unwrap_or(0.);
                    if good {
                        p > 0.
                    } else {
                        p < 0.
                    }
                })
                .count();
            let signal = signals.iter().find(|sig| {
                sig.event.get("id").and_then(Value::as_i64)
                    == event.get("id").and_then(Value::as_i64)
            });
            let score_text = signal
                .map(|sig| sig.score.to_string())
                .unwrap_or_else(|| "—".into());
            let breadth_text = if stocks.is_empty() {
                "—".into()
            } else {
                format!("{}/{}", same, stocks.len())
            };
            let repeat_text = signal
                .map(|sig| {
                    if sig.repeat == 0 {
                        "1 次".to_string()
                    } else {
                        format!("{} 次", sig.repeat + 1)
                    }
                })
                .unwrap_or_else(|| "—".into());
            let mut stock_chips: Vec<AnyElement> = Vec::new();
            for stock in stocks.iter().take(12) {
                let stock_name = stock
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("—")
                    .to_string();
                let stock_pct = stock.get("pcp").and_then(Value::as_f64).unwrap_or(0.);
                stock_chips.push(
                    h_flex()
                        .gap(px(4.))
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(c.hairline)
                        .bg(c.surface)
                        .child(div().text_xs().text_color(c.fg).child(stock_name))
                        .child(
                            div()
                                .text_xs()
                                .text_color(c.pct(Some(stock_pct)))
                                .child(replay_format_pct(stock_pct)),
                        )
                        .into_any_element(),
                );
            }
            let mut detail_card = v_flex()
                .w_full()
                .gap(px(8.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(c.border)
                .bg(c.elevated)
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(8.))
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .font_semibold()
                                .text_color(c.fg)
                                .child(name),
                        )
                        .child(common::chip(
                            if good { "利好" } else { "利空" },
                            color,
                            c.muted,
                        ))
                        .child(div().text_xs().text_color(c.muted_fg).child(kind))
                        .child(
                            Button::new("replay-close-selected")
                                .ghost()
                                .xsmall()
                                .icon(IconName::X)
                                .tooltip("关闭详情")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.replay_selected = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(div().text_xs().text_color(c.secondary_fg).child(format!(
                    "{} · {}{}",
                    replay_format_trading_minute(minute),
                    replay_format_pct(pcp),
                    if symbol.is_empty() {
                        String::new()
                    } else {
                        format!(" · {symbol}")
                    }
                )))
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(10.))
                        .child(replay_metric("评分", score_text, c))
                        .child(replay_metric("同向广度", breadth_text, c))
                        .child(replay_metric("今日第", repeat_text, c)),
                );
            if !stock_chips.is_empty() {
                detail_card = detail_card.child(
                    v_flex()
                        .gap(px(4.))
                        .child(div().text_xs().text_color(c.muted_fg).child("关联股票"))
                        .child(
                            h_flex()
                                .w_full()
                                .gap(px(6.))
                                .flex_wrap()
                                .children(stock_chips),
                        ),
                );
            }
            body.push(detail_card.into_any_element());
        }

        let visible_count = self.replay_visible_count.max(1);
        let mut event_rows: Vec<AnyElement> = Vec::new();
        for (idx, event) in filtered.iter().take(visible_count).enumerate() {
            let id = event.get("id").and_then(Value::as_i64);
            let good = replay_event_good(event);
            let color = if good { c.up } else { c.down };
            let name = replay_event_name(event);
            let minute = replay_event_minute(event);
            let pcp = replay_event_pcp(event);
            let active = id.is_some() && selected_id == id;
            let future = minute > cursor;
            event_rows.push(
                h_flex()
                    .id(SharedString::from(format!("replay-event-{idx}")))
                    .w_full()
                    .gap(px(8.))
                    .items_center()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if active { c.primary } else { c.hairline })
                    .bg(c.surface)
                    .cursor_pointer()
                    .hover(|s| s.bg(c.hover))
                    .when(future, |this| this.opacity(0.5))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.replay_jump(minute, id, cx);
                    }))
                    .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(color))
                    .child(
                        div()
                            .w(px(42.))
                            .text_xs()
                            .text_color(c.secondary_fg)
                            .child(replay_format_trading_minute(minute)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_medium()
                            .text_color(c.fg)
                            .child(name),
                    )
                    .child(
                        div()
                            .w(px(64.))
                            .text_right()
                            .text_xs()
                            .font_medium()
                            .text_color(color)
                            .child(replay_format_pct(pcp)),
                    )
                    .into_any_element(),
            );
        }
        let remaining = filtered.len().saturating_sub(visible_count);
        let events_section = v_flex()
            .w_full()
            .gap(px(6.))
            .child(
                h_flex()
                    .w_full()
                    .items_baseline()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(c.fg)
                            .child("全部事件"),
                    )
                    .child(div().text_xs().text_color(c.muted_fg).child(format!(
                        "{} / {}",
                        filtered.len(),
                        events.len()
                    ))),
            )
            .when(filtered.is_empty(), |this| {
                this.child(
                    v_flex()
                        .w_full()
                        .items_center()
                        .gap(px(6.))
                        .py(px(16.))
                        .child(
                            div()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child("当前筛选条件下没有事件"),
                        )
                        .child(
                            Button::new("replay-clear-filters")
                                .outline()
                                .xsmall()
                                .label("清除筛选")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.replay_direction = "all";
                                    this.replay_min_pct = 0.0;
                                    this.replay_selected = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(!filtered.is_empty(), |this| {
                this.child(v_flex().w_full().gap(px(4.)).children(event_rows))
                    .when(remaining > 0, |this| {
                        this.child(
                            Button::new("replay-show-more")
                                .outline()
                                .xsmall()
                                .label(format!("显示更多（剩余 {remaining} 条）"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.replay_visible_count += 80;
                                    cx.notify();
                                })),
                        )
                    })
            })
            .child(
                div()
                    .pt(px(4.))
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("点击热力图或信号跳转 · 拖动时间轴回放"),
            );
        body.push(events_section.into_any_element());

        let scroll_body = v_flex()
            .id("replay-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .p(px(16.))
            .gap(px(14.))
            .children(body);

        v_flex()
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
            .child(date_bar)
            .child(controls)
            .child(scroll_body)
            .into_any_element()
    }
}

const REPLAY_BUCKET_COUNT: usize = 48;
const REPLAY_BEIJING_OFFSET: i64 = 8 * 3600;

#[derive(Clone)]
struct ReplayRotationCell {
    event_id: i64,
    pcp: f64,
    good: bool,
    count: u32,
    minute: i32,
}

#[derive(Clone)]
struct ReplayRotationRow {
    name: String,
    first_bucket: usize,
    total: f64,
    cells: Vec<Option<ReplayRotationCell>>,
}

struct ReplayRotation {
    rows: Vec<ReplayRotationRow>,
    max_abs: f64,
}

#[derive(Clone)]
struct ReplaySignal {
    event: Value,
    name: String,
    good: bool,
    minute: i32,
    pcp: f64,
    score: i32,
    breadth: f64,
    repeat: usize,
}

#[derive(Clone)]
struct ReplayIndexPoint {
    label: String,
    minute: i32,
    pct: f64,
}

struct ReplayIndexSeries {
    key: &'static str,
    label: &'static str,
    color: Hsla,
    points: Vec<ReplayIndexPoint>,
}

fn replay_beijing_minute(ts: i64) -> i32 {
    let seconds = (((ts + REPLAY_BEIJING_OFFSET) % 86400) + 86400) % 86400;
    (seconds / 60) as i32
}

fn replay_beijing_date(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts + REPLAY_BEIJING_OFFSET, 0)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn replay_to_trading_minute(minute: i32) -> i32 {
    if minute <= 690 {
        (minute - 570).clamp(0, 120)
    } else if minute >= 780 {
        (120 + minute - 780).clamp(120, 240)
    } else {
        120
    }
}

fn replay_from_trading_minute(trading_minute: i32) -> i32 {
    if trading_minute <= 120 {
        570 + trading_minute
    } else {
        780 + (trading_minute - 120)
    }
}

fn replay_format_trading_minute(trading_minute: i32) -> String {
    let minute = replay_from_trading_minute(trading_minute);
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

fn replay_event_name(event: &Value) -> String {
    let pick = |key: &str| {
        event
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    if let Some(value) = pick("plate_name") {
        return value;
    }
    if let Some(value) = pick("stock_name") {
        return value;
    }
    if let Some(value) = pick("symbol") {
        return value;
    }
    if let Some(target) = pick("target") {
        if !target.chars().all(|c| c.is_ascii_digit()) {
            return target;
        }
    }
    String::new()
}

fn replay_event_pcp(event: &Value) -> f64 {
    event.get("pcp").and_then(Value::as_f64).unwrap_or(0.)
}

fn replay_event_minute(event: &Value) -> i32 {
    let ts = event
        .get("event_timestamp")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    replay_to_trading_minute(replay_beijing_minute(ts))
}

fn replay_event_good(event: &Value) -> bool {
    event
        .get("good_or_bad")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        == 1
}

fn replay_format_pct(pcp: f64) -> String {
    let sign = if pcp >= 0. { "+" } else { "-" };
    format!("{sign}{:.2}%", pcp.abs() * 100.)
}

fn replay_kind_label(event: &Value) -> &'static str {
    if event
        .get("plate_name")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
    {
        "板块异动"
    } else if event
        .get("stock_name")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
    {
        "个股异动"
    } else {
        "异动"
    }
}

fn build_replay_rotation(events: &[&Value]) -> ReplayRotation {
    let mut rows_map: HashMap<String, ReplayRotationRow> = HashMap::new();
    for event in events {
        let is_plate = event
            .get("plate_name")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty());
        if !is_plate {
            continue;
        }
        let Some(pcp) = event.get("pcp").and_then(Value::as_f64) else {
            continue;
        };
        let name = replay_event_name(event);
        if name.is_empty() {
            continue;
        }
        let minute = replay_event_minute(event);
        let bucket = (minute / 5).clamp(0, REPLAY_BUCKET_COUNT as i32 - 1) as usize;
        let good = replay_event_good(event);
        let event_id = event.get("id").and_then(Value::as_i64).unwrap_or(0);
        let row = rows_map
            .entry(name.clone())
            .or_insert_with(|| ReplayRotationRow {
                name,
                first_bucket: bucket,
                total: 0.,
                cells: vec![None; REPLAY_BUCKET_COUNT],
            });
        row.first_bucket = row.first_bucket.min(bucket);
        row.total += pcp.abs();
        match &mut row.cells[bucket] {
            Some(cell) => {
                cell.count += 1;
                if pcp.abs() > cell.pcp.abs() {
                    cell.pcp = pcp;
                    cell.good = good;
                    cell.minute = minute;
                    cell.event_id = event_id;
                }
            }
            None => {
                row.cells[bucket] = Some(ReplayRotationCell {
                    event_id,
                    pcp,
                    good,
                    count: 1,
                    minute,
                });
            }
        }
    }
    let mut rows: Vec<ReplayRotationRow> = rows_map.into_values().collect();
    rows.sort_by(|a, b| {
        a.first_bucket.cmp(&b.first_bucket).then_with(|| {
            b.total
                .partial_cmp(&a.total)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    let max_abs = rows
        .iter()
        .flat_map(|row| row.cells.iter().flatten())
        .map(|cell| cell.pcp.abs())
        .fold(0.005_f64, f64::max);
    ReplayRotation { rows, max_abs }
}

fn build_replay_signals(events: &[&Value]) -> Vec<ReplaySignal> {
    let mut sorted: Vec<&Value> = events.to_vec();
    sorted.sort_by_key(|event| {
        event
            .get("event_timestamp")
            .and_then(Value::as_i64)
            .unwrap_or(0)
    });
    let mut repeats: HashMap<String, usize> = HashMap::new();
    let mut signals: Vec<ReplaySignal> = Vec::new();
    for event in sorted {
        let name = replay_event_name(event);
        if name.is_empty() {
            continue;
        }
        let Some(pcp) = event.get("pcp").and_then(Value::as_f64) else {
            continue;
        };
        let repeat = *repeats.get(&name).unwrap_or(&0);
        repeats.insert(name.clone(), repeat + 1);
        let good = replay_event_good(event);
        let stocks = event.get("related_stocks").and_then(Value::as_array);
        let (same, total) = match stocks {
            Some(list) => {
                let same = list
                    .iter()
                    .filter(|stock| {
                        let p = stock.get("pcp").and_then(Value::as_f64).unwrap_or(0.);
                        if good {
                            p > 0.
                        } else {
                            p < 0.
                        }
                    })
                    .count();
                (same, list.len())
            }
            None => (0, 0),
        };
        let breadth = if total > 0 {
            same as f64 / total as f64
        } else {
            0.5
        };
        let amplitude = (pcp.abs() / 0.05).min(1.);
        let novelty = if repeat == 0 {
            1.
        } else {
            1. / (1. + repeat as f64 * 0.6)
        };
        let minute = replay_event_minute(event);
        let time_weight = 1. - (minute as f64 / 240.) * 0.35;
        let score = (100. * (0.35 * amplitude + 0.25 * breadth + 0.2 * novelty + 0.2 * time_weight))
            .round() as i32;
        signals.push(ReplaySignal {
            event: (*event).clone(),
            name,
            good,
            minute,
            pcp,
            score,
            breadth,
            repeat,
        });
    }
    signals.sort_by(|a, b| b.score.cmp(&a.score).then(a.minute.cmp(&b.minute)));
    signals
}

fn replay_index_series(detail: &Value, c: Palette) -> Vec<ReplayIndexSeries> {
    let date = s(detail, "date");
    let Some(index) = detail.get("index") else {
        return Vec::new();
    };
    let specs = [
        ("sh", "上证", c.primary),
        ("sz", "深成", c.info),
        ("cyb", "创业板", c.warning),
    ];
    let mut out = Vec::new();
    for (key, label, color) in specs {
        let Some(ticks) = index.get(key).and_then(Value::as_array) else {
            continue;
        };
        let parsed: Vec<(i64, f64)> = ticks
            .iter()
            .filter_map(|tick| {
                let ts = tick.get("tick_at").and_then(Value::as_i64)?;
                let close = tick.get("close_px").and_then(Value::as_f64)?;
                if replay_beijing_date(ts) != date {
                    return None;
                }
                Some((ts, close))
            })
            .collect();
        let Some(base) = parsed.first().map(|(_, close)| *close) else {
            continue;
        };
        if base <= 0. {
            continue;
        }
        let mut by_minute: std::collections::BTreeMap<i32, f64> = std::collections::BTreeMap::new();
        for (ts, close) in parsed {
            let minute = replay_to_trading_minute(replay_beijing_minute(ts));
            by_minute.insert(minute, (close / base - 1.) * 100.);
        }
        let points: Vec<ReplayIndexPoint> = by_minute
            .into_iter()
            .map(|(minute, pct)| ReplayIndexPoint {
                label: replay_format_trading_minute(minute),
                minute,
                pct,
            })
            .collect();
        out.push(ReplayIndexSeries {
            key,
            label,
            color,
            points,
        });
    }
    out
}

fn replay_index_chart(series: &ReplayIndexSeries, cursor: i32, c: Palette) -> AnyElement {
    let active = series
        .points
        .iter()
        .rev()
        .find(|point| point.minute <= cursor);
    let pct_text = active
        .map(|point| replay_format_pct(point.pct / 100.0))
        .unwrap_or_else(|| "—".into());
    let pct_color = active
        .map(|point| c.pct(Some(point.pct)))
        .unwrap_or(c.muted_fg);
    let chart = LineChart::new(series.points.clone())
        .id(SharedString::from(format!("replay-index-{}", series.key)))
        .x(|point: &ReplayIndexPoint| point.label.clone())
        .y(|point: &ReplayIndexPoint| point.pct)
        .linear()
        .stroke(series.color)
        .x_axis(false)
        .y_axis(false)
        .grid(false)
        .interactive(false)
        .appear(false)
        .y_padding(4., 4.);
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(
            h_flex()
                .gap(px(6.))
                .items_center()
                .child(div().w(px(6.)).h(px(6.)).rounded_full().bg(series.color))
                .child(
                    div()
                        .text_xs()
                        .text_color(c.secondary_fg)
                        .child(series.label),
                )
                .child(div().text_xs().text_color(pct_color).child(pct_text)),
        )
        .child(div().w_full().h(px(78.)).child(chart))
        .into_any_element()
}

fn replay_metric(label: &'static str, value: String, c: Palette) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .px(px(10.))
        .py(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(c.hairline)
        .bg(c.surface)
        .child(div().text_xs().text_color(c.muted_fg).child(label))
        .child(
            div()
                .text_sm()
                .font_semibold()
                .text_color(c.fg)
                .child(value),
        )
        .into_any_element()
}

#[derive(Clone)]
struct PromotionItem {
    symbol: String,
    name: String,
    price: Option<f64>,
    yesterday_days: u8,
    today_days: u8,
    status: &'static str,
    turnover: Option<f64>,
    capital: Option<f64>,
    pct: Option<f64>,
    reason: String,
}

struct PromotionLadderRow {
    yesterday_days: u8,
    yesterday_count: usize,
    promoted_count: usize,
    broken_count: usize,
    details: Vec<PromotionItem>,
}

impl PromotionLadderRow {
    fn rate(&self) -> f64 {
        if self.yesterday_count == 0 {
            0.
        } else {
            self.promoted_count as f64 / self.yesterday_count as f64
        }
    }
}

fn promotion_is_st(name: &str) -> bool {
    name.contains("ST") || name.contains('*')
}

fn promotion_format_rate(rate: Option<f64>) -> String {
    match rate {
        Some(value) => format!("{:.1}%", value * 100.),
        None => "—".into(),
    }
}

fn promotion_stat_card(
    label: &'static str,
    value: String,
    sub: String,
    value_color: Hsla,
    c: Palette,
) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w(px(150.))
        .gap(px(2.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(8.))
        .border_1()
        .border_color(c.hairline)
        .bg(c.surface)
        .child(div().text_xs().text_color(c.muted_fg).child(label))
        .child(
            div()
                .text_xl()
                .font_semibold()
                .text_color(value_color)
                .child(value),
        )
        .child(div().text_xs().text_color(c.muted_fg).child(sub))
        .into_any_element()
}

fn promotion_reason(item: &Value) -> String {
    item.pointer("/surge_reason/related_plates")
        .and_then(Value::as_array)
        .map(|plates| {
            plates
                .iter()
                .filter_map(|plate| plate.get("plate_name").and_then(Value::as_str))
                .filter(|name| !name.is_empty())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn build_promotion_items(today: &[Value], yesterday: &[Value]) -> Vec<PromotionItem> {
    let mut yesterday_map: HashMap<String, Value> = HashMap::new();
    for item in yesterday {
        let symbol = s(item, "symbol");
        if !symbol.is_empty() {
            yesterday_map.insert(normalize_symbol(symbol), item.clone());
        }
    }
    let has_yesterday = !yesterday.is_empty();
    let mut out: Vec<PromotionItem> = Vec::new();
    for item in today {
        let raw_symbol = s(item, "symbol");
        let symbol = normalize_symbol(raw_symbol);
        let previous = yesterday_map.remove(&symbol);
        let yesterday_days = num(item, "yesterday_limit_up_days")
            .filter(|value| *value > 0.)
            .or_else(|| {
                previous
                    .as_ref()
                    .and_then(|prev| num(prev, "yesterday_limit_up_days"))
                    .filter(|value| *value > 0.)
            })
            .unwrap_or(0.)
            .round()
            .clamp(0., 99.) as u8;
        let today_days = num(item, "limit_up_days")
            .unwrap_or(0.)
            .round()
            .clamp(0., 99.) as u8;
        let status = if has_yesterday {
            if previous.is_some() {
                "promoted"
            } else {
                "first"
            }
        } else if yesterday_days > 0 {
            "promoted"
        } else {
            "first"
        };
        out.push(PromotionItem {
            symbol: raw_symbol.to_string(),
            name: s(item, "stock_chi_name").to_string(),
            price: num(item, "price"),
            yesterday_days,
            today_days,
            status,
            turnover: num(item, "turnover_ratio").map(|v| v * 100.0),
            capital: num(item, "total_capital"),
            pct: num(item, "change_percent").map(|v| v * 100.0),
            reason: promotion_reason(item),
        });
    }
    if has_yesterday {
        for (_, item) in yesterday_map {
            let raw_symbol = s(&item, "symbol");
            out.push(PromotionItem {
                symbol: raw_symbol.to_string(),
                name: s(&item, "stock_chi_name").to_string(),
                price: num(&item, "price"),
                yesterday_days: num(&item, "yesterday_limit_up_days")
                    .unwrap_or(0.)
                    .round()
                    .clamp(0., 99.) as u8,
                today_days: 0,
                status: "broken",
                turnover: num(&item, "turnover_ratio").map(|v| v * 100.0),
                capital: num(&item, "total_capital"),
                pct: Some(0.),
                reason: String::new(),
            });
        }
    }
    out
}

fn build_promotion_ladder(items: &[PromotionItem]) -> Vec<PromotionLadderRow> {
    let mut groups: std::collections::BTreeMap<u8, Vec<PromotionItem>> =
        std::collections::BTreeMap::new();
    for item in items {
        if item.status == "promoted" || item.status == "broken" {
            groups
                .entry(item.yesterday_days)
                .or_default()
                .push(item.clone());
        }
    }
    let mut rows: Vec<PromotionLadderRow> = groups
        .into_iter()
        .map(|(days, mut details)| {
            details.sort_by(|a, b| {
                let pa = a.status == "promoted";
                let pb = b.status == "promoted";
                pb.cmp(&pa)
                    .then_with(|| b.capital.unwrap_or(0.).total_cmp(&a.capital.unwrap_or(0.)))
            });
            let promoted_count = details
                .iter()
                .filter(|item| item.status == "promoted")
                .count();
            let broken_count = details.len().saturating_sub(promoted_count);
            PromotionLadderRow {
                yesterday_days: days,
                yesterday_count: details.len(),
                promoted_count,
                broken_count,
                details,
            }
        })
        .collect();
    rows.sort_by_key(|a| std::cmp::Reverse(a.yesterday_days));
    rows
}

#[derive(Clone)]
struct SentimentPoint {
    label: String,
    value: f64,
}

fn sentiment_kv(label: &'static str, value: String, value_color: Hsla, c: Palette) -> AnyElement {
    h_flex()
        .w_full()
        .justify_between()
        .text_xs()
        .child(div().text_color(c.secondary_fg).child(label))
        .child(div().text_color(value_color).child(value))
        .into_any_element()
}

impl Render for MarketView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(date) = self.dragon_picker_sync.take() {
            cx.defer_in(window, move |this, window, cx| {
                this.set_dragon_picker_date(Some(&date), window, cx);
            });
        }
        let c = palette(cx);
        let cursor = self.replay_cursor as f32;
        if (self.replay_slider.read(cx).value().start() - cursor).abs() > 0.01 {
            self.replay_slider.update(cx, |state, cx| {
                state.set_value(cursor, window, cx);
            });
        }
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
            .px(px(12.))
            .pt(px(12.))
            .pb(px(6.))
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
                            .tooltip("刷新当前页签")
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
                        // 详情要让位给榜单：定死 520 在 1080 的最小窗口里（侧栏 252）会把主区
                        // 压到 300 出头。封顶页面宽度的 45%，窄了也不低于 320；宽屏仍是 520。
                        .w(px(520.))
                        .min_w(px(320.))
                        .max_w(gpui::relative(0.45))
                        .h_full()
                        .flex_shrink_0()
                        .border_l_1()
                        .border_color(c.border)
                        .child(detail),
                )
            })
    }
}

fn s<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn num(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(Value::as_f64)
}

fn parse_picker_date(text: &str) -> Option<jiff::civil::Date> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    if digits.len() != 8 {
        return None;
    }
    let year = digits[0..4].parse::<i16>().ok()?;
    let month = digits[4..6].parse::<i8>().ok()?;
    let day = digits[6..8].parse::<i8>().ok()?;
    jiff::civil::Date::new(year, month, day).ok()
}

fn common_stat(label: &'static str, value: String, color: Hsla, muted: Hsla) -> AnyElement {
    v_flex()
        .gap(px(1.))
        .child(div().text_sm().font_medium().text_color(color).child(value))
        .child(div().text_xs().text_color(muted).child(label))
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

/// 表格滚动区。`id` 必填：`Scrollable` 默认拿调用点当 id，所有表格都从这一处调用会
/// 共用一个滚动句柄，换页签时上一张表的滚动位置会带过来。
fn scroll_table(id: &'static str, child: AnyElement) -> AnyElement {
    div()
        .w_full()
        .flex_1()
        .min_h_0()
        .overflow_scrollbar()
        .id(SharedString::from(format!("{id}-scroll")))
        .child(child)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn metric_card(label: &'static str, value: String, color: Hsla, c: Palette) -> AnyElement {
    v_flex()
        .gap(px(2.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(8.))
        .border_1()
        .border_color(c.border)
        .bg(c.elevated)
        .child(div().text_xs().text_color(c.muted_fg).child(label))
        .child(div().text_sm().text_color(color).font_medium().child(value))
        .into_any_element()
}

fn seat_table(
    title: &'static str,
    title_color: Hsla,
    seats: &[Value],
    is_buy: bool,
    c: Palette,
    weak: WeakEntity<MarketView>,
) -> AnyElement {
    let cols = common::TableCols::new(
        if is_buy {
            "seat-table-buy"
        } else {
            "seat-table-sell"
        },
        &[
            ("营业部", 0.),
            (if is_buy { "买入" } else { "卖出" }, 110.),
            (if is_buy { "卖出" } else { "买入" }, 110.),
            ("净额", 110.),
        ],
    );
    let mut rows: Vec<TableRow> = Vec::new();
    for (idx, seat) in seats.iter().enumerate() {
        let dept = s(seat, "dept_name").to_string();
        let buy = num(seat, "buy_amt");
        let sell = num(seat, "sell_amt");
        let net = num(seat, "net_amt");
        let net_color = match net {
            Some(v) if v > 0. => c.up,
            Some(v) if v < 0. => c.down,
            _ => c.fg,
        };
        let (first_amt, second_amt) = if is_buy { (buy, sell) } else { (sell, buy) };
        let cells = vec![
            common::cell_text(dept, c.fg, cols.w(0), false),
            common::cell_text(
                format_seat_amount(first_amt),
                if is_buy { c.up } else { c.down },
                cols.w(1),
                true,
            ),
            common::cell_text(
                format_seat_amount(second_amt),
                if is_buy { c.down } else { c.up },
                cols.w(2),
                true,
            ),
            common::cell_text(format_seat_amount(net), net_color, cols.w(3), true),
        ];
        rows.push(common::table_row(
            SharedString::from(format!("seat-{title}-{idx}")),
            c.hover,
            cells,
        ));
    }
    v_flex()
        .w_full()
        .gap(px(6.))
        .child(
            div()
                .text_sm()
                .font_medium()
                .text_color(title_color)
                .child(format!("{title} {}", seats.len())),
        )
        .child(cols.view(c, rows, weak))
        .into_any_element()
}

fn format_seat_amount(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => {
            let yi = v / 1e8;
            format!("{}{:.2} 亿", if yi >= 0. { "+" } else { "" }, yi)
        }
        _ => "—".into(),
    }
}

fn dragon_row(
    weak: &WeakEntity<MarketView>,
    idx: usize,
    item: &Value,
    c: Palette,
    cols: &common::TableCols,
) -> TableRow {
    let name = s(item, "name").to_string();
    let code = s(item, "code").to_string();
    let trade_date = s(item, "trade_date").chars().take(10).collect::<String>();
    let trade_dates: Vec<String> = item
        .get("trade_dates")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|d| d.chars().take(10).collect::<String>())
                .collect()
        })
        .unwrap_or_default();
    let date_label = if trade_dates.is_empty() {
        trade_date.chars().skip(5).collect::<String>()
    } else {
        let mut dates = trade_dates;
        dates.reverse();
        dates
            .iter()
            .map(|d| d.chars().skip(5).collect::<String>())
            .collect::<Vec<_>>()
            .join("、")
    };
    let pct = num(item, "change_rate");
    let net = num(item, "billboard_net_amt");
    let reasons: Vec<String> = item
        .get("reasons")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .filter(|arr: &Vec<String>| !arr.is_empty())
        .unwrap_or_else(|| {
            let explanation = s(item, "explanation").to_string();
            if explanation.is_empty() {
                Vec::new()
            } else {
                vec![explanation]
            }
        });
    let reason_text = if reasons.is_empty() {
        "—".to_string()
    } else {
        reasons.join("；")
    };
    let make_handler = || {
        let weak = weak.clone();
        let item = item.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            if let Some(view) = weak.upgrade() {
                let item = item.clone();
                view.update(cx, |this, cx| this.open_dragon_detail(item, cx));
            }
        }
    };
    let first_content = v_flex()
        .min_w_0()
        .gap(px(1.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_xs()
                .font_medium()
                .child(name),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(11.))
                .text_color(c.muted_fg)
                .child(format!("{code} · {date_label}")),
        );
    let data_cells = vec![
        (format_seat_amount(net), c.pct(net), cols.w(1), true),
        (
            pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
            c.pct(pct),
            cols.w(2),
            true,
        ),
        (reason_text, c.secondary_fg, cols.w(3), false),
    ];
    let mut cells = vec![common::cell_clickable(
        SharedString::from(format!("lhb-{idx}-name")),
        first_content,
        0.0,
        false,
        make_handler(),
    )];
    for (col, (text, color, width, right)) in data_cells.into_iter().enumerate() {
        cells.push(common::cell_clickable(
            SharedString::from(format!("lhb-{idx}-c{col}")),
            div()
                .min_w_0()
                .truncate()
                .text_xs()
                .text_color(color)
                .child(text),
            width,
            right,
            make_handler(),
        ));
    }
    common::table_row(SharedString::from(format!("lhb-row-{idx}")), c.hover, cells)
}

fn stock_flow_row(
    weak: &WeakEntity<MarketView>,
    idx: usize,
    item: &Value,
    c: Palette,
    cols: &common::TableCols,
) -> TableRow {
    let code = s(item, "symbol").to_string();
    let name = s(item, "name").to_string();
    let display_code = s(item, "code").to_string();
    let pct = num(item, "change_percent");
    let make_handler = || {
        let weak = weak.clone();
        let item = item.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            if let Some(view) = weak.upgrade() {
                let item = item.clone();
                view.update(cx, |this, cx| this.open_stock_flow_detail(item, cx));
            }
        }
    };
    let name_content = v_flex()
        .min_w_0()
        .child(div().min_w_0().truncate().text_xs().child(name));
    let data_cells = vec![
        (format::fmt_price(num(item, "price")), c.pct(pct), cols.w(2)),
        (
            pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
            c.pct(pct),
            cols.w(3),
        ),
        (
            format::fmt_yuan_compact(num(item, "main_net").unwrap_or(0.)),
            c.pct(num(item, "main_net")),
            cols.w(4),
        ),
        (
            num(item, "main_net_ratio")
                .map(|v| format!("{v:.2}%"))
                .unwrap_or_else(|| "—".into()),
            c.pct(num(item, "main_net_ratio")),
            cols.w(5),
        ),
        (
            format::fmt_yuan_compact(num(item, "super_large_net").unwrap_or(0.)),
            c.pct(num(item, "super_large_net")),
            cols.w(6),
        ),
    ];
    let mut cells = vec![
        common::cell_clickable(
            SharedString::from(format!("flow-{idx}-name")),
            name_content,
            0.0,
            false,
            make_handler(),
        ),
        common::cell_clickable(
            SharedString::from(format!("flow-{idx}-code")),
            div()
                .text_size(px(11.))
                .text_color(c.muted_fg)
                .child(display_code),
            cols.w(1),
            false,
            make_handler(),
        ),
    ];
    for (col, (text, color, width)) in data_cells.into_iter().enumerate() {
        cells.push(common::cell_clickable(
            SharedString::from(format!("flow-{idx}-c{col}")),
            div().text_xs().text_color(color).child(text),
            width,
            true,
            make_handler(),
        ));
    }
    let _ = code;
    common::table_row(
        SharedString::from(format!("flow-row-{idx}")),
        c.hover,
        cells,
    )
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
    code_width: f32,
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
    // 名称、代码各占一列：代码固定宽（11px 浅色），列宽可各自拖动；带涨停原因这类
    // 补充信息时名称列占第二行。
    let name_content = v_flex()
        .min_w_0()
        .gap(px(1.))
        .child(div().min_w_0().truncate().text_xs().child(name.clone()))
        .when_some(subtitle, |this, sub| {
            this.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(c.muted_fg)
                    .child(sub),
            )
        });
    let mut table_cells = vec![
        common::cell_clickable(
            SharedString::from(format!("{prefix}-{idx}-name")),
            name_content,
            0.0,
            false,
            make_handler(),
        ),
        common::cell_clickable(
            SharedString::from(format!("{prefix}-{idx}-code")),
            div()
                .text_size(px(11.))
                .text_color(c.muted_fg)
                .child(code_display.to_string()),
            code_width,
            false,
            make_handler(),
        ),
    ];
    for (col, (text, color, width)) in cells.into_iter().enumerate() {
        table_cells.push(common::cell_clickable(
            SharedString::from(format!("{prefix}-{idx}-c{col}")),
            div().text_xs().text_color(color).child(text),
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

fn data_freshness(value: Option<&Value>, c: Palette) -> AnyElement {
    let mut row = h_flex()
        .gap(px(6.))
        .items_center()
        .text_xs()
        .text_color(c.muted_fg);
    if let Some(value) = value {
        if value.get("stale").and_then(Value::as_bool).unwrap_or(false) {
            row = row.child(common::chip("缓存数据", c.warning, c.muted));
        }
        if let Some(ts) = value.get("generated_at").and_then(Value::as_i64) {
            if let Some(dt) = chrono::DateTime::from_timestamp(ts, 0) {
                row = row.child(format!(
                    "{} 更新",
                    dt.with_timezone(&chrono::Local).format("%H:%M:%S")
                ));
            }
        }
    }
    row.into_any_element()
}

fn dedup_and_sort_stock_ranking(items: &mut Vec<Value>, order: &str) {
    let mut seen: HashSet<String> = HashSet::new();
    items.retain(|item| {
        let symbol = s(item, "symbol").to_string();
        if symbol.is_empty() {
            return true;
        }
        seen.insert(symbol)
    });
    let descending = order != "losers";
    items.sort_by(|a, b| {
        let av = num(a, "change_percent").filter(|v| v.is_finite());
        let bv = num(b, "change_percent").filter(|v| v.is_finite());
        match (av, bv) {
            (None, None) => std::cmp::Ordering::Equal,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
            (Some(a), Some(b)) => {
                if descending {
                    b.total_cmp(&a)
                } else {
                    a.total_cmp(&b)
                }
            }
        }
    });
}

fn scroll_near_bottom(handle: &ScrollHandle) -> bool {
    let max = handle.max_offset().y;
    if max <= px(0.) {
        return false;
    }
    let offset = handle.offset().y;
    max + offset <= px(160.)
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
