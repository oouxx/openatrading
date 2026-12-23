//! 模拟盘页：角色账户、持仓、成交流水、平仓记录与下单面板。

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled, Subscription,
    Window,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    button::{Button, ButtonVariants as _, Toggle, ToggleGroup, ToggleVariants as _},
    form::{field, v_form},
    group_box::{GroupBox, GroupBoxVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    table::{Table, TableCell, TableRow},
    v_flex, Disableable as _, Sizable as _, StyledExt as _, WindowExt as _,
};
use gpui_kit::*;
use serde_json::{json, Value};

use crate::backend::{Backend, SubscriptionGuard};
use crate::format;
use crate::state::ActiveStockState;
use crate::theme::palette;
use crate::ui::common;
use crate::ui::streams::{normalize_symbol, pick_symbol_payload};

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
    // Create form
    show_create: bool,
    new_name: Entity<InputState>,
    new_display: Entity<InputState>,
    new_capital: Entity<InputState>,
    create_error: Option<String>,
    // Trade ticket
    trade_side: &'static str,
    trade_symbol: Entity<InputState>,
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
        let sym_sub = cx.subscribe_in(
            &trade_symbol,
            window,
            |this, state, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = state.read(cx).value().to_string();
                    this.search_trade_symbol(text, cx);
                }
            },
        );
        let active_sub = cx.observe(&active_stock, |_, _, cx| cx.notify());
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
            show_create: false,
            new_name,
            new_display,
            new_capital,
            create_error: None,
            trade_side: "buy",
            trade_symbol,
            trade_shares,
            trade_price,
            picked_symbol: None,
            trade_results: Vec::new(),
            trade_search_gen: 0,
            trade_quote: None,
            trade_message: None,
            submitting: false,
            trade_guard: None,
            _subs: vec![sym_sub, active_sub],
        };
        view.load_roles(cx);
        view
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

    fn select_role(&mut self, name: String, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(name.as_str()) {
            return;
        }
        self.selected = Some(name);
        self.account = None;
        self.positions.clear();
        self.trades.clear();
        self.closed.clear();
        self.trade_message = None;
        self.load_role_data(cx);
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
        self.picked_symbol = Some((symbol.clone(), item.name.clone()));
        self.trade_results.clear();
        self.trade_message = None;
        self.trade_quote = None;
        self.trade_symbol.update(cx, |state, cx| {
            state.set_value(format!("{} {}", item.name, item.code), window, cx);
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
        let shares: f64 = match self.trade_shares.read(cx).value().trim().parse() {
            Ok(v) if v > 0. => v,
            _ => {
                self.trade_message = Some((false, "请填写正确的股数".into()));
                cx.notify();
                return;
            }
        };
        let price: f64 = match self.trade_price.read(cx).value().trim().parse() {
            Ok(v) if v > 0. => v,
            _ => {
                self.trade_message = Some((false, "请填写正确的成交价".into()));
                cx.notify();
                return;
            }
        };
        let side = self.trade_side;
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

        let mut content: Vec<AnyElement> = Vec::new();

        content.push(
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
                content.push(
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

        let weak = cx.weak_entity();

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
                    .col_span(5)
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("当前空仓")],
            ));
        }
        content.push(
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
                        ]))
                        .child(common::table_body(pos_rows)),
                )
                .into_any_element(),
        );

        // Trades
        let mut trade_rows: Vec<TableRow> = Vec::new();
        for (idx, t) in self.trades.iter().enumerate() {
            let side = js(t, "side");
            let pnl = t.get("realized_pnl").and_then(Value::as_f64);
            let cells = vec![
                common::cell_text(
                    format::format_trade_time(js(t, "traded_at")),
                    c.muted_fg,
                    132.,
                    false,
                ),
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
                    .col_span(6)
                    .text_xs()
                    .text_color(c.muted_fg)
                    .child("暂无成交流水")],
            ));
        }
        content.push(
            GroupBox::new()
                .outline()
                .title(section_title("成交流水", c))
                .content_style(StyleRefinement::default().p_0())
                .child(
                    Table::new()
                        .id("trades-table")
                        .child(common::table_header(&[
                            ("时间", 132.),
                            ("名称 / 代码", 0.0),
                            ("方向", 54.),
                            ("价格", 80.),
                            ("股数", 76.),
                            ("已实现盈亏", 108.),
                        ]))
                        .child(common::table_body(trade_rows)),
                )
                .into_any_element(),
        );

        // Closed positions
        let mut closed_rows: Vec<TableRow> = Vec::new();
        for (idx, h) in self.closed.iter().enumerate() {
            let pnl = h.get("realized_pnl").and_then(Value::as_f64);
            let pct = h.get("realized_pct").and_then(Value::as_f64);
            let cells = vec![
                common::cell_text(
                    format::format_trade_time(js(h, "closed_at")),
                    c.muted_fg,
                    132.,
                    false,
                ),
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
        content.push(
            GroupBox::new()
                .outline()
                .title(section_title("平仓记录", c))
                .content_style(StyleRefinement::default().p_0())
                .child(
                    Table::new()
                        .id("closed-table")
                        .child(common::table_header(&[
                            ("平仓时间", 132.),
                            ("名称 / 代码", 0.0),
                            ("成本 / 卖出", 108.),
                            ("股数", 76.),
                            ("已实现盈亏", 130.),
                        ]))
                        .child(common::table_body(closed_rows)),
                )
                .into_any_element(),
        );

        v_flex()
            .id("roles-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .p(px(20.))
            .gap(px(12.))
            .when_some(self.data_error.clone(), |this, err| {
                this.child(div().text_xs().text_color(c.danger).child(err))
            })
            .children(content)
            .into_any_element()
    }

    fn render_trade_ticket(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = palette(cx);
        let selected_role = self.selected.clone();
        if selected_role.is_none() {
            return div().into_any_element();
        }
        let side = self.trade_side;
        let account = self.account.clone().unwrap_or(Value::Null);
        let cash = account.get("cash").and_then(Value::as_f64).unwrap_or(0.);
        let quote = self.trade_quote.clone();
        let last_px = quote
            .as_ref()
            .and_then(|q| q.get("last_px").and_then(Value::as_f64));
        let pct = quote
            .as_ref()
            .and_then(|q| q.get("px_change_rate").and_then(Value::as_f64));
        let sell_available = self
            .picked_symbol
            .as_ref()
            .and_then(|(sym, _)| {
                self.positions
                    .iter()
                    .find(|p| normalize_symbol(js(p, "symbol")) == normalize_symbol(sym))
            })
            .and_then(|p| p.get("available_shares").and_then(Value::as_f64))
            .unwrap_or(0.);
        let shares_val: f64 = self
            .trade_shares
            .read(cx)
            .value()
            .trim()
            .parse()
            .unwrap_or(0.);
        let price_val: f64 = self
            .trade_price
            .read(cx)
            .value()
            .trim()
            .parse()
            .unwrap_or(0.);
        let amount = shares_val * price_val;
        let picked_name = self
            .picked_symbol
            .as_ref()
            .map(|(_, name)| name.clone())
            .unwrap_or_default();
        let is_buy = side == "buy";

        v_flex()
            .w_full()
            .h_full()
            .p(px(14.))
            .gap(px(10.))
            .child(
                h_flex()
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
                            .on_click(cx.listener(|this, checked: &Vec<bool>, _, cx| {
                                if let Some(idx) = checked.iter().position(|v| *v) {
                                    this.trade_side = if idx == 0 { "buy" } else { "sell" };
                                    this.trade_message = None;
                                    cx.notify();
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
                        .gap(px(8.))
                        .items_center()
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
                                        cx.notify();
                                    })),
                            )
                        }),
                )
            })
            .when(side == "sell" && self.picked_symbol.is_some(), |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(c.muted_fg)
                        .child(format!("当前可卖 {sell_available:.0} 股（T+1）")),
                )
            })
            .child(
                v_flex()
                    .gap(px(2.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(c.bg)
                    .border_1()
                    .border_color(c.hairline)
                    .child(
                        h_flex()
                            .justify_between()
                            .text_xs()
                            .child(div().text_color(c.muted_fg).child("成交金额"))
                            .child(div().child(if amount > 0. {
                                format!("¥{}", format::fmt_money(amount))
                            } else {
                                "—".into()
                            })),
                    ),
            )
            .when_some(self.trade_message.clone(), |this, (ok, msg)| {
                let color = if ok { c.success } else { c.danger };
                this.child(div().text_xs().text_color(color).child(msg))
            })
            .child(
                Button::new("submit-trade")
                    .primary()
                    .small()
                    .label(if side == "buy" {
                        "确认买入"
                    } else {
                        "确认卖出"
                    })
                    .disabled(self.submitting || self.picked_symbol.is_none())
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
                                .w(px(380.))
                                .h_full()
                                .flex_shrink_0()
                                .border_r_1()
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
                    .when(has_role, |this| {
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
