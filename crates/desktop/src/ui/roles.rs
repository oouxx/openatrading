//! 模拟盘页：角色账户、持仓、成交流水、平仓记录与下单面板。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::{Datelike, NaiveDate};
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled, Subscription,
    Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _, Toggle, ToggleGroup, ToggleVariants as _},
    calendar::Date as PickerDate,
    chart::LineChart,
    date_picker::{DatePicker, DatePickerEvent, DatePickerState},
    form::{field, v_form},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    tab::{Tab, TabBar},
    table::{Table, TableCell, TableRow},
    v_flex, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _,
};
use gpui_kit::*;
use serde_json::{json, Value};

use crate::backend::{Backend, SubscriptionGuard};
use crate::format;
use crate::state::ActiveStockState;
use crate::theme::{palette, Palette};
use crate::ui::common;
use crate::ui::streams::{is_index_symbol, normalize_symbol, pick_symbol_payload};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoleTab {
    Positions,
    Trades,
    Closed,
    Performance,
}

impl RoleTab {
    const ALL: [RoleTab; 4] = [
        RoleTab::Positions,
        RoleTab::Trades,
        RoleTab::Closed,
        RoleTab::Performance,
    ];
    fn label(self) -> &'static str {
        match self {
            RoleTab::Positions => "当前持仓",
            RoleTab::Trades => "成交流水",
            RoleTab::Closed => "平仓记录",
            RoleTab::Performance => "区间收益",
        }
    }
    fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
    fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or(RoleTab::Positions)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PnlDimension {
    Today,
    Month,
    Quarter,
    Year,
    All,
    Custom,
}

impl PnlDimension {
    const ALL: [PnlDimension; 6] = [
        PnlDimension::Today,
        PnlDimension::Month,
        PnlDimension::Quarter,
        PnlDimension::Year,
        PnlDimension::All,
        PnlDimension::Custom,
    ];
    fn label(self) -> &'static str {
        match self {
            PnlDimension::Today => "当日",
            PnlDimension::Month => "本月",
            PnlDimension::Quarter => "近三月",
            PnlDimension::Year => "今年",
            PnlDimension::All => "全部",
            PnlDimension::Custom => "自定义",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PnlView {
    Curve,
    Calendar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PnlMetric {
    Pct,
    Amount,
    Equity,
}

impl PnlMetric {
    fn label(self) -> &'static str {
        match self {
            PnlMetric::Pct => "收益率",
            PnlMetric::Amount => "盈亏金额",
            PnlMetric::Equity => "总资产",
        }
    }
    fn calendar_label(self) -> &'static str {
        match self {
            PnlMetric::Pct => "每日收益",
            PnlMetric::Amount => "每日盈亏",
            PnlMetric::Equity => "总资产",
        }
    }
}

#[derive(Clone)]
struct PnlChartPoint {
    label: String,
    value: f64,
}

fn today_str() -> String {
    openatrading_core::utils::time::beijing_now()
        .format("%Y-%m-%d")
        .to_string()
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn last_day_of_month(year: i32, month: i32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn add_months(date: &str, delta: i32) -> String {
    let year: i32 = date.get(..4).and_then(|v| v.parse().ok()).unwrap_or(2024);
    let month: i32 = date.get(5..7).and_then(|v| v.parse().ok()).unwrap_or(1);
    let day: u32 = date.get(8..10).and_then(|v| v.parse().ok()).unwrap_or(1);
    let total = year * 12 + (month - 1) + delta;
    let new_year = total.div_euclid(12);
    let new_month = total.rem_euclid(12) + 1;
    let new_day = day.min(last_day_of_month(new_year, new_month));
    format!("{new_year:04}-{new_month:02}-{new_day:02}")
}

fn month_end(month: &str) -> String {
    let year: i32 = month.get(..4).and_then(|v| v.parse().ok()).unwrap_or(2024);
    let mon: i32 = month.get(5..7).and_then(|v| v.parse().ok()).unwrap_or(1);
    format!("{month}-{:02}", last_day_of_month(year, mon))
}

fn month_start(date: &str) -> String {
    format!("{}-01", date.get(..7).unwrap_or(date))
}

#[derive(Clone, Debug)]
struct RoleEntry {
    name: String,
    display_name: String,
    readonly: bool,
    initial_capital: f64,
}

impl RoleEntry {
    fn label(&self) -> String {
        if self.display_name.trim().is_empty() {
            self.name.clone()
        } else {
            self.display_name.clone()
        }
    }
}

#[derive(Clone, Debug)]
struct SearchItem {
    code: String,
    name: String,
    symbol: Option<String>,
}

pub struct RolesView {
    backend: Arc<Backend>,
    active_stock: Entity<ActiveStockState>,
    embedded: bool,
    trade_only: bool,
    roles: Vec<RoleEntry>,
    selected: Option<String>,
    roles_loading: bool,
    roles_error: Option<String>,
    account: Option<Value>,
    positions: Vec<Value>,
    trades: Vec<Value>,
    closed: Vec<Value>,
    data_loading: bool,
    data_error: Option<String>,
    data_gen: u64,
    last_live_at: Instant,
    last_roles_at: Instant,
    role_tab: RoleTab,
    // PnL analysis
    pnl: Option<Value>,
    pnl_loading: bool,
    pnl_error: Option<String>,
    pnl_dimension: PnlDimension,
    pnl_view: PnlView,
    pnl_metric: PnlMetric,
    pnl_month: String,
    pnl_from: Entity<DatePickerState>,
    pnl_to: Entity<DatePickerState>,
    pnl_gen: u64,
    // Create form
    show_create: bool,
    new_name: Entity<InputState>,
    new_display: Entity<InputState>,
    new_capital: Entity<InputState>,
    create_error: Option<String>,
    // Trade ticket
    trade_side: &'static str,
    trade_symbol: Entity<InputState>,
    trade_symbol_expected: Option<String>,
    trade_shares: Entity<InputState>,
    trade_price: Entity<InputState>,
    picked_symbol: Option<(String, String)>,
    trade_results: Vec<SearchItem>,
    trade_search_gen: u64,
    trade_quote: Option<Value>,
    trade_message: Option<(bool, String)>,
    submitting: bool,
    trade_guard: Option<SubscriptionGuard>,
    _subs: Vec<Subscription>,
}

impl RolesView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
    ) -> Self {
        Self::build(window, cx, backend, active_stock, false, false)
    }

    pub fn new_pane(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
    ) -> Self {
        Self::build(window, cx, backend, active_stock, true, false)
    }

    pub fn new_trade(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
    ) -> Self {
        Self::build(window, cx, backend, active_stock, true, true)
    }

    fn build(
        window: &mut Window,
        cx: &mut Context<Self>,
        backend: Arc<Backend>,
        active_stock: Entity<ActiveStockState>,
        embedded: bool,
        trade_only: bool,
    ) -> Self {
        let new_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("角色名（唯一标识，英文/数字）"));
        let new_display = cx.new(|cx| InputState::new(window, cx).placeholder("显示名称"));
        let new_capital =
            cx.new(|cx| InputState::new(window, cx).placeholder("初始资金（元，默认 1000000）"));
        let trade_symbol = cx.new(|cx| InputState::new(window, cx).placeholder("搜索代码或名称"));
        let trade_shares =
            cx.new(|cx| InputState::new(window, cx).placeholder("股数（100 的整数倍）"));
        let trade_price = cx.new(|cx| InputState::new(window, cx).placeholder("成交价"));
        let today = today_str();
        let month = today.get(..7).unwrap_or("").to_string();
        let pnl_from = Self::new_pnl_picker(window, &month_start(&today), cx);
        let pnl_to = Self::new_pnl_picker(window, &today, cx);
        let pnl_from_sub = Self::subscribe_pnl_picker(&pnl_from, window, cx);
        let pnl_to_sub = Self::subscribe_pnl_picker(&pnl_to, window, cx);
        let sym_sub = cx.subscribe_in(
            &trade_symbol,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = state.read(cx).value().to_string();
                    if this.trade_symbol_expected.as_deref() == Some(text.as_str()) {
                        this.trade_symbol_expected = None;
                        return;
                    }
                    this.trade_symbol_expected = None;
                    this.trade_results.clear();
                    if this.picked_symbol.is_some() {
                        this.picked_symbol = None;
                        this.trade_quote = None;
                        this.trade_guard = None;
                        this.trade_message = None;
                    }
                    this.search_trade_symbol(text, cx);
                }
            },
        );
        let active_sub = cx.observe_in(&active_stock, window, |this, _, window, cx| {
            if this.trade_only {
                this.sync_trade_stock(window, cx);
            }
            cx.notify();
        });
        let mut view = Self {
            backend,
            active_stock,
            embedded,
            trade_only,
            roles: Vec::new(),
            selected: None,
            roles_loading: true,
            roles_error: None,
            account: None,
            positions: Vec::new(),
            trades: Vec::new(),
            closed: Vec::new(),
            data_loading: false,
            data_error: None,
            data_gen: 0,
            last_live_at: Instant::now(),
            last_roles_at: Instant::now(),
            role_tab: RoleTab::Positions,
            pnl: None,
            pnl_loading: false,
            pnl_error: None,
            pnl_dimension: PnlDimension::Month,
            pnl_view: PnlView::Curve,
            pnl_metric: PnlMetric::Pct,
            pnl_month: month,
            pnl_from,
            pnl_to,
            pnl_gen: 0,
            show_create: false,
            new_name,
            new_display,
            new_capital,
            create_error: None,
            trade_side: "buy",
            trade_symbol,
            trade_symbol_expected: None,
            trade_shares,
            trade_price,
            picked_symbol: None,
            trade_results: Vec::new(),
            trade_search_gen: 0,
            trade_quote: None,
            trade_message: None,
            submitting: false,
            trade_guard: None,
            _subs: vec![sym_sub, active_sub, pnl_from_sub, pnl_to_sub],
        };
        if view.trade_only {
            view.sync_trade_stock(window, cx);
        }
        view.load_roles(cx);
        view
    }

    fn new_pnl_picker(
        window: &mut Window,
        date_text: &str,
        cx: &mut Context<Self>,
    ) -> Entity<DatePickerState> {
        let date = parse_picker_date(date_text);
        cx.new(|cx| {
            let mut state = DatePickerState::new(window, cx)
                .date_format("%Y-%m-%d")
                .first_day_of_week(jiff::civil::Weekday::Monday);
            if let Some(date) = date {
                state.set_date(PickerDate::from(date), window, cx);
            }
            state
        })
    }

    fn subscribe_pnl_picker(
        picker: &Entity<DatePickerState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            picker,
            window,
            |this, _, event: &DatePickerEvent, _window, cx| {
                if matches!(event, DatePickerEvent::Change(_))
                    && this.role_tab == RoleTab::Performance
                    && this.pnl_dimension == PnlDimension::Custom
                {
                    this.load_pnl(cx);
                }
            },
        )
    }

    fn sync_trade_stock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stock = self.active_stock.read(cx).stock.clone();
        let blocked_index = stock.as_ref().is_some_and(|stock| {
            let symbol = normalize_symbol(&stock.code);
            is_index_symbol(&symbol)
        });
        let next = if blocked_index {
            None
        } else {
            stock.map(|stock| (normalize_symbol(&stock.code), stock.name))
        };
        let current = self
            .picked_symbol
            .as_ref()
            .map(|(code, name)| (normalize_symbol(code), name.clone()));
        if current == next && !(blocked_index && self.trade_message.is_none()) {
            return;
        }
        self.picked_symbol = next.clone();
        self.trade_results.clear();
        self.trade_message = if blocked_index {
            Some((false, "指数不可交易，请搜索个股".into()))
        } else {
            None
        };
        self.trade_quote = None;
        match next {
            Some((symbol, name)) => {
                let display = format!("{name} {symbol}");
                self.trade_symbol_expected = Some(display.clone());
                self.trade_symbol.update(cx, |state, cx| {
                    state.set_value(display, window, cx);
                });
                self.trade_price.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                });
                self.subscribe_trade_quote(symbol, window, cx);
            }
            None => {
                self.trade_symbol_expected = None;
                self.trade_symbol.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                });
                self.trade_price.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                });
                self.trade_guard = None;
            }
        }
        cx.notify();
    }

    fn load_roles(&mut self, cx: &mut Context<Self>) {
        self.roles_loading = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.roles().await;
            let _ = this.update(cx, |view, cx| {
                view.roles_loading = false;
                match res {
                    Ok(value) => {
                        view.roles = parse_roles(&value);
                        view.roles_error = None;
                        let still_valid = view
                            .selected
                            .as_deref()
                            .map(|name| view.roles.iter().any(|r| r.name == name))
                            .unwrap_or(false);
                        if !still_valid {
                            view.selected = view.roles.first().map(|r| r.name.clone());
                            view.load_role_data(cx);
                        }
                    }
                    Err(e) => view.roles_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_role_data(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.selected.clone() else {
            self.account = None;
            self.positions.clear();
            self.trades.clear();
            self.closed.clear();
            return;
        };
        self.data_gen = self.data_gen.wrapping_add(1);
        let gen = self.data_gen;
        self.data_loading = true;
        self.data_error = None;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let account = backend.role_account(name.clone()).await;
            let positions = backend.role_positions(name.clone()).await;
            let trades = backend.role_trades(name.clone(), 100).await;
            let closed = backend.role_history(name.clone(), 100).await;
            let _ = this.update(cx, |view, cx| {
                if view.data_gen != gen {
                    return;
                }
                view.data_loading = false;
                let mut errors = Vec::new();
                match account {
                    Ok(v) => {
                        view.account = Some(v);
                        view.data_error = None;
                    }
                    Err(e) => {
                        view.account = None;
                        errors.push(format!("账户：{e}"));
                    }
                }
                match positions {
                    Ok(v) => view.positions = as_array(v),
                    Err(e) => errors.push(format!("持仓：{e}")),
                }
                match trades {
                    Ok(v) => view.trades = as_array(v),
                    Err(e) => errors.push(format!("成交：{e}")),
                }
                match closed {
                    Ok(v) => view.closed = as_array(v),
                    Err(e) => errors.push(format!("平仓：{e}")),
                }
                if !errors.is_empty() {
                    view.data_error = Some(errors.join("；"));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 模拟盘可见时的定时刷新：账户/持仓每 30 秒，区间收益 60 秒，角色列表 60 秒。
    pub(crate) fn poll_refresh(&mut self, cx: &mut Context<Self>) {
        if self.trade_only || self.data_loading {
            return;
        }
        let now = Instant::now();
        if self.selected.is_some()
            && now.duration_since(self.last_live_at) >= Duration::from_secs(30)
        {
            self.last_live_at = now;
            self.load_role_data(cx);
            if self.role_tab == RoleTab::Performance && !self.pnl_loading {
                self.load_pnl(cx);
            }
        }
        if now.duration_since(self.last_roles_at) >= Duration::from_secs(60) {
            self.last_roles_at = now;
            self.load_roles(cx);
        }
    }

    fn select_role(&mut self, name: String, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(name.as_str()) {
            return;
        }
        self.selected = Some(name);
        self.account = None;
        self.positions.clear();
        self.trades.clear();
        self.closed.clear();
        self.pnl = None;
        self.pnl_error = None;
        self.trade_message = None;
        self.last_live_at = Instant::now();
        self.load_role_data(cx);
        if self.role_tab == RoleTab::Performance {
            self.load_pnl(cx);
        }
        cx.notify();
    }

    fn set_role_tab(&mut self, tab: RoleTab, cx: &mut Context<Self>) {
        self.role_tab = tab;
        if tab == RoleTab::Performance {
            self.load_pnl(cx);
        }
        cx.notify();
    }

    fn pnl_range(&self, cx: &Context<Self>) -> (String, String) {
        let today = today_str();
        if self.pnl_view == PnlView::Calendar {
            let from = format!("{}-01", self.pnl_month);
            let end = month_end(&self.pnl_month);
            let to = if end > today { today } else { end };
            return (from, to);
        }
        match self.pnl_dimension {
            PnlDimension::Today => (today.clone(), today),
            PnlDimension::Month => (month_start(&today), today),
            PnlDimension::Quarter => (add_months(&today, -3), today),
            PnlDimension::Year => (format!("{}-01-01", &today[..4]), today),
            PnlDimension::All => ("2000-01-01".into(), today),
            PnlDimension::Custom => {
                let from = self
                    .pnl_from
                    .read(cx)
                    .date_time()
                    .format("%Y-%m-%d")
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                let to = self
                    .pnl_to
                    .read(cx)
                    .date_time()
                    .format("%Y-%m-%d")
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                let from = if from.is_empty() {
                    month_start(&today)
                } else {
                    from
                };
                let to = if to.is_empty() { today } else { to };
                if from > to {
                    (to, from)
                } else {
                    (from, to)
                }
            }
        }
    }

    fn load_pnl(&mut self, cx: &mut Context<Self>) {
        let Some(role) = self.selected.clone() else {
            return;
        };
        self.pnl_gen = self.pnl_gen.wrapping_add(1);
        let gen = self.pnl_gen;
        self.pnl_loading = true;
        self.pnl_error = None;
        let (from, to) = self.pnl_range(cx);
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend
                .role_pnl_calendar(role, Some(from), Some(to), Some("day".to_string()))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.pnl_gen != gen {
                    return;
                }
                view.pnl_loading = false;
                match res {
                    Ok(value) => {
                        view.pnl = Some(value);
                        view.pnl_error = None;
                    }
                    Err(e) => view.pnl_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn create_role(&mut self, cx: &mut Context<Self>) {
        let name = self.new_name.read(cx).value().trim().to_string();
        let display = self.new_display.read(cx).value().trim().to_string();
        let capital_text = self.new_capital.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.create_error = Some("请填写角色名".into());
            cx.notify();
            return;
        }
        let display = if display.is_empty() {
            name.clone()
        } else {
            display
        };
        let capital = if capital_text.is_empty() {
            None
        } else {
            match capital_text.parse::<f64>() {
                Ok(v) if v > 0. => Some(v),
                _ => {
                    self.create_error = Some("初始资金必须是正数".into());
                    cx.notify();
                    return;
                }
            }
        };
        let backend = self.backend.clone();
        let payload = json!({
            "name": name,
            "display_name": display,
            "initial_capital": capital,
        });
        cx.spawn(async move |this, cx| {
            let res = backend
                .create_role(
                    payload
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    payload
                        .get("display_name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    payload.get("initial_capital").and_then(Value::as_f64),
                )
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        view.show_create = false;
                        view.create_error = None;
                        view.selected = Some(name.clone());
                        view.load_roles(cx);
                        view.load_role_data(cx);
                    }
                    Err(e) => view.create_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_role_action(
        &mut self,
        action: &'static str,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let weak_ok = weak.clone();
            let reset_name = name.clone();
            let is_reset = action == "reset";
            let title = if is_reset {
                "重置账户"
            } else {
                "删除角色"
            };
            let description = if is_reset {
                format!("将清空角色「{name}」的全部持仓与成交流水，历史不可恢复。")
            } else {
                format!("将删除角色「{name}」及其全部交易数据。")
            };
            alert
                .title(title)
                .description(SharedString::from(description))
                .ok_text(if is_reset {
                    "确认重置"
                } else {
                    "确认删除"
                })
                .cancel_text("取消")
                .show_cancel(true)
                .on_ok(move |_, _, cx| {
                    if let Some(root) = weak_ok.clone().upgrade() {
                        root.update(cx, |this, cx| {
                            this.confirm_action(action, reset_name.clone(), cx);
                        });
                    }
                    true
                })
        });
    }

    fn confirm_action(&mut self, action: &'static str, name: String, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let reset_name = name.clone();
        cx.spawn(async move |this, cx| {
            let res = if action == "reset" {
                backend.reset_role(reset_name.clone()).await
            } else {
                backend.delete_role(reset_name.clone()).await
            };
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        if action == "delete" {
                            if view.selected.as_deref() == Some(reset_name.as_str()) {
                                view.selected = None;
                                view.account = None;
                                view.positions.clear();
                                view.trades.clear();
                                view.closed.clear();
                            }
                            view.load_roles(cx);
                        } else {
                            view.load_role_data(cx);
                        }
                        view.data_error = None;
                    }
                    Err(e) => view.data_error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn search_trade_symbol(&mut self, query: String, cx: &mut Context<Self>) {
        self.trade_search_gen = self.trade_search_gen.wrapping_add(1);
        let gen = self.trade_search_gen;
        let q = query.trim().to_string();
        if q.is_empty() {
            self.trade_results.clear();
            cx.notify();
            return;
        }
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let res = backend.search_stocks(q).await;
            let _ = this.update(cx, |view, cx| {
                if view.trade_search_gen != gen {
                    return;
                }
                if let Ok(value) = res {
                    view.trade_results = parse_search(&value);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn pick_trade_symbol(&mut self, item: SearchItem, window: &mut Window, cx: &mut Context<Self>) {
        let symbol = item
            .symbol
            .clone()
            .unwrap_or_else(|| normalize_symbol(&item.code));
        let display = format!("{} {}", item.name, item.code);
        self.picked_symbol = Some((symbol.clone(), item.name.clone()));
        self.trade_results.clear();
        self.trade_message = None;
        self.trade_quote = None;
        self.trade_symbol_expected = Some(display.clone());
        self.trade_symbol.update(cx, |state, cx| {
            state.set_value(display, window, cx);
        });
        self.trade_price
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.subscribe_trade_quote(symbol, window, cx);
        cx.notify();
    }

    fn subscribe_trade_quote(
        &mut self,
        symbol: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trade_guard = None;
        let sym = normalize_symbol(&symbol);
        let backend = self.backend.clone();
        let (mut rx, guard) = backend.subscribe_realtime(vec![sym.clone()]);
        self.trade_guard = Some(guard);
        let target = sym.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut filled = false;
            while let Some(msg) = rx.recv().await {
                let Ok(text) = msg else { continue };
                let Ok(value) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let Some(quote) = pick_symbol_payload(&value, &target) else {
                    continue;
                };
                let last_px = quote.get("last_px").and_then(Value::as_f64).unwrap_or(0.);
                let should_fill = !filled && last_px > 0.;
                if should_fill {
                    filled = true;
                }
                let quote_for_view = quote.clone();
                let _ = this.update_in(cx, |view, window, cx| {
                    view.trade_quote = Some(quote_for_view);
                    if should_fill {
                        let price_text = format!("{last_px:.2}");
                        let current = view.trade_price.read(cx).value().trim().to_string();
                        if current.is_empty() {
                            view.trade_price.update(cx, |state, cx| {
                                state.set_value(price_text, window, cx);
                            });
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn submit_trade(&mut self, cx: &mut Context<Self>) {
        if self.submitting {
            return;
        }
        let Some(role) = self.selected.clone() else {
            self.trade_message = Some((false, "请先选择角色".into()));
            cx.notify();
            return;
        };
        let Some((symbol, stock_name)) = self.picked_symbol.clone() else {
            self.trade_message = Some((false, "请先选择股票".into()));
            cx.notify();
            return;
        };
        let shares: f64 = match self.trade_shares.read(cx).value().trim().parse::<f64>() {
            Ok(v) if v.is_finite() && v > 0. && v.fract().abs() < f64::EPSILON => v,
            _ => {
                self.trade_message = Some((false, "请填写正整数股数".into()));
                cx.notify();
                return;
            }
        };
        let price: f64 = match self.trade_price.read(cx).value().trim().parse::<f64>() {
            Ok(v) if v.is_finite() && v > 0. => v,
            _ => {
                self.trade_message = Some((false, "请填写正确的成交价".into()));
                cx.notify();
                return;
            }
        };
        let side = self.trade_side;
        if side == "buy" && (shares % BOARD_LOT).abs() > 1e-9 {
            self.trade_message = Some((false, "股数必须是 100 的整数倍".into()));
            cx.notify();
            return;
        }
        if side == "sell" {
            let target = normalize_symbol(&symbol);
            let Some(position) = self
                .positions
                .iter()
                .find(|p| normalize_symbol(js(p, "symbol")) == target)
            else {
                self.trade_message = Some((false, "当前没有该股票持仓".into()));
                cx.notify();
                return;
            };
            let available = position
                .get("available_shares")
                .and_then(Value::as_f64)
                .unwrap_or(0.);
            if available <= 0. {
                self.trade_message = Some((false, "当前没有可卖股份（T+1）".into()));
                cx.notify();
                return;
            }
            if shares > available {
                self.trade_message = Some((false, format!("最多可卖 {available:.0} 股")));
                cx.notify();
                return;
            }
        }
        self.submitting = true;
        self.trade_message = None;
        let backend = self.backend.clone();
        let payload = json!({
            "side": side,
            "symbol": symbol,
            "stock_name": stock_name,
            "shares": shares,
            "price": price,
        });
        cx.spawn(async move |this, cx| {
            let res = backend.place_order(role, payload).await;
            let _ = this.update(cx, |view, cx| {
                view.submitting = false;
                match res {
                    Ok(_) => {
                        view.trade_message = Some((
                            true,
                            format!(
                                "{}成功：{stock_name} {shares:.0} 股 @ {price:.2}",
                                if side == "buy" { "买入" } else { "卖出" }
                            ),
                        ));
                        view.load_role_data(cx);
                    }
                    Err(e) => view.trade_message = Some((false, e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let selected = self.selected.clone();
        h_flex()
            .w_full()
            .px(px(20.))
            .pt(px(18.))
            .pb(px(10.))
            .gap(px(10.))
            .items_center()
            .flex_wrap()
            .when(!self.embedded, |this| {
                this.child(
                    v_flex()
                        .gap(px(2.))
                        .child(div().text_xl().font_semibold().child("模拟盘"))
                        .child(
                            div()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child("手动记账 · T+1 · 不计手续费"),
                        ),
                )
            })
            .child(div().flex_1())
            .children(self.roles.iter().map(|role| {
                let active = selected.as_deref() == Some(role.name.as_str());
                let name = role.name.clone();
                Button::new(SharedString::from(format!("role-{}", role.name)))
                    .small()
                    .when(active, |b| b.primary())
                    .when(!active, |b| b.outline())
                    .label(role.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_role(name.clone(), cx);
                    }))
            }))
            .child(
                Button::new("show-create-role")
                    .ghost()
                    .small()
                    .icon(IconName::Plus)
                    .label("新建角色")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_create = !this.show_create;
                        this.create_error = None;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("refresh-roles")
                    .ghost()
                    .small()
                    .icon(IconName::RefreshCw)
                    .label("刷新")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.load_roles(cx);
                        this.load_role_data(cx);
                    })),
            )
            .into_any_element()
    }

    fn render_create_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        v_flex()
            .w_full()
            .mx(px(20.))
            .mb(px(10.))
            .child(
                GroupBox::new()
                    .outline()
                    .title(div().text_sm().font_medium().child("新建角色"))
                    .content_style(StyleRefinement::default().p_3())
                    .child(
                        v_form()
                            .gap(px(8.))
                            .columns(3)
                            .child(
                                field()
                                    .label("角色名")
                                    .child(Input::new(&self.new_name).small()),
                            )
                            .child(
                                field()
                                    .label("显示名称")
                                    .child(Input::new(&self.new_display).small()),
                            )
                            .child(
                                field()
                                    .label("初始资金")
                                    .child(Input::new(&self.new_capital).small()),
                            )
                            .footer(
                                h_flex()
                                    .gap(px(8.))
                                    .child(
                                        Button::new("create-role-submit")
                                            .primary()
                                            .small()
                                            .label("创建")
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.create_role(cx)),
                                            ),
                                    )
                                    .child(
                                        Button::new("create-role-cancel")
                                            .ghost()
                                            .small()
                                            .label("取消")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.show_create = false;
                                                this.create_error = None;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .when_some(self.create_error.clone(), |this, err| {
                        this.child(div().text_xs().text_color(c.danger).child(err))
                    }),
            )
            .into_any_element()
    }

    fn render_data(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        if self.selected.is_none() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(common::empty_block(
                    "还没有角色",
                    Some("点击右上角「新建角色」创建第一个模拟盘账户".into()),
                    Some(IconName::Wallet),
                ))
                .into_any_element();
        }
        if self.data_loading && self.account.is_none() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(common::loading_state("加载中…", cx))
                .into_any_element();
        }
        let account = self.account.clone().unwrap_or(Value::Null);
        let num = |k: &str| account.get(k).and_then(Value::as_f64);
        let total_pnl = num("total_pnl");
        let total_pct = num("total_pnl_pct");
        let complete = account
            .get("valuation_complete")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let current_role = self
            .roles
            .iter()
            .find(|r| Some(r.name.as_str()) == self.selected.as_deref())
            .cloned();

        let mut fixed: Vec<AnyElement> = Vec::new();
        let mut body: Vec<AnyElement> = Vec::new();

        fixed.push(
            h_flex()
                .w_full()
                .gap(px(10.))
                .flex_wrap()
                .child(stat_card(
                    "总资产",
                    format!("¥{}", format::fmt_money(num("equity").unwrap_or(0.))),
                    c.fg,
                    c,
                ))
                .child(stat_card(
                    "可用资金",
                    format!("¥{}", format::fmt_money(num("cash").unwrap_or(0.))),
                    c.fg,
                    c,
                ))
                .child(stat_card(
                    "持仓市值",
                    format!("¥{}", format::fmt_money(num("market_value").unwrap_or(0.))),
                    c.fg,
                    c,
                ))
                .child(stat_card(
                    "总盈亏",
                    format!(
                        "{} ({})",
                        format::fmt_signed_money(total_pnl.unwrap_or(0.)),
                        total_pct.map(format::fmt_pct).unwrap_or_else(|| "—".into())
                    ),
                    c.pct(total_pnl),
                    c,
                ))
                .child(stat_card(
                    "浮动盈亏",
                    format::fmt_signed_money(num("unrealized_pnl").unwrap_or(0.)),
                    c.pct(num("unrealized_pnl")),
                    c,
                ))
                .child(stat_card(
                    "已实现盈亏",
                    format::fmt_signed_money(num("realized_pnl").unwrap_or(0.)),
                    c.pct(num("realized_pnl")),
                    c,
                ))
                .when(!complete, |this| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(c.warning)
                            .child("部分持仓行情缺失，市值与权益为不完整值"),
                    )
                })
                .into_any_element(),
        );

        if let Some(role) = current_role {
            if !role.readonly {
                let name_reset = role.name.clone();
                let name_del = role.name.clone();
                fixed.push(
                    h_flex()
                        .w_full()
                        .gap(px(6.))
                        .items_center()
                        .child(div().flex_1())
                        .child(
                            Button::new("role-open-reset")
                                .ghost()
                                .xsmall()
                                .icon(IconName::RotateCcw)
                                .label("重置账户")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.ask_role_action("reset", name_reset.clone(), window, cx);
                                })),
                        )
                        .child(
                            Button::new("role-open-delete")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Trash)
                                .label("删除角色")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.ask_role_action("delete", name_del.clone(), window, cx);
                                })),
                        )
                        .into_any_element(),
                );
            }
        }

        fixed.push(
            TabBar::new("roles-tabs")
                .w_full()
                .underline()
                .selected_index(self.role_tab.index())
                .on_click(cx.listener(|this, ix: &usize, _window, cx| {
                    this.set_role_tab(RoleTab::from_index(*ix), cx);
                }))
                .children(RoleTab::ALL.iter().map(|tab| Tab::new().label(tab.label())))
                .into_any_element(),
        );

        let weak = cx.weak_entity();

        if self.role_tab == RoleTab::Positions {
            // Positions
            let mut pos_rows: Vec<TableRow> = Vec::new();
            for (idx, p) in self.positions.iter().enumerate() {
                let symbol = js(p, "symbol").to_string();
                let name = js(p, "stock_name").to_string();
                let shares = p.get("shares").and_then(Value::as_f64).unwrap_or(0.);
                let available = p
                    .get("available_shares")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.);
                let cost = p.get("cost_price").and_then(Value::as_f64).unwrap_or(0.);
                let last = p.get("last_price").and_then(Value::as_f64);
                let mv = p.get("market_value").and_then(Value::as_f64);
                let pnl = p.get("unrealized_pnl").and_then(Value::as_f64);
                let pct = p.get("unrealized_pct").and_then(Value::as_f64);
                let opened = js(p, "opened_at").chars().take(10).collect::<String>();
                let weak_click = weak.clone();
                let click_code = symbol.clone();
                let click_name = name.clone();
                let handler = move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
                    if let Some(view) = weak_click.upgrade() {
                        let code = click_code.clone();
                        let name = click_name.clone();
                        view.update(cx, |this, cx| {
                            this.active_stock.update(cx, |state, cx| {
                                state.set(code, name, cx);
                            });
                        });
                    }
                };
                let first = v_flex()
                    .min_w_0()
                    .child(div().text_sm().child(name))
                    .child(div().text_xs().text_color(c.muted_fg).child(symbol.clone()));
                let cells = vec![
                    common::cell_clickable(
                        SharedString::from(format!("pos-{idx}-name")),
                        first,
                        0.0,
                        false,
                        handler,
                    ),
                    TableCell::new().w(px(104.)).child(
                        v_flex()
                            .gap(px(1.))
                            .child(div().text_sm().child(format!("{shares:.0}")))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(c.muted_fg)
                                    .child(format!("可卖 {available:.0}")),
                            ),
                    ),
                    TableCell::new().w(px(108.)).child(
                        v_flex()
                            .gap(px(1.))
                            .child(div().text_sm().child(format!("{cost:.2}")))
                            .child(
                                div().text_xs().text_color(c.pct(pct)).child(
                                    last.map(|v| format!("{v:.2}"))
                                        .unwrap_or_else(|| "—".into()),
                                ),
                            ),
                    ),
                    common::cell_text(format::fmt_compact(mv), c.fg, 100., true),
                    TableCell::new().w(px(130.)).child(
                        v_flex()
                            .items_end()
                            .gap(px(1.))
                            .child(
                                div().text_sm().text_color(c.pct(pnl)).child(
                                    pnl.map(format::fmt_signed_money)
                                        .unwrap_or_else(|| "—".into()),
                                ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(c.pct(pct))
                                    .child(pct.map(format::fmt_pct).unwrap_or_else(|| "—".into())),
                            ),
                    ),
                    TableCell::new().w(px(96.)).child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(if opened.is_empty() {
                                "—".into()
                            } else {
                                opened
                            }),
                    ),
                ];
                pos_rows.push(common::table_row(
                    SharedString::from(format!("pos-{idx}-{symbol}")),
                    c.hover,
                    cells,
                ));
            }
            if pos_rows.is_empty() {
                pos_rows.push(common::table_row(
                    "pos-empty",
                    c.hover,
                    vec![TableCell::new()
                        .col_span(6)
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("当前空仓")],
                ));
            }
            body.push(
                GroupBox::new()
                    .outline()
                    .title(section_title("持仓", c))
                    .content_style(StyleRefinement::default().p_0())
                    .child(
                        Table::new()
                            .id("positions-table")
                            .child(common::table_header(&[
                                ("名称 / 代码", 0.0),
                                ("持仓 / 可卖", 104.),
                                ("成本 / 现价", 108.),
                                ("市值", 100.),
                                ("浮动盈亏", 130.),
                                ("入场日期", 96.),
                            ]))
                            .child(common::table_body(pos_rows)),
                    )
                    .into_any_element(),
            );
        }

        if self.role_tab == RoleTab::Trades {
            // Trades
            let mut trade_rows: Vec<TableRow> = Vec::new();
            for (idx, t) in self.trades.iter().enumerate() {
                let side = js(t, "side");
                let pnl = t.get("realized_pnl").and_then(Value::as_f64);
                let cost = t.get("cost_price").and_then(Value::as_f64);
                let cells = vec![
                    trade_time_cell(js(t, "traded_at"), c),
                    common::cell_stacked(
                        js(t, "stock_name").to_string(),
                        js(t, "symbol").to_string(),
                        None,
                        c.fg,
                        c.muted_fg,
                    ),
                    common::cell_text(
                        if side == "buy" { "买入" } else { "卖出" },
                        if side == "buy" { c.up } else { c.down },
                        54.,
                        false,
                    ),
                    common::cell_text(
                        format!(
                            "{:.2}",
                            t.get("price").and_then(Value::as_f64).unwrap_or(0.)
                        ),
                        c.fg,
                        80.,
                        true,
                    ),
                    common::cell_text(
                        format!(
                            "{:.0}",
                            t.get("shares").and_then(Value::as_f64).unwrap_or(0.)
                        ),
                        c.fg,
                        76.,
                        true,
                    ),
                    common::cell_text(
                        cost.map(|v| format!("{v:.2}"))
                            .unwrap_or_else(|| "—".into()),
                        c.fg,
                        80.,
                        true,
                    ),
                    common::cell_text(
                        pnl.map(format::fmt_signed_money)
                            .unwrap_or_else(|| "—".into()),
                        c.pct(pnl),
                        108.,
                        true,
                    ),
                ];
                trade_rows.push(common::table_row(
                    SharedString::from(format!("trade-{idx}")),
                    c.hover,
                    cells,
                ));
            }
            if trade_rows.is_empty() {
                trade_rows.push(common::table_row(
                    "trade-empty",
                    c.hover,
                    vec![TableCell::new()
                        .col_span(7)
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("暂无成交流水")],
                ));
            }
            body.push(
                GroupBox::new()
                    .outline()
                    .title(section_title("成交流水", c))
                    .content_style(StyleRefinement::default().p_0())
                    .child(
                        Table::new()
                            .id("trades-table")
                            .child(common::table_header(&[
                                ("时间", 112.),
                                ("名称 / 代码", 0.0),
                                ("方向", 54.),
                                ("价格", 80.),
                                ("股数", 76.),
                                ("成本价", 80.),
                                ("已实现盈亏", 108.),
                            ]))
                            .child(common::table_body(trade_rows)),
                    )
                    .into_any_element(),
            );
        }

        if self.role_tab == RoleTab::Closed {
            // Closed positions
            let mut closed_rows: Vec<TableRow> = Vec::new();
            for (idx, h) in self.closed.iter().enumerate() {
                let pnl = h.get("realized_pnl").and_then(Value::as_f64);
                let pct = h.get("realized_pct").and_then(Value::as_f64);
                let cells = vec![
                    trade_time_cell(js(h, "closed_at"), c),
                    common::cell_stacked(
                        js(h, "stock_name").to_string(),
                        js(h, "symbol").to_string(),
                        None,
                        c.fg,
                        c.muted_fg,
                    ),
                    TableCell::new().w(px(108.)).child(
                        v_flex()
                            .items_end()
                            .child(div().text_sm().child(format!(
                                "{:.2}",
                                h.get("cost_price").and_then(Value::as_f64).unwrap_or(0.)
                            )))
                            .child(div().text_xs().text_color(c.muted_fg).child(format!(
                                "{:.2}",
                                h.get("exit_price").and_then(Value::as_f64).unwrap_or(0.)
                            ))),
                    ),
                    common::cell_text(
                        format!(
                            "{:.0}",
                            h.get("shares").and_then(Value::as_f64).unwrap_or(0.)
                        ),
                        c.fg,
                        76.,
                        true,
                    ),
                    TableCell::new().w(px(130.)).child(
                        v_flex()
                            .items_end()
                            .child(
                                div().text_sm().text_color(c.pct(pnl)).child(
                                    pnl.map(format::fmt_signed_money)
                                        .unwrap_or_else(|| "—".into()),
                                ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(c.pct(pct))
                                    .child(pct.map(format::fmt_pct).unwrap_or_else(|| "—".into())),
                            ),
                    ),
                ];
                closed_rows.push(common::table_row(
                    SharedString::from(format!("closed-{idx}")),
                    c.hover,
                    cells,
                ));
            }
            if closed_rows.is_empty() {
                closed_rows.push(common::table_row(
                    "closed-empty",
                    c.hover,
                    vec![TableCell::new()
                        .col_span(5)
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child("暂无平仓记录")],
                ));
            }
            body.push(
                GroupBox::new()
                    .outline()
                    .title(section_title("平仓记录", c))
                    .content_style(StyleRefinement::default().p_0())
                    .child(
                        Table::new()
                            .id("closed-table")
                            .child(common::table_header(&[
                                ("平仓时间", 112.),
                                ("名称 / 代码", 0.0),
                                ("成本 / 卖出", 108.),
                                ("股数", 76.),
                                ("已实现盈亏", 130.),
                            ]))
                            .child(common::table_body(closed_rows)),
                    )
                    .into_any_element(),
            );
        }

        if self.role_tab == RoleTab::Performance {
            body.push(self.render_pnl_panel(cx));
        }

        v_flex()
            .size_full()
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(20.))
                    .pb(px(8.))
                    .gap(px(12.))
                    .when_some(self.data_error.clone(), |this, err| {
                        this.child(div().text_xs().text_color(c.danger).child(err))
                    })
                    .children(fixed),
            )
            .child(
                v_flex()
                    .id("roles-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .px(px(20.))
                    .pb(px(20.))
                    .gap(px(12.))
                    .children(body),
            )
            .into_any_element()
    }

    fn render_pnl_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        if self.pnl_loading && self.pnl.is_none() {
            return v_flex()
                .w_full()
                .p(px(24.))
                .items_center()
                .child(common::loading_state("加载收益数据…", cx))
                .into_any_element();
        }
        if let Some(err) = self.pnl_error.clone() {
            return v_flex()
                .w_full()
                .p(px(20.))
                .gap(px(8.))
                .child(
                    div()
                        .text_sm()
                        .text_color(c.danger)
                        .child(format!("区间收益加载失败：{err}")),
                )
                .child(
                    Button::new("retry-pnl")
                        .outline()
                        .small()
                        .label("重试")
                        .on_click(cx.listener(|this, _, _, cx| this.load_pnl(cx))),
                )
                .into_any_element();
        }
        let Some(resp) = self.pnl.clone() else {
            return v_flex()
                .w_full()
                .p(px(24.))
                .items_center()
                .child(common::empty_block("暂无收益数据", None, None))
                .into_any_element();
        };
        let calendar = resp.get("calendar").cloned().unwrap_or(Value::Null);
        let summary = calendar.get("summary").cloned().unwrap_or(Value::Null);
        let points: Vec<Value> = calendar
            .get("points")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let trading_dates: HashSet<String> = calendar
            .get("trading_dates")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let benchmarks: Vec<Value> = calendar
            .get("benchmarks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let first_trade_date = calendar
            .get("first_trade_date")
            .and_then(Value::as_str)
            .map(str::to_string);
        let incomplete = calendar
            .get("incomplete")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let total_pct = summary
            .get("total_pct")
            .and_then(Value::as_f64)
            .unwrap_or(0.);
        let total_pnl = summary
            .get("total_pnl")
            .and_then(Value::as_f64)
            .unwrap_or(0.);
        let max_drawdown = summary
            .get("max_drawdown_pct")
            .and_then(Value::as_f64)
            .unwrap_or(0.);
        let win_days = summary.get("win_days").and_then(Value::as_u64).unwrap_or(0);
        let lose_days = summary
            .get("lose_days")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let trading_days = summary
            .get("trading_days")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let last_equity = points
            .last()
            .and_then(|p| p.get("equity").and_then(Value::as_f64))
            .unwrap_or(0.);
        let today = today_str();
        let (from, to) = self.pnl_range(cx);

        // Header summary.
        let shanghai = benchmarks
            .iter()
            .find(|b| b.get("name").and_then(Value::as_str) == Some("上证"));
        let shanghai_pct = shanghai.and_then(|b| b.get("pct").and_then(Value::as_f64));
        let excess = shanghai_pct.map(|pct| total_pct - pct);
        let other_benchmarks: Vec<Value> = benchmarks
            .iter()
            .filter(|b| b.get("name").and_then(Value::as_str) != Some("上证"))
            .cloned()
            .collect();
        let summary_label = if self.pnl_view == PnlView::Calendar {
            let year = self.pnl_month.get(..4).unwrap_or("");
            let month: i32 = self
                .pnl_month
                .get(5..7)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            format!("{year}年{month}月收益")
        } else if from == to {
            "当日收益".to_string()
        } else {
            "区间累计收益".to_string()
        };
        let header =
            v_flex()
                .w_full()
                .gap(px(4.))
                .p(px(16.))
                .child(div().text_xs().text_color(c.muted_fg).child(summary_label))
                .child(
                    div()
                        .text_2xl()
                        .font_semibold()
                        .text_color(c.pct(Some(total_pct)))
                        .child(format::fmt_pct(total_pct)),
                )
                .child(
                    h_flex()
                        .w_full()
                        .gap(px(20.))
                        .items_center()
                        .flex_wrap()
                        .child(kv_block(
                            "盈亏",
                            format::fmt_signed_money(total_pnl),
                            c.pct(Some(total_pnl)),
                            c,
                        ))
                        .child(kv_block(
                            "权益",
                            format!("¥{}", format::fmt_money(last_equity)),
                            c.fg,
                            c,
                        ))
                        .when_some(excess, |this, excess| {
                            this.child(kv_block(
                                "较上证",
                                format::fmt_pct(excess),
                                c.pct(Some(excess)),
                                c,
                            ))
                        }),
                )
                .when(!other_benchmarks.is_empty(), |this| {
                    this.child(
                        h_flex()
                            .w_full()
                            .gap(px(12.))
                            .flex_wrap()
                            .text_xs()
                            .children(other_benchmarks.into_iter().map(|b| {
                                let name = b
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let pct = b.get("pct").and_then(Value::as_f64);
                                h_flex()
                                    .gap(px(4.))
                                    .child(div().text_color(c.muted_fg).child(name))
                                    .child(div().text_color(c.pct(pct)).child(
                                        pct.map(format::fmt_pct).unwrap_or_else(|| "—".into()),
                                    ))
                                    .into_any_element()
                            })),
                    )
                });

        // Controls.
        let view_idx = if self.pnl_view == PnlView::Curve {
            0
        } else {
            1
        };
        let mut controls = v_flex()
            .w_full()
            .gap(px(8.))
            .px(px(16.))
            .py(px(10.))
            .border_t_1()
            .border_b_1()
            .border_color(c.hairline)
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_center()
                    .flex_wrap()
                    .child(
                        ToggleGroup::new("pnl-view")
                            .small()
                            .outline()
                            .segmented()
                            .single()
                            .accessibility_label("收益视图")
                            .child(
                                Toggle::new("pnl-view-curve")
                                    .label("曲线")
                                    .checked(view_idx == 0),
                            )
                            .child(
                                Toggle::new("pnl-view-calendar")
                                    .label("日历")
                                    .checked(view_idx == 1),
                            )
                            .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    let next = if idx == 0 {
                                        PnlView::Curve
                                    } else {
                                        PnlView::Calendar
                                    };
                                    if this.pnl_view != next {
                                        this.pnl_view = next;
                                        if next == PnlView::Calendar {
                                            this.pnl_month =
                                                today_str().get(..7).unwrap_or("").to_string();
                                        }
                                        this.load_pnl(cx);
                                    }
                                }
                            })),
                    )
                    .child(
                        ToggleGroup::new("pnl-metric")
                            .small()
                            .outline()
                            .segmented()
                            .single()
                            .accessibility_label("收益指标")
                            .children(
                                [PnlMetric::Pct, PnlMetric::Amount, PnlMetric::Equity]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(idx, metric)| {
                                        Toggle::new(SharedString::from(format!("pnl-metric-{idx}")))
                                            .label(if self.pnl_view == PnlView::Calendar {
                                                metric.calendar_label()
                                            } else {
                                                metric.label()
                                            })
                                            .checked(self.pnl_metric == metric)
                                    }),
                            )
                            .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    this.pnl_metric = match idx {
                                        0 => PnlMetric::Pct,
                                        1 => PnlMetric::Amount,
                                        _ => PnlMetric::Equity,
                                    };
                                    cx.notify();
                                }
                            })),
                    ),
            );
        if self.pnl_view == PnlView::Curve {
            controls = controls.child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_center()
                    .flex_wrap()
                    .child(
                        ToggleGroup::new("pnl-dimension")
                            .small()
                            .outline()
                            .segmented()
                            .single()
                            .accessibility_label("时间范围")
                            .children(PnlDimension::ALL.iter().map(|dim| {
                                Toggle::new(SharedString::from(format!("pnl-dim-{}", dim.label())))
                                    .label(dim.label())
                                    .checked(self.pnl_dimension == *dim)
                            }))
                            .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    let next = PnlDimension::ALL
                                        .get(idx)
                                        .copied()
                                        .unwrap_or(PnlDimension::Month);
                                    if this.pnl_dimension != next {
                                        this.pnl_dimension = next;
                                        this.load_pnl(cx);
                                    }
                                }
                            })),
                    )
                    .when(self.pnl_dimension == PnlDimension::Custom, |this| {
                        this.child(
                            div().w(px(150.)).child(
                                DatePicker::new(&self.pnl_from)
                                    .small()
                                    .placeholder("开始日期")
                                    .accessibility_label("开始日期"),
                            ),
                        )
                        .child(div().text_xs().text_color(c.muted_fg).child("至"))
                        .child(
                            div().w(px(150.)).child(
                                DatePicker::new(&self.pnl_to)
                                    .small()
                                    .placeholder("结束日期")
                                    .accessibility_label("结束日期"),
                            ),
                        )
                    }),
            );
        } else {
            let current_month = today.get(..7).unwrap_or("").to_string();
            let window_floor = add_months(&format!("{current_month}-01"), -11);
            let window_floor = window_floor.get(..7).unwrap_or("").to_string();
            let trade_floor = first_trade_date
                .as_deref()
                .and_then(|date| date.get(..7))
                .map(str::to_string)
                .unwrap_or_else(|| window_floor.clone());
            let earliest = if trade_floor < window_floor {
                trade_floor
            } else {
                window_floor
            };
            let can_prev = self.pnl_month > earliest;
            let can_next = self.pnl_month < current_month;
            let year = self.pnl_month.get(..4).unwrap_or("");
            let month: i32 = self
                .pnl_month
                .get(5..7)
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            controls = controls.child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(
                        Button::new("pnl-prev-month")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronLeft)
                            .disabled(!can_prev)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = add_months(&format!("{}-01", this.pnl_month), -1);
                                this.pnl_month = next.get(..7).unwrap_or("").to_string();
                                this.load_pnl(cx);
                            })),
                    )
                    .child(
                        div()
                            .min_w(px(96.))
                            .text_sm()
                            .text_color(c.fg)
                            .child(format!("{year}年{month}月")),
                    )
                    .child(
                        Button::new("pnl-next-month")
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronRight)
                            .disabled(!can_next)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = add_months(&format!("{}-01", this.pnl_month), 1);
                                this.pnl_month = next.get(..7).unwrap_or("").to_string();
                                this.load_pnl(cx);
                            })),
                    ),
            );
        }

        // Body.
        let body: AnyElement = if self.pnl_view == PnlView::Curve {
            let mut by_month: BTreeMap<String, Value> = BTreeMap::new();
            if matches!(self.pnl_dimension, PnlDimension::Year | PnlDimension::All) {
                for point in &points {
                    let date = point.get("date").and_then(Value::as_str).unwrap_or("");
                    if date.len() >= 7 {
                        by_month.insert(date[..7].to_string(), point.clone());
                    }
                }
            }
            let mut chart_points: Vec<PnlChartPoint> = Vec::new();
            if matches!(self.pnl_dimension, PnlDimension::Year | PnlDimension::All) {
                for (month, point) in by_month {
                    chart_points.push(PnlChartPoint {
                        label: month,
                        value: pnl_metric_value(&point, self.pnl_metric, true),
                    });
                }
            } else {
                for point in &points {
                    let date = point.get("date").and_then(Value::as_str).unwrap_or("");
                    chart_points.push(PnlChartPoint {
                        label: date.to_string(),
                        value: pnl_metric_value(point, self.pnl_metric, true),
                    });
                }
            }
            if chart_points.is_empty() {
                v_flex()
                    .w_full()
                    .h(px(260.))
                    .items_center()
                    .justify_center()
                    .child(common::empty_block("暂无收益数据", None, None))
                    .into_any_element()
            } else {
                let last_value = chart_points.last().map(|p| p.value).unwrap_or(0.);
                let color = if self.pnl_metric == PnlMetric::Equity {
                    c.primary
                } else if last_value > 0. {
                    c.up
                } else if last_value < 0. {
                    c.down
                } else {
                    c.primary
                };
                let metric = self.pnl_metric;
                let mut chart = LineChart::new(chart_points)
                    .id(SharedString::from(format!(
                        "pnl-chart-{}",
                        self.selected.clone().unwrap_or_default()
                    )))
                    .appear(false)
                    .x(|p: &PnlChartPoint| p.label.clone())
                    .y(|p: &PnlChartPoint| p.value)
                    .linear()
                    .dot()
                    .stroke(color)
                    .y_axis(true)
                    .y_tick_count(4)
                    .x_tick_count(6)
                    .grid_columns(4)
                    .grid_dashed(true)
                    .y_padding(12., 12.)
                    .y_tick_format(move |v| pnl_tick_format(v, metric))
                    .tooltip_title(|p: &PnlChartPoint| SharedString::from(p.label.clone()))
                    .tooltip_value(move |p: &PnlChartPoint, _| {
                        SharedString::from(pnl_value_text(p.value, metric))
                    });
                if self.pnl_metric != PnlMetric::Equity {
                    chart = chart.reference_line(0.0);
                }
                v_flex()
                    .w_full()
                    .p(px(12.))
                    .child(div().w_full().h(px(260.)).child(chart))
                    .into_any_element()
            }
        } else {
            self.render_pnl_calendar(&points, &trading_dates, &from, &to, &today, c)
        };

        // Footer summary.
        let footer = h_flex()
            .w_full()
            .gap(px(18.))
            .items_center()
            .flex_wrap()
            .px(px(16.))
            .py(px(10.))
            .border_t_1()
            .border_color(c.hairline)
            .text_xs()
            .text_color(c.muted_fg)
            .child(
                h_flex()
                    .gap(px(4.))
                    .child("最大回撤")
                    .child(div().text_color(c.fg).child(format!("{max_drawdown:.2}%"))),
            )
            .child(
                h_flex()
                    .gap(px(4.))
                    .child("上涨")
                    .child(div().text_color(c.up).child(format!("{win_days} 天")))
                    .child("/ 下跌")
                    .child(div().text_color(c.down).child(format!("{lose_days} 天"))),
            )
            .child(format!("有持仓 {trading_days} 个交易日"));

        v_flex()
            .w_full()
            .child(header)
            .child(controls)
            .child(body)
            .child(footer)
            .when(incomplete, |this| {
                this.child(
                    div()
                        .w_full()
                        .px(px(16.))
                        .py(px(8.))
                        .border_t_1()
                        .border_color(c.hairline)
                        .text_xs()
                        .text_color(c.warning)
                        .child("部分持仓在某日拿不到收盘价，已按成本价估算，该日收益仅供参考"),
                )
            })
            .into_any_element()
    }

    fn render_pnl_calendar(
        &self,
        points: &[Value],
        trading_dates: &HashSet<String>,
        from: &str,
        to: &str,
        today: &str,
        c: crate::theme::Palette,
    ) -> AnyElement {
        let year: i32 = self
            .pnl_month
            .get(..4)
            .and_then(|v| v.parse().ok())
            .unwrap_or(2024);
        let month: u32 = self
            .pnl_month
            .get(5..7)
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) else {
            return div().into_any_element();
        };
        let first_weekday = first.weekday().num_days_from_sunday() as usize;
        let days = last_day_of_month(year, month as i32);
        let by_date: HashMap<String, Value> = points
            .iter()
            .filter_map(|p| {
                let date = p.get("date").and_then(Value::as_str)?;
                Some((date.to_string(), p.clone()))
            })
            .collect();
        let mut cells: Vec<Option<(String, u32)>> = Vec::new();
        for _ in 0..first_weekday {
            cells.push(None);
        }
        for day in 1..=days {
            cells.push(Some((format!("{year:04}-{month:02}-{day:02}"), day)));
        }
        while cells.len() % 7 != 0 {
            cells.push(None);
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            h_flex()
                .w_full()
                .gap(px(4.))
                .children(
                    ["日", "一", "二", "三", "四", "五", "六"]
                        .into_iter()
                        .map(|w| {
                            div()
                                .flex_1()
                                .text_center()
                                .text_xs()
                                .text_color(c.muted_fg)
                                .child(w)
                                .into_any_element()
                        }),
                )
                .into_any_element(),
        );
        for chunk in cells.chunks(7) {
            let mut row = h_flex().w_full().gap(px(4.));
            for cell in chunk {
                let Some((date, day)) = cell else {
                    row = row.child(div().flex_1().h(px(52.)));
                    continue;
                };
                let in_range = date.as_str() >= from && date.as_str() <= to;
                let is_today = date == today;
                let is_future = date.as_str() > today;
                let point = by_date.get(date);
                let day_label = if is_today {
                    div()
                        .size(px(20.))
                        .rounded_full()
                        .bg(c.primary)
                        .text_color(c.primary_fg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .child("今")
                        .into_any_element()
                } else {
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(day.to_string())
                        .into_any_element()
                };
                let mut cell = v_flex()
                    .flex_1()
                    .min_w_0()
                    .h(px(52.))
                    .items_center()
                    .justify_center()
                    .gap(px(2.))
                    .child(day_label);
                if !in_range || is_future {
                    cell = cell.opacity(0.4);
                } else if let Some(point) = point {
                    let value = pnl_metric_value(point, self.pnl_metric, false);
                    let color = if self.pnl_metric == PnlMetric::Equity {
                        c.fg
                    } else if value > 0. {
                        c.up
                    } else if value < 0. {
                        c.down
                    } else {
                        c.muted_fg
                    };
                    cell = cell.child(
                        div()
                            .text_xs()
                            .text_color(color)
                            .child(pnl_calendar_value(value, self.pnl_metric)),
                    );
                } else if trading_dates.contains(date) {
                    cell = cell.child(div().text_xs().text_color(c.muted_fg).child("0"));
                } else {
                    cell = cell.child(div().text_xs().text_color(c.warning).child("休"));
                }
                row = row.child(cell);
            }
            rows.push(row.into_any_element());
        }
        v_flex()
            .w_full()
            .gap(px(4.))
            .p(px(16.))
            .children(rows)
            .into_any_element()
    }

    fn render_trade_ticket(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        if self.selected.is_none() {
            return div().into_any_element();
        }
        let side = self.trade_side;
        let is_buy = side == "buy";
        let account = self.account.clone().unwrap_or(Value::Null);
        let cash = account.get("cash").and_then(Value::as_f64).unwrap_or(0.);
        let quote = self.trade_quote.clone();
        let last_px = quote
            .as_ref()
            .and_then(|q| q.get("last_px").and_then(Value::as_f64));
        let pct = quote
            .as_ref()
            .and_then(|q| q.get("px_change_rate").and_then(Value::as_f64));
        let picked_name = self
            .picked_symbol
            .as_ref()
            .map(|(_, name)| name.clone())
            .unwrap_or_default();
        let position = self.picked_symbol.as_ref().and_then(|(sym, _)| {
            let target = normalize_symbol(sym);
            self.positions
                .iter()
                .find(|p| normalize_symbol(js(p, "symbol")) == target)
                .cloned()
        });
        let has_position = position.is_some();
        let sell_available = position
            .as_ref()
            .and_then(|p| p.get("available_shares").and_then(Value::as_f64))
            .unwrap_or(0.);
        let cost_price = position
            .as_ref()
            .and_then(|p| p.get("cost_price").and_then(Value::as_f64));
        let shares_val: f64 = self
            .trade_shares
            .read(cx)
            .value()
            .trim()
            .parse::<f64>()
            .unwrap_or(0.);
        let price_val: f64 = self
            .trade_price
            .read(cx)
            .value()
            .trim()
            .parse::<f64>()
            .unwrap_or(0.);
        let amount = if shares_val > 0. && price_val > 0. {
            shares_val * price_val
        } else {
            0.
        };
        let max_shares = max_buyable_shares(cash, price_val);
        let quick_options = if is_buy {
            buy_share_options(max_shares)
        } else if has_position {
            sell_share_options(sell_available)
        } else {
            Vec::new()
        };
        let hint: Option<(String, Hsla)> = if self.picked_symbol.is_none() {
            None
        } else if is_buy {
            if price_val <= 0. {
                None
            } else if cash <= 0. || max_shares < BOARD_LOT {
                Some(("可用资金不足一手".into(), c.warning))
            } else {
                Some((format!("最多可买 {max_shares:.0} 股"), c.muted_fg))
            }
        } else if !has_position {
            Some(("当前没有该股票持仓".into(), c.muted_fg))
        } else if sell_available <= 0. {
            Some(("当前可卖 0 股（T+1）".into(), c.warning))
        } else {
            Some((
                format!("当前可卖 {sell_available:.0} 股（T+1）"),
                c.muted_fg,
            ))
        };
        let estimated_pnl = if !is_buy && amount > 0. {
            cost_price.map(|cost| (price_val - cost) * shares_val)
        } else {
            None
        };
        let over_cash = is_buy && amount > cash + 0.005;
        let quick_row: Option<AnyElement> = if quick_options.is_empty() {
            None
        } else {
            let weak = cx.weak_entity();
            Some(
                h_flex()
                    .w_full()
                    .gap(px(4.))
                    .items_center()
                    .flex_wrap()
                    .child(div().text_xs().text_color(c.muted_fg).child("快捷仓位"))
                    .children(quick_options.into_iter().map(|(label, shares)| {
                        let weak = weak.clone();
                        Button::new(SharedString::from(format!("trade-quick-{side}-{label}")))
                            .outline()
                            .xsmall()
                            .label(label)
                            .on_click(move |_, window, cx| {
                                if let Some(view) = weak.upgrade() {
                                    view.update(cx, |this, cx| {
                                        this.trade_shares.update(cx, |state, cx| {
                                            state.set_value(format!("{shares:.0}"), window, cx);
                                        });
                                        this.trade_message = None;
                                        cx.notify();
                                    });
                                }
                            })
                            .into_any_element()
                    }))
                    .into_any_element(),
            )
        };
        let submit_disabled = self.submitting
            || self.picked_symbol.is_none()
            || (!is_buy && (!has_position || sell_available <= 0.));

        let mut summary = v_flex()
            .w_full()
            .gap(px(2.))
            .p(px(8.))
            .rounded(px(6.))
            .bg(c.bg)
            .border_1()
            .border_color(c.hairline)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .text_xs()
                    .child(div().text_color(c.muted_fg).child("成交金额"))
                    .child(div().child(if amount > 0. {
                        format!("¥{}", format::fmt_money(amount))
                    } else {
                        "—".into()
                    })),
            );
        if !is_buy {
            let pnl_color = estimated_pnl.map(|v| c.pct(Some(v))).unwrap_or(c.fg);
            summary = summary.child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .text_xs()
                    .child(div().text_color(c.muted_fg).child("预估盈亏"))
                    .child(
                        div().text_color(pnl_color).child(
                            estimated_pnl
                                .map(format::fmt_signed_money)
                                .unwrap_or_else(|| "—".into()),
                        ),
                    ),
            );
        }
        if over_cash {
            summary = summary.child(div().text_xs().text_color(c.warning).child(format!(
                "超出可用资金 ¥{}，下单会被拒绝",
                format::fmt_money(amount - cash)
            )));
        }

        v_flex()
            .w_full()
            .h_full()
            .p(px(14.))
            .gap(px(10.))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        ToggleGroup::new("trade-side")
                            .small()
                            .outline()
                            .segmented()
                            .single()
                            .accessibility_label("交易方向")
                            .child(Toggle::new("trade-buy").label("买入").checked(is_buy))
                            .child(Toggle::new("trade-sell").label("卖出").checked(!is_buy))
                            .on_click(cx.listener(|this, checked: &Vec<bool>, window, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    let next = if idx == 0 { "buy" } else { "sell" };
                                    if this.trade_side != next {
                                        this.trade_side = next;
                                        this.trade_message = None;
                                        this.trade_shares.update(cx, |state, cx| {
                                            state.set_value("", window, cx);
                                        });
                                        cx.notify();
                                    }
                                }
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(c.muted_fg)
                            .child(format!("可用 ¥{}", format::fmt_money(cash))),
                    ),
            )
            .child(
                v_form()
                    .gap(px(8.))
                    .columns(2)
                    .child(
                        field().label("股票").col_span(2).child(
                            v_flex()
                                .gap(px(4.))
                                .child(Input::new(&self.trade_symbol).small().cleanable(true))
                                .when(!self.trade_results.is_empty(), |this| {
                                    this.child(
                                        v_flex()
                                            .gap(px(2.))
                                            .p(px(4.))
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(c.border)
                                            .bg(c.bg)
                                            .children(
                                                self.trade_results.clone().into_iter().take(6).map(
                                                    |item| {
                                                        let add = item.clone();
                                                        h_flex()
                                                            .id(SharedString::from(format!(
                                                                "pick-trade-{}-{}",
                                                                item.code, item.name
                                                            )))
                                                            .w_full()
                                                            .gap(px(6.))
                                                            .items_center()
                                                            .px(px(6.))
                                                            .py(px(4.))
                                                            .rounded(px(4.))
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(c.hover))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.pick_trade_symbol(
                                                                        add.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .child(item.name.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(c.muted_fg)
                                                                    .child(
                                                                        item.symbol
                                                                            .clone()
                                                                            .unwrap_or(
                                                                                item.code.clone(),
                                                                            ),
                                                                    ),
                                                            )
                                                    },
                                                ),
                                            ),
                                    )
                                }),
                        ),
                    )
                    .child(
                        field()
                            .label("股数")
                            .child(Input::new(&self.trade_shares).small()),
                    )
                    .child(
                        field()
                            .label("成交价")
                            .child(Input::new(&self.trade_price).small()),
                    ),
            )
            .when(!picked_name.is_empty(), |this| {
                this.child(
                    h_flex()
                        .w_full()
                        .gap(px(8.))
                        .items_center()
                        .flex_wrap()
                        .child(div().text_sm().font_medium().child(picked_name))
                        .when_some(last_px, |this, px_val| {
                            this.child(div().text_sm().text_color(c.pct(pct)).child(format!(
                                "{px_val:.2} {}",
                                pct.map(format::fmt_pct).unwrap_or_default()
                            )))
                        })
                        .when_some(last_px, |this, px_val| {
                            let text = format!("{px_val:.2}");
                            this.child(
                                Button::new("fill-live-price")
                                    .ghost()
                                    .xsmall()
                                    .label("填入现价")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.trade_price.update(cx, |state, cx| {
                                            state.set_value(text.clone(), window, cx);
                                        });
                                        this.trade_message = None;
                                        cx.notify();
                                    })),
                            )
                        }),
                )
            })
            .when_some(hint, |this, (text, color)| {
                this.child(div().text_xs().text_color(color).child(text))
            })
            .when_some(quick_row, |this, row| this.child(row))
            .child(summary)
            .when_some(self.trade_message.clone(), |this, (ok, msg)| {
                let color = if ok { c.success } else { c.danger };
                this.child(div().text_xs().text_color(color).child(msg))
            })
            .child(
                Button::new("submit-trade")
                    .primary()
                    .small()
                    .label(if is_buy {
                        "确认买入"
                    } else {
                        "确认卖出"
                    })
                    .disabled(submit_disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.submit_trade(cx))),
            )
            .into_any_element()
    }
}

impl Render for RolesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        if self.trade_only {
            return v_flex()
                .size_full()
                .bg(c.bg)
                .text_color(c.fg)
                .child(self.render_header(cx))
                .when(self.show_create, |this| {
                    this.child(self.render_create_form(cx))
                })
                .when_some(self.roles_error.clone(), |this, err| {
                    this.child(
                        div()
                            .px(px(20.))
                            .text_xs()
                            .text_color(c.danger)
                            .child(format!("角色列表加载失败：{err}")),
                    )
                })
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
                                .w_full()
                                .h_full()
                                .bg(c.elevated)
                                .child(
                                    div()
                                        .px(px(14.))
                                        .py(px(10.))
                                        .text_sm()
                                        .font_medium()
                                        .child("手动下单"),
                                )
                                .child(self.render_trade_ticket(cx)),
                        ),
                );
        }
        let has_role = self.selected.is_some() && self.account.is_some();
        v_flex()
            .size_full()
            .bg(c.bg)
            .text_color(c.fg)
            .child(self.render_header(cx))
            .when(self.show_create, |this| {
                this.child(self.render_create_form(cx))
            })
            .when_some(self.roles_error.clone(), |this, err| {
                this.child(
                    div()
                        .px(px(20.))
                        .text_xs()
                        .text_color(c.danger)
                        .child(format!("角色列表加载失败：{err}")),
                )
            })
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
                            .child(self.render_data(cx)),
                    )
                    .when(has_role && !self.embedded, |this| {
                        this.child(
                            v_flex()
                                .w(px(340.))
                                .h_full()
                                .flex_shrink_0()
                                .border_l_1()
                                .border_color(c.border)
                                .bg(c.elevated)
                                .child(
                                    div()
                                        .px(px(14.))
                                        .py(px(10.))
                                        .text_sm()
                                        .font_medium()
                                        .child("手动下单"),
                                )
                                .child(self.render_trade_ticket(cx)),
                        )
                    }),
            )
    }
}

// ── 辅助 ────────────────────────────────────────────────────────────────────

fn parse_roles(value: &Value) -> Vec<RoleEntry> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let name = item.get("name")?.as_str()?.to_string();
                    let display_name = item
                        .get("display_name")
                        .and_then(Value::as_str)
                        .unwrap_or(&name)
                        .to_string();
                    let readonly = item
                        .get("readonly")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let initial_capital = item
                        .get("initial_capital")
                        .and_then(Value::as_f64)
                        .unwrap_or(1_000_000.);
                    Some(RoleEntry {
                        name,
                        display_name,
                        readonly,
                        initial_capital,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_search(value: &Value) -> Vec<SearchItem> {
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
                        .unwrap_or("")
                        .to_string();
                    if item.get("kind").and_then(Value::as_str) == Some("index") {
                        return None;
                    }
                    let symbol = item
                        .get("symbol")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    Some(SearchItem { code, name, symbol })
                })
                .collect()
        })
        .unwrap_or_default()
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

const BOARD_LOT: f64 = 100.;

fn max_buyable_shares(cash: f64, price: f64) -> f64 {
    if !cash.is_finite() || !price.is_finite() || price <= 0. || cash <= 0. {
        return 0.;
    }
    ((cash / price) / BOARD_LOT).floor() * BOARD_LOT
}

fn buy_share_options(max_shares: f64) -> Vec<(&'static str, f64)> {
    let options = [
        ("1/4 仓", 1. / 4.),
        ("1/3 仓", 1. / 3.),
        ("半仓", 0.5),
        ("全仓", 1.),
    ];
    let mut out: Vec<(&'static str, f64)> = Vec::new();
    for (label, ratio) in options {
        let shares = if ratio >= 1. {
            max_shares
        } else {
            ((max_shares * ratio) / BOARD_LOT).floor() * BOARD_LOT
        };
        if shares >= BOARD_LOT && !out.iter().any(|(_, existing)| *existing == shares) {
            out.push((label, shares));
        }
    }
    out
}

fn sell_share_options(sellable: f64) -> Vec<(&'static str, f64)> {
    let mut out: Vec<(&'static str, f64)> = vec![("全部", sellable)];
    for (label, ratio) in [("半仓", 0.5), ("1/3 仓", 1. / 3.), ("1/4 仓", 1. / 4.)] {
        let shares = ((sellable * ratio) / BOARD_LOT).floor() * BOARD_LOT;
        if shares >= BOARD_LOT && !out.iter().any(|(_, existing)| *existing == shares) {
            out.push((label, shares));
        }
    }
    out
}

fn trade_time_cell(value: &str, c: Palette) -> TableCell {
    let formatted = format::format_trade_time(value);
    let (date, time) = formatted
        .split_once(' ')
        .map(|(date, time)| (date.to_string(), time.to_string()))
        .unwrap_or_else(|| (formatted, String::new()));
    TableCell::new().w(px(112.)).flex_shrink_0().child(
        v_flex()
            .min_w_0()
            .gap(px(1.))
            .child(div().text_sm().text_color(c.muted_fg).child(date))
            .when(!time.is_empty(), |this| {
                this.child(div().text_xs().text_color(c.muted_fg).child(time))
            }),
    )
}

fn as_array(value: Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

fn js<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn stat_card(
    label: &'static str,
    value: String,
    color: gpui::Hsla,
    c: crate::theme::Palette,
) -> AnyElement {
    v_flex()
        .gap(px(2.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(8.))
        .border_1()
        .border_color(c.border)
        .bg(c.elevated)
        .child(div().text_xs().text_color(color).child(value))
        .child(div().text_xs().text_color(c.muted_fg).child(label))
        .into_any_element()
}

fn section_title(title: &'static str, c: crate::theme::Palette) -> AnyElement {
    div()
        .text_sm()
        .font_medium()
        .text_color(c.fg)
        .child(title)
        .into_any_element()
}

fn kv_block(
    label: &'static str,
    value: String,
    color: gpui::Hsla,
    c: crate::theme::Palette,
) -> AnyElement {
    v_flex()
        .gap(px(1.))
        .child(div().text_xs().text_color(c.muted_fg).child(label))
        .child(div().text_sm().text_color(color).child(value))
        .into_any_element()
}

fn pnl_metric_value(point: &Value, metric: PnlMetric, cumulative: bool) -> f64 {
    match metric {
        PnlMetric::Pct => point
            .get(if cumulative { "cum_pct" } else { "pct" })
            .and_then(Value::as_f64)
            .unwrap_or(0.),
        PnlMetric::Amount => point
            .get(if cumulative { "cum_pnl" } else { "pnl" })
            .and_then(Value::as_f64)
            .unwrap_or(0.),
        PnlMetric::Equity => point.get("equity").and_then(Value::as_f64).unwrap_or(0.),
    }
}

fn pnl_tick_format(value: f64, metric: PnlMetric) -> String {
    match metric {
        PnlMetric::Pct => format!("{value:.1}%"),
        PnlMetric::Amount | PnlMetric::Equity => format::fmt_compact(Some(value)),
    }
}

fn pnl_value_text(value: f64, metric: PnlMetric) -> String {
    match metric {
        PnlMetric::Pct => format!("{}{:.2}%", if value > 0. { "+" } else { "" }, value),
        PnlMetric::Amount => format::fmt_signed_money(value),
        PnlMetric::Equity => format!("¥{}", format::fmt_money(value)),
    }
}

fn pnl_calendar_value(value: f64, metric: PnlMetric) -> String {
    match metric {
        PnlMetric::Pct => format!("{value:.2}"),
        PnlMetric::Amount | PnlMetric::Equity => format::fmt_compact(Some(value)),
    }
}
