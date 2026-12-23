//! 桌面端 K 线组件：复用 gpui-kit 的 Plot 基础能力自绘蜡烛、成交量、均线、
//! 分时、十字光标与图例（对应旧前端 `KlineChart` + `KlineDrawer` 的图表部分）。

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use chrono::{Datelike, Local, TimeZone};
use gpui::{
    canvas, div, fill, point, px, Bounds, Context, Hsla, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, ScrollDelta,
    ScrollEvent, SharedString, Styled, TextAlign, Window,
};
use gpui_kit::component::{
    h_flex,
    plot::{label::Text as PlotText, shape::Line, Curve, PlotLabel},
    v_flex,
};
use gpui_kit::*;
use serde_json::Value;

use crate::theme::{self, palette};

#[derive(Clone, Debug)]
pub struct KlineCandle {
    pub time: i64,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub close: f64,
    pub volume: Option<f64>,
    pub change_rate: Option<f64>,
}

impl KlineCandle {
    fn open_or_close(&self) -> f64 {
        self.open.unwrap_or(self.close)
    }
    fn high_or_close(&self) -> f64 {
        self.high
            .unwrap_or_else(|| self.close.max(self.open_or_close()))
    }
    fn low_or_close(&self) -> f64 {
        self.low
            .unwrap_or_else(|| self.close.min(self.open_or_close()))
    }
    fn volume_or_zero(&self) -> f64 {
        self.volume.unwrap_or(0.).max(0.)
    }
}

pub fn parse_kline_candles(value: &Value, _period: &str) -> Vec<KlineCandle> {
    let items = value
        .get("candles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut candles: Vec<KlineCandle> = items
        .into_iter()
        .filter_map(|item| {
            let time = item.get("time").and_then(Value::as_i64)?;
            let close = item.get("close").and_then(Value::as_f64)?;
            Some(KlineCandle {
                time,
                open: item.get("open").and_then(Value::as_f64),
                high: item.get("high").and_then(Value::as_f64),
                low: item.get("low").and_then(Value::as_f64),
                close,
                volume: item.get("volume").and_then(Value::as_f64),
                change_rate: item.get("change_rate").and_then(Value::as_f64),
            })
        })
        .collect();
    candles.sort_by_key(|c| c.time);
    let mut deduped: Vec<KlineCandle> = Vec::with_capacity(candles.len());
    for candle in candles {
        if let Some(last) = deduped.last_mut() {
            if last.time == candle.time {
                *last = candle;
                continue;
            }
        }
        deduped.push(candle);
    }
    deduped
}

#[derive(Clone, Debug)]
struct IntradayPoint {
    time: i64,
    candle: Option<KlineCandle>,
    avg: Option<f64>,
}

#[derive(Clone, Debug)]
struct IntradayData {
    grid: Vec<IntradayPoint>,
    preclose: f64,
    down: f64,
    up: f64,
    down_pct: f64,
    up_pct: f64,
    max_volume: f64,
    show_avg: bool,
}

#[derive(Clone, Debug)]
struct KlineData {
    candles: Vec<KlineCandle>,
    ma: [Vec<Option<f64>>; 4],
}

#[derive(Clone, Debug)]
enum Derived {
    Empty,
    Intraday(IntradayData),
    Kline(KlineData),
}

#[derive(Clone)]
struct PaintSnapshot {
    period: String,
    symbol: String,
    derived: Derived,
    hover: Option<usize>,
    visible_count: Option<usize>,
    end_index: Option<usize>,
}

pub struct KlineChartView {
    period: String,
    symbol: String,
    preclose: Option<f64>,
    candles: Vec<KlineCandle>,
    derived: Derived,
    hover: Option<usize>,
    visible_count: Option<usize>,
    end_index: Option<usize>,
    drag: Option<(f32, usize)>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl KlineChartView {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            period: "day".into(),
            symbol: String::new(),
            preclose: None,
            candles: Vec::new(),
            derived: Derived::Empty,
            hover: None,
            visible_count: None,
            end_index: None,
            drag: None,
            bounds: Rc::new(Cell::new(Bounds::default())),
        }
    }

    pub fn set_data(
        &mut self,
        candles: Vec<KlineCandle>,
        period: String,
        symbol: String,
        preclose: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        let changed = self.period != period || self.symbol != symbol;
        if changed {
            self.hover = None;
            self.visible_count = None;
            self.end_index = None;
            self.drag = None;
        }
        self.period = period;
        self.symbol = symbol;
        self.preclose = preclose;
        self.candles = candles;
        self.rebuild();
        cx.notify();
    }

    pub fn set_preclose(&mut self, preclose: Option<f64>, cx: &mut Context<Self>) {
        if self.preclose == preclose {
            return;
        }
        self.preclose = preclose;
        self.rebuild();
        cx.notify();
    }

    fn rebuild(&mut self) {
        self.derived = if self.candles.is_empty() {
            Derived::Empty
        } else if self.period == "minute" {
            Derived::Intraday(build_intraday(&self.candles, &self.symbol, self.preclose))
        } else {
            Derived::Kline(build_kline(&self.candles))
        };
    }

    fn kline_visible(&self, total: usize) -> (usize, usize, usize) {
        if total == 0 {
            return (0, 0, 0);
        }
        let default_visible = if self.period == "month" { 60 } else { 90 };
        let visible = self
            .visible_count
            .unwrap_or(default_visible)
            .clamp(15, total.max(15))
            .min(total);
        let end = self.end_index.unwrap_or(total - 1).min(total - 1);
        let start = end.saturating_sub(visible - 1);
        (start, end, end - start + 1)
    }

    fn local_pos(&self, position: Point<Pixels>) -> Option<(f32, f32)> {
        let bounds = self.bounds.get();
        if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            return None;
        }
        Some((
            (position.x - bounds.origin.x).as_f32(),
            (position.y - bounds.origin.y).as_f32(),
        ))
    }

    fn geometry(&self) -> (f32, f32, ChartGeom) {
        let bounds = self.bounds.get();
        let width = bounds.size.width.as_f32().max(1.);
        let height = bounds.size.height.as_f32().max(1.);
        (
            width,
            height,
            ChartGeom::new(width, height, self.period == "minute"),
        )
    }

    fn handle_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((x, y)) = self.local_pos(event.position) else {
            return;
        };
        let (_, _, geom) = self.geometry();
        if let Some((start_x, start_end)) = self.drag {
            if self.period != "minute" {
                let total = self.candles.len();
                if total == 0 {
                    return;
                }
                let (_, _, visible) = self.kline_visible(total);
                let band = (geom.plot_w / visible as f32).max(1.);
                let delta = ((start_x - x) / band).round() as isize;
                let next_end = (start_end as isize + delta).clamp(0, total as isize - 1) as usize;
                if self.end_index != Some(next_end) {
                    self.end_index = Some(next_end);
                    self.hover = None;
                    cx.notify();
                }
                return;
            }
        }

        if x < geom.left || x > geom.left + geom.plot_w || y < 0. || y > geom.plot_h {
            if self.hover.take().is_some() {
                cx.notify();
            }
            return;
        }
        let next = match &self.derived {
            Derived::Empty => None,
            Derived::Kline(data) => {
                let total = data.candles.len();
                if total == 0 {
                    None
                } else {
                    let (start, end, visible) = self.kline_visible(total);
                    let band = geom.plot_w / visible as f32;
                    let offset = ((x - geom.left) / band).floor() as usize;
                    Some((start + offset).min(end))
                }
            }
            Derived::Intraday(data) => {
                let len = data.grid.len();
                if len == 0 {
                    None
                } else {
                    let band = geom.plot_w / len as f32;
                    let offset = ((x - geom.left) / band).floor() as usize;
                    let idx = offset.min(len - 1);
                    data.grid
                        .get(idx)
                        .filter(|point| point.candle.is_some())
                        .map(|_| idx)
                }
            }
        };
        if self.hover != next {
            self.hover = next;
            cx.notify();
        }
    }

    fn handle_mouse_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if self.period == "minute" {
            return;
        }
        let Some((x, _)) = self.local_pos(event.position) else {
            return;
        };
        let (_, _, geom) = self.geometry();
        if x < geom.left || x > geom.left + geom.plot_w {
            return;
        }
        let total = self.candles.len();
        if total == 0 {
            return;
        }
        let (_, end, _) = self.kline_visible(total);
        self.drag = Some((x, end));
        cx.notify();
    }

    fn handle_mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        if self.period == "minute" {
            return;
        }
        let total = self.candles.len();
        if total <= 15 {
            return;
        }
        let delta = match event.delta {
            ScrollDelta::Pixels(delta) => delta.y.as_f32(),
            ScrollDelta::Lines(delta) => delta.y * 16.,
        };
        if delta.abs() < 0.01 {
            return;
        }
        let (_, current_end, current_visible) = self.kline_visible(total);
        let factor = if delta < 0. { 0.88 } else { 1.14 };
        let next_visible = ((current_visible as f32 * factor).round() as usize).clamp(15, total);
        if next_visible != current_visible {
            self.visible_count = Some(next_visible);
            self.end_index = Some(current_end);
            self.hover = None;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn legend_candle(&self) -> Option<KlineCandle> {
        match &self.derived {
            Derived::Empty => None,
            Derived::Kline(data) => self
                .hover
                .and_then(|idx| data.candles.get(idx).cloned())
                .or_else(|| data.candles.last().cloned()),
            Derived::Intraday(data) => self
                .hover
                .and_then(|idx| data.grid.get(idx).and_then(|p| p.candle.clone()))
                .or_else(|| {
                    data.grid
                        .iter()
                        .rev()
                        .find_map(|point| point.candle.clone())
                }),
        }
    }

    fn legend_time(&self, candle: &KlineCandle) -> String {
        let Some(dt) =
            chrono::DateTime::from_timestamp(candle.time, 0).map(|dt| dt.with_timezone(&Local))
        else {
            return "—".into();
        };
        if self.period == "minute" {
            dt.format("%H:%M").to_string()
        } else {
            dt.format("%Y-%m-%d").to_string()
        }
    }

    fn legend_change(&self, candle: &KlineCandle) -> Option<f64> {
        if self.period == "minute" {
            let preclose = match &self.derived {
                Derived::Intraday(data) => data.preclose,
                _ => 0.,
            };
            if preclose > 0. {
                return Some((candle.close - preclose) / preclose * 100.);
            }
        }
        candle.change_rate.or_else(|| {
            let open = candle.open_or_close();
            if open > 0. {
                Some((candle.close - open) / open * 100.)
            } else {
                None
            }
        })
    }

    fn render_legend(&self, c: crate::theme::Palette) -> impl IntoElement {
        let candle = self.legend_candle();
        let time = candle
            .as_ref()
            .map(|candle| self.legend_time(candle))
            .unwrap_or_else(|| "—".into());
        let open = candle
            .as_ref()
            .map(|c| fmt_price(Some(c.open_or_close())))
            .unwrap_or_else(|| "—".into());
        let high = candle
            .as_ref()
            .map(|c| fmt_price(Some(c.high_or_close())))
            .unwrap_or_else(|| "—".into());
        let low = candle
            .as_ref()
            .map(|c| fmt_price(Some(c.low_or_close())))
            .unwrap_or_else(|| "—".into());
        let close = candle
            .as_ref()
            .map(|c| fmt_price(Some(c.close)))
            .unwrap_or_else(|| "—".into());
        let volume = candle
            .as_ref()
            .map(|c| fmt_volume(c.volume_or_zero()))
            .unwrap_or_else(|| "—".into());
        let change = candle.as_ref().and_then(|c| self.legend_change(c));
        let change_text = change
            .map(|v| format!("{}{:.2}%", if v >= 0. { "+" } else { "" }, v))
            .unwrap_or_else(|| "—".into());
        let change_color = change
            .map(|v| {
                if v > 0. {
                    c.up
                } else if v < 0. {
                    c.down
                } else {
                    c.fg
                }
            })
            .unwrap_or(c.muted_fg);

        v_flex().w_full().gap(px(2.)).px(px(6.)).pt(px(2.)).child(
            h_flex()
                .w_full()
                .gap(px(10.))
                .items_center()
                .flex_wrap()
                .text_xs()
                .child(div().text_color(c.muted_fg).child(time))
                .child(legend_pair("开", open, c.fg, c.muted_fg))
                .child(legend_pair("高", high, c.fg, c.muted_fg))
                .child(legend_pair("低", low, c.fg, c.muted_fg))
                .child(legend_pair("收", close, c.fg, c.muted_fg))
                .child(legend_pair("量", volume, c.fg, c.muted_fg))
                .child(div().text_color(change_color).child(change_text)),
        )
    }
}

fn legend_pair(
    label: &'static str,
    value: String,
    value_color: Hsla,
    label_color: Hsla,
) -> AnyElement {
    h_flex()
        .gap(px(3.))
        .items_center()
        .child(div().text_xs().text_color(label_color).child(label))
        .child(div().text_xs().text_color(value_color).child(value))
        .into_any_element()
}

fn ma_colors(dark: bool) -> [Hsla; 4] {
    if dark {
        [
            theme::color(0xBD_B9_B0),
            theme::color(0xE0_B3_7A),
            theme::color(0x8F_B3_D9),
            theme::color(0xC9_A0_C4),
        ]
    } else {
        [
            theme::color(0x6E_6B_63),
            theme::color(0x87_58_14),
            theme::color(0x3E_66_8F),
            theme::color(0x80_4F_7C),
        ]
    }
}

fn fmt_price(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.2}"),
        _ => "—".into(),
    }
}

fn fmt_volume(value: f64) -> String {
    if !value.is_finite() || value <= 0. {
        return "0".into();
    }
    if value >= 1e8 {
        format!("{:.1}亿", value / 1e8)
    } else if value >= 1e4 {
        format!("{:.0}万", value / 1e4)
    } else {
        format!("{value:.0}")
    }
}

fn fmt_pct(value: f64) -> String {
    format!("{}{:.2}%", if value > 0. { "+" } else { "" }, value)
}

fn is_index_symbol(symbol: &str) -> bool {
    let code: String = symbol.chars().take_while(|c| c.is_ascii_digit()).collect();
    let suffix = symbol.rsplit('.').next().unwrap_or("").to_ascii_uppercase();
    (suffix == "SS" && code.starts_with("000"))
        || (suffix == "SZ" && code.starts_with("399"))
        || code.starts_with("399")
}

fn limit_pct(symbol: &str) -> f64 {
    let code: String = symbol
        .chars()
        .filter(|c| c.is_ascii_digit())
        .take(6)
        .collect();
    if code.len() != 6 {
        return 10.;
    }
    if code.starts_with("83")
        || code.starts_with("87")
        || code.starts_with("88")
        || code.starts_with("92")
    {
        30.
    } else if code.starts_with("68") || code.starts_with("30") {
        20.
    } else {
        10.
    }
}

fn round_tick(value: f64) -> f64 {
    (value * 100.).round() / 100.
}

fn intraday_half_pct(symbol: &str, day: &[KlineCandle], preclose: Option<f64>) -> f64 {
    if !is_index_symbol(symbol) {
        return limit_pct(symbol);
    }
    let base = preclose
        .filter(|v| *v > 0.)
        .or_else(|| day.first().map(|c| c.open_or_close()))
        .unwrap_or(0.);
    if base <= 0. {
        return 1.;
    }
    let mut max_abs: f64 = 0.;
    for c in day {
        for value in [c.close, c.high_or_close(), c.low_or_close()] {
            if value > 0. {
                max_abs = max_abs.max(((value / base - 1.) * 100.).abs());
            }
        }
    }
    let need = (max_abs * 1.15).max(1.);
    [1., 2., 3., 4., 5., 8., 10.]
        .into_iter()
        .find(|step| *step >= need)
        .unwrap_or(10.)
}

fn build_session_grid(last_time: i64) -> Vec<i64> {
    let Some(dt) =
        chrono::DateTime::from_timestamp(last_time, 0).map(|dt| dt.with_timezone(&Local))
    else {
        return Vec::new();
    };
    let (y, m, d) = (dt.year(), dt.month(), dt.day());
    let mut grid = Vec::with_capacity(242);
    for (sh, sm, eh, em) in [(9, 30, 11, 30), (13, 0, 15, 0)] {
        let Some(start) = Local.with_ymd_and_hms(y, m, d, sh, sm, 0).single() else {
            continue;
        };
        let Some(end) = Local.with_ymd_and_hms(y, m, d, eh, em, 0).single() else {
            continue;
        };
        let mut t = start.timestamp();
        let end_ts = end.timestamp();
        while t <= end_ts {
            grid.push(t);
            t += 60;
        }
    }
    grid
}

fn build_intraday(candles: &[KlineCandle], symbol: &str, preclose: Option<f64>) -> IntradayData {
    let last = candles.last().cloned();
    let Some(last) = last else {
        return IntradayData {
            grid: Vec::new(),
            preclose: 0.,
            down: 0.,
            up: 0.,
            down_pct: 0.,
            up_pct: 0.,
            max_volume: 1.,
            show_avg: false,
        };
    };
    let day = chrono::DateTime::from_timestamp(last.time, 0)
        .map(|dt| dt.with_timezone(&Local))
        .map(|dt| (dt.year(), dt.month(), dt.day()));
    let day_candles: Vec<KlineCandle> = candles
        .iter()
        .filter(|c| {
            chrono::DateTime::from_timestamp(c.time, 0)
                .map(|dt| dt.with_timezone(&Local))
                .map(|dt| Some((dt.year(), dt.month(), dt.day())) == day)
                .unwrap_or(false)
        })
        .cloned()
        .collect();
    let day_candles = if day_candles.is_empty() {
        candles.to_vec()
    } else {
        day_candles
    };

    let preclose = preclose
        .filter(|v| *v > 0.)
        .or_else(|| day_candles.first().map(|c| c.open_or_close()))
        .unwrap_or(last.close);
    let show_avg = !is_index_symbol(symbol);
    let half_pct = intraday_half_pct(symbol, &day_candles, Some(preclose));
    let snapped = !is_index_symbol(symbol);
    let raw_up = preclose * (1. + half_pct / 100.);
    let raw_down = preclose * (1. - half_pct / 100.);
    let up = if snapped { round_tick(raw_up) } else { raw_up };
    let down = if snapped {
        round_tick(raw_down)
    } else {
        raw_down
    };
    let up_pct = if preclose > 0. {
        (up / preclose - 1.) * 100.
    } else {
        half_pct
    };
    let down_pct = if preclose > 0. {
        (down / preclose - 1.) * 100.
    } else {
        -half_pct
    };

    let grid_times = build_session_grid(last.time);
    let by_time: HashMap<i64, KlineCandle> =
        day_candles.iter().cloned().map(|c| (c.time, c)).collect();
    let mut grid: Vec<IntradayPoint> = Vec::new();
    let mut cum_value = 0.;
    let mut cum_volume = 0.;
    if !grid_times.is_empty() && grid_times.iter().any(|time| by_time.contains_key(time)) {
        for time in grid_times {
            let candle = by_time.get(&time).cloned();
            let avg = candle.as_ref().map(|c| {
                let vol = c.volume_or_zero();
                cum_value += c.close * vol;
                cum_volume += vol;
                if cum_volume > 0. {
                    cum_value / cum_volume
                } else {
                    c.close
                }
            });
            grid.push(IntradayPoint { time, candle, avg });
        }
    } else {
        for c in day_candles {
            let vol = c.volume_or_zero();
            cum_value += c.close * vol;
            cum_volume += vol;
            let avg = if cum_volume > 0. {
                cum_value / cum_volume
            } else {
                c.close
            };
            grid.push(IntradayPoint {
                time: c.time,
                avg: Some(avg),
                candle: Some(c),
            });
        }
    }
    let max_volume = grid
        .iter()
        .filter_map(|p| p.candle.as_ref().map(|c| c.volume_or_zero()))
        .fold(0., f64::max)
        .max(1.);
    IntradayData {
        grid,
        preclose,
        down,
        up,
        down_pct,
        up_pct,
        max_volume,
        show_avg,
    }
}

fn build_kline(candles: &[KlineCandle]) -> KlineData {
    let closes: Vec<f64> = candles.iter().map(|c| c.close).collect();
    let periods = [5usize, 10, 20, 30];
    let mut ma: [Vec<Option<f64>>; 4] = [
        vec![None; closes.len()],
        vec![None; closes.len()],
        vec![None; closes.len()],
        vec![None; closes.len()],
    ];
    for (idx, period) in periods.into_iter().enumerate() {
        let mut sum = 0.;
        for i in 0..closes.len() {
            sum += closes[i];
            if i >= period {
                sum -= closes[i - period];
            }
            if i + 1 >= period {
                ma[idx][i] = Some(sum / period as f64);
            }
        }
    }
    KlineData {
        candles: candles.to_vec(),
        ma,
    }
}

#[derive(Clone, Copy)]
struct ChartGeom {
    left: f32,
    right: f32,
    plot_w: f32,
    plot_h: f32,
    main_h: f32,
    vol_top: f32,
    vol_h: f32,
    vol_bottom: f32,
}

impl ChartGeom {
    fn new(width: f32, height: f32, minute: bool) -> Self {
        let left = if minute { 58. } else { 8. };
        let right = 58.;
        let x_axis_h = 18.;
        let plot_h = (height - x_axis_h).max(80.);
        let vol_h = (plot_h * if minute { 0.26 } else { 0.24 }).clamp(36., 120.);
        let gap = 4.;
        let main_h = (plot_h - vol_h - gap).max(30.);
        let vol_top = main_h + gap;
        let vol_bottom = vol_top + vol_h;
        Self {
            left,
            right,
            plot_w: (width - left - right).max(40.),
            plot_h,
            main_h,
            vol_top,
            vol_h,
            vol_bottom,
        }
    }
}

impl Render for KlineChartView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = palette(cx);
        let dark = theme::is_dark(cx);
        let legend = self.render_legend(c);
        let ma_legend = self.render_ma_legend(c, dark);
        let snapshot = PaintSnapshot {
            period: self.period.clone(),
            symbol: self.symbol.clone(),
            derived: self.derived.clone(),
            hover: self.hover,
            visible_count: self.visible_count,
            end_index: self.end_index,
        };
        let bounds_cell = self.bounds.clone();
        let chart_id = SharedString::from(format!("kline-chart-{}-{}", self.symbol, self.period));
        let canvas_element = canvas(
            move |bounds, _window, _cx| {
                bounds_cell.set(bounds);
            },
            move |bounds, _state, window, cx| {
                paint_chart(bounds, &snapshot, window, cx);
            },
        )
        .size_full();
        v_flex()
            .size_full()
            .min_h_0()
            .child(legend)
            .child(ma_legend)
            .child(
                div()
                    .id(chart_id)
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
                        this.handle_mouse_move(event, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                            this.handle_mouse_down(event, cx);
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _event: &MouseUpEvent, _window, cx| {
                            this.handle_mouse_up(cx);
                        }),
                    )
                    .on_mouse_exit(cx.listener(|this, _, _, cx| {
                        if this.hover.take().is_some() || this.drag.take().is_some() {
                            cx.notify();
                        }
                    }))
                    .on_scroll(cx.listener(|this, event: &ScrollEvent, _window, cx| {
                        this.handle_scroll(event, cx);
                    }))
                    .child(canvas_element),
            )
    }
}

impl KlineChartView {
    fn render_ma_legend(&self, c: crate::theme::Palette, dark: bool) -> AnyElement {
        let colors = ma_colors(dark);
        let labels = ["MA5", "MA10", "MA20", "MA30"];
        let mut items: Vec<AnyElement> = Vec::new();
        match &self.derived {
            Derived::Kline(data) => {
                let idx = self
                    .hover
                    .filter(|idx| *idx < data.candles.len())
                    .unwrap_or_else(|| data.candles.len().saturating_sub(1));
                for (i, label) in labels.iter().enumerate() {
                    let value = data
                        .ma
                        .get(i)
                        .and_then(|values| values.get(idx))
                        .and_then(|v| *v)
                        .map(|v| format!("{v:.2}"))
                        .unwrap_or_else(|| "-".into());
                    items.push(
                        h_flex()
                            .gap(px(4.))
                            .child(div().text_xs().text_color(colors[i]).child(*label))
                            .child(div().text_xs().text_color(colors[i]).child(value))
                            .into_any_element(),
                    );
                }
            }
            Derived::Intraday(data) => {
                if data.show_avg {
                    let idx = self.hover.filter(|idx| *idx < data.grid.len());
                    let avg = idx
                        .and_then(|idx| data.grid.get(idx).and_then(|p| p.avg))
                        .or_else(|| data.grid.iter().rev().find_map(|p| p.avg));
                    items.push(
                        h_flex()
                            .gap(px(4.))
                            .child(div().text_xs().text_color(c.warning).child("均价"))
                            .child(div().text_xs().text_color(c.warning).child(
                                avg.map(|v| format!("{v:.2}")).unwrap_or_else(|| "—".into()),
                            ))
                            .into_any_element(),
                    );
                }
            }
            Derived::Empty => {}
        }
        h_flex()
            .w_full()
            .flex_wrap()
            .gap(px(10.))
            .items_center()
            .px(px(6.))
            .pb(px(2.))
            .children(items)
            .into_any_element()
    }
}

fn paint_chart(
    bounds: Bounds<Pixels>,
    snapshot: &PaintSnapshot,
    window: &mut Window,
    cx: &mut App,
) {
    let c = palette(cx);
    let dark = theme::is_dark(cx);
    let width = bounds.size.width.as_f32();
    let height = bounds.size.height.as_f32();
    if width <= 1. || height <= 1. {
        return;
    }
    let minute = snapshot.period == "minute";
    let geom = ChartGeom::new(width, height, minute);
    let origin = bounds.origin;
    let abs = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));

    // Main/volume separator and x-axis line.
    paint_hline(
        window,
        origin,
        geom.left,
        geom.left + geom.plot_w,
        geom.plot_h,
        c.border,
        false,
    );
    paint_hline(
        window,
        origin,
        geom.left,
        geom.left + geom.plot_w,
        geom.vol_top - 2.,
        c.hairline,
        false,
    );

    match &snapshot.derived {
        Derived::Empty => {
            let label = PlotLabel::new(vec![PlotText::new(
                "暂无 K 线数据",
                point(px(geom.left + geom.plot_w / 2.), px(geom.plot_h / 2.)),
                c.muted_fg,
            )
            .font_size(px(12.))
            .align(TextAlign::Center)]);
            label.paint(&bounds, window, cx);
        }
        Derived::Kline(data) => paint_kline(bounds, snapshot, data, &geom, c, dark, window, cx),
        Derived::Intraday(data) => {
            paint_intraday(bounds, snapshot, data, &geom, c, dark, window, cx)
        }
    }
    let _ = abs;
}

fn paint_kline(
    bounds: Bounds<Pixels>,
    snapshot: &PaintSnapshot,
    data: &KlineData,
    geom: &ChartGeom,
    c: crate::theme::Palette,
    dark: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let total = data.candles.len();
    if total == 0 {
        return;
    }
    let default_visible = if snapshot.period == "month" { 60 } else { 90 };
    let visible = snapshot
        .visible_count
        .unwrap_or(default_visible)
        .clamp(15, total.max(15))
        .min(total);
    let end = snapshot.end_index.unwrap_or(total - 1).min(total - 1);
    let start = end.saturating_sub(visible - 1);
    let count = end - start + 1;
    let band = geom.plot_w / count as f32;
    let center_x = |idx: usize| geom.left + (idx - start) as f32 * band + band / 2.;

    let mut min_price = f64::INFINITY;
    let mut max_price = f64::NEG_INFINITY;
    let mut max_volume: f64 = 0.;
    for idx in start..=end {
        let candle = &data.candles[idx];
        min_price = min_price.min(candle.low_or_close());
        max_price = max_price.max(candle.high_or_close());
        max_volume = max_volume.max(candle.volume_or_zero());
        for ma in &data.ma {
            if let Some(Some(v)) = ma.get(idx) {
                min_price = min_price.min(*v);
                max_price = max_price.max(*v);
            }
        }
    }
    if !min_price.is_finite() || !max_price.is_finite() {
        return;
    }
    if (max_price - min_price).abs() < 1e-9 {
        max_price += 0.01;
        min_price -= 0.01;
    }
    let pad = (max_price - min_price) * 0.05;
    let min_price = min_price - pad;
    let max_price = max_price + pad;
    let max_volume = max_volume.max(1.);

    let main_top = 4.;
    let main_bottom = geom.main_h;
    let y_price = |value: f64| -> f32 {
        let ratio = ((max_price - value) / (max_price - min_price)).clamp(0., 1.);
        main_top + ratio as f32 * (main_bottom - main_top)
    };
    let y_volume = |value: f64| -> f32 {
        let ratio = (value / max_volume).clamp(0., 1.);
        geom.vol_bottom - ratio as f32 * geom.vol_h
    };

    // Horizontal grid + right price labels.
    let mut labels: Vec<PlotText> = Vec::new();
    let grid_lines: Vec<f32> = (0..=4)
        .map(|i| main_top + (main_bottom - main_top) * i as f32 / 4.)
        .collect();
    for y in &grid_lines {
        paint_dashed_hline(
            window,
            bounds.origin,
            geom.left,
            geom.left + geom.plot_w,
            *y,
            c.hairline,
        );
    }
    let last_close = data.candles[end].close;
    let last_y = y_price(last_close);
    for (i, y) in grid_lines.iter().enumerate() {
        if (*y - last_y).abs() < 12. {
            continue;
        }
        let value = max_price - (max_price - min_price) * i as f64 / 4.;
        labels.push(
            PlotText::new(
                format!("{value:.2}"),
                point(px(geom.left + geom.plot_w + 4.), px(*y - 5.)),
                c.muted_fg,
            )
            .font_size(px(10.)),
        );
    }

    // Volume pane baseline grid.
    paint_hline(
        window,
        bounds.origin,
        geom.left,
        geom.left + geom.plot_w,
        geom.vol_bottom,
        c.hairline,
        false,
    );

    // X labels.
    let tick_count = ((geom.plot_w / 90.).floor() as usize)
        .clamp(2, 7)
        .min(count);
    let mut last_label = String::new();
    if tick_count >= 2 {
        for t in 0..tick_count {
            let idx = if t + 1 == tick_count {
                end
            } else {
                start + ((count - 1) * t) / (tick_count - 1)
            };
            let candle = &data.candles[idx];
            let Some(dt) =
                chrono::DateTime::from_timestamp(candle.time, 0).map(|dt| dt.with_timezone(&Local))
            else {
                continue;
            };
            let text = if snapshot.period == "month" {
                dt.format("%Y").to_string()
            } else {
                dt.format("%y/%m").to_string()
            };
            if text == last_label {
                continue;
            }
            last_label = text.clone();
            let x = center_x(idx);
            labels.push(
                PlotText::new(text, point(px(x), px(geom.plot_h + 3.)), c.muted_fg)
                    .font_size(px(10.))
                    .align(TextAlign::Center),
            );
        }
    }

    // Candles.
    let body_width = (band * 0.7).clamp(1., 14.);
    for idx in start..=end {
        let candle = &data.candles[idx];
        let x = center_x(idx);
        let color = if candle.close >= candle.open_or_close() {
            c.up
        } else {
            c.down
        };
        let high_y = y_price(candle.high_or_close());
        let low_y = y_price(candle.low_or_close());
        let open_y = y_price(candle.open_or_close());
        let close_y = y_price(candle.close);
        // Wick.
        let wick_top = high_y.min(low_y);
        let wick_bottom = high_y.max(low_y);
        if wick_bottom - wick_top >= 0.5 {
            let wick = Bounds::from_corners(
                point(
                    bounds.origin.x + px(x - 0.5),
                    bounds.origin.y + px(wick_top),
                ),
                point(
                    bounds.origin.x + px(x + 0.5),
                    bounds.origin.y + px(wick_bottom),
                ),
            );
            window.paint_quad(fill(wick, color));
        }
        // Body.
        let (top, bottom) = if close_y <= open_y {
            (close_y, open_y)
        } else {
            (open_y, close_y)
        };
        let height = (bottom - top).max(1.);
        let body = Bounds::from_corners(
            point(
                bounds.origin.x + px(x - body_width / 2.),
                bounds.origin.y + px(top),
            ),
            point(
                bounds.origin.x + px(x + body_width / 2.),
                bounds.origin.y + px(top + height),
            ),
        );
        window.paint_quad(fill(body, color));
    }

    // MA lines.
    let ma_colors = ma_colors(dark);
    for (ma_idx, values) in data.ma.iter().enumerate() {
        let points: Vec<(f32, f32)> = (start..=end)
            .filter_map(|idx| {
                values
                    .get(idx)
                    .and_then(|v| *v)
                    .map(|v| (center_x(idx), y_price(v)))
            })
            .collect();
        if points.len() < 2 {
            continue;
        }
        Line::new()
            .data(points)
            .x(|p| Some(p.0))
            .y(|p| Some(p.1))
            .stroke(ma_colors[ma_idx])
            .stroke_width(px(1.))
            .curve(Curve::Linear)
            .paint(&bounds, window);
    }

    // Last close dashed line.
    paint_dashed_hline(
        window,
        bounds.origin,
        geom.left,
        geom.left + geom.plot_w,
        last_y,
        c.warning,
    );
    let last_label_y = (last_y - 5.).clamp(0., (geom.plot_h - 12.).max(0.));
    labels.push(
        PlotText::new(
            format!("{last_close:.2}"),
            point(px(geom.left + geom.plot_w + 4.), px(last_label_y)),
            c.warning,
        )
        .font_size(px(10.)),
    );

    // Volume bars.
    let bar_width = (band * 0.62).clamp(1., 10.);
    for idx in start..=end {
        let candle = &data.candles[idx];
        let x = center_x(idx);
        let vol = candle.volume_or_zero();
        if vol <= 0. {
            continue;
        }
        let top = y_volume(vol);
        let color = if candle.close >= candle.open_or_close() {
            theme::alpha(c.up, 0.38)
        } else {
            theme::alpha(c.down, 0.38)
        };
        let rect = Bounds::from_corners(
            point(
                bounds.origin.x + px(x - bar_width / 2.),
                bounds.origin.y + px(top),
            ),
            point(
                bounds.origin.x + px(x + bar_width / 2.),
                bounds.origin.y + px(geom.vol_bottom),
            ),
        );
        window.paint_quad(fill(rect, color));
    }

    // Crosshair.
    if let Some(hover) = snapshot.hover {
        if hover >= start && hover <= end {
            let x = center_x(hover);
            let candle = &data.candles[hover];
            let close_y = y_price(candle.close);
            paint_dashed_vline(window, bounds.origin, x, 0., geom.vol_bottom, c.muted_fg);
            paint_dashed_hline(
                window,
                bounds.origin,
                geom.left,
                geom.left + geom.plot_w,
                close_y,
                c.muted_fg,
            );
        }
    }

    PlotLabel::new(labels).paint(&bounds, window, cx);
}

fn paint_intraday(
    bounds: Bounds<Pixels>,
    snapshot: &PaintSnapshot,
    data: &IntradayData,
    geom: &ChartGeom,
    c: crate::theme::Palette,
    dark: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let len = data.grid.len();
    if len == 0 || data.up <= data.down {
        return;
    }
    let band = geom.plot_w / len as f32;
    let center_x = |idx: usize| geom.left + idx as f32 * band + band / 2.;
    let main_top = 4.;
    let main_bottom = geom.main_h;
    let y_price = |value: f64| -> f32 {
        let ratio = ((data.up - value) / (data.up - data.down)).clamp(0., 1.);
        main_top + ratio as f32 * (main_bottom - main_top)
    };
    let y_pct = |pct: f64| -> f32 {
        let ratio = ((data.up_pct - pct) / (data.up_pct - data.down_pct).max(1e-6)).clamp(0., 1.);
        main_top + ratio as f32 * (main_bottom - main_top)
    };
    let y_volume = |value: f64| -> f32 {
        let ratio = (value / data.max_volume.max(1.)).clamp(0., 1.);
        geom.vol_bottom - ratio as f32 * geom.vol_h
    };

    let mut labels: Vec<PlotText> = Vec::new();
    let grid_lines = 4usize;
    let grid_color = theme::alpha(c.muted_fg, 0.28);
    for i in 0..=grid_lines {
        let ratio = i as f64 / grid_lines as f64;
        let pct = data.down_pct + (data.up_pct - data.down_pct) * ratio;
        let price = data.preclose * (1. + pct / 100.);
        let y = y_pct(pct);
        let is_preclose = i == grid_lines / 2;
        paint_dashed_hline(
            window,
            bounds.origin,
            geom.left,
            geom.left + geom.plot_w,
            y,
            if is_preclose { c.warning } else { grid_color },
        );
        labels.push(
            PlotText::new(
                format!("{price:.2}"),
                point(px(geom.left - 4.), px(y - 5.)),
                if is_preclose { c.warning } else { c.muted_fg },
            )
            .font_size(px(10.))
            .align(TextAlign::Right),
        );
        labels.push(
            PlotText::new(
                fmt_pct(pct),
                point(px(geom.left + geom.plot_w + 4.), px(y - 5.)),
                if is_preclose { c.warning } else { c.muted_fg },
            )
            .font_size(px(10.)),
        );
    }

    // Vertical grid lines at session quarters.
    for ratio in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
        let x = geom.left + geom.plot_w * ratio;
        paint_vline(window, bounds.origin, x, 0., geom.vol_bottom, c.hairline);
    }

    // X labels: 09:30 / 11:30 / 15:00.
    let mid = len.saturating_sub(1) / 2;
    labels.push(
        PlotText::new(
            "09:30",
            point(px(geom.left + 2.), px(geom.plot_h + 3.)),
            c.muted_fg,
        )
        .font_size(px(10.)),
    );
    labels.push(
        PlotText::new(
            "11:30",
            point(px(center_x(mid)), px(geom.plot_h + 3.)),
            c.muted_fg,
        )
        .font_size(px(10.))
        .align(TextAlign::Center),
    );
    labels.push(
        PlotText::new(
            "15:00",
            point(px(geom.left + geom.plot_w - 2.), px(geom.plot_h + 3.)),
            c.muted_fg,
        )
        .font_size(px(10.))
        .align(TextAlign::Right),
    );

    // Price line and avg line.
    let mut price_points: Vec<(f32, f32)> = Vec::new();
    let mut avg_points: Vec<(f32, f32)> = Vec::new();
    for (idx, point_data) in data.grid.iter().enumerate() {
        if let Some(candle) = &point_data.candle {
            price_points.push((center_x(idx), y_price(candle.close)));
        }
        if data.show_avg {
            if let Some(avg) = point_data.avg {
                avg_points.push((center_x(idx), y_price(avg)));
            }
        }
    }
    if price_points.len() >= 2 {
        Line::new()
            .data(price_points)
            .x(|p| Some(p.0))
            .y(|p| Some(p.1))
            .stroke(c.primary)
            .stroke_width(px(1.))
            .curve(Curve::Linear)
            .paint(&bounds, window);
    } else if price_points.len() == 1 {
        let (x, y) = price_points[0];
        let dot = Bounds::from_corners(
            point(bounds.origin.x + px(x - 1.5), bounds.origin.y + px(y - 1.5)),
            point(bounds.origin.x + px(x + 1.5), bounds.origin.y + px(y + 1.5)),
        );
        window.paint_quad(fill(dot, c.primary));
    }
    if avg_points.len() >= 2 {
        Line::new()
            .data(avg_points)
            .x(|p| Some(p.0))
            .y(|p| Some(p.1))
            .stroke(c.warning)
            .stroke_width(px(1.))
            .curve(Curve::Linear)
            .paint(&bounds, window);
    }

    // Volume bars colored by minute direction.
    let bar_width = (band * 0.62).clamp(1., 8.);
    let mut prev_close: Option<f64> = None;
    for (idx, point_data) in data.grid.iter().enumerate() {
        let Some(candle) = &point_data.candle else {
            continue;
        };
        let baseline = prev_close.unwrap_or(data.preclose);
        prev_close = Some(candle.close);
        let color = if candle.close > baseline {
            theme::alpha(c.up, 0.55)
        } else if candle.close < baseline {
            theme::alpha(c.down, 0.55)
        } else {
            theme::alpha(c.muted_fg, 0.35)
        };
        let x = center_x(idx);
        let top = y_volume(candle.volume_or_zero());
        let rect = Bounds::from_corners(
            point(
                bounds.origin.x + px(x - bar_width / 2.),
                bounds.origin.y + px(top),
            ),
            point(
                bounds.origin.x + px(x + bar_width / 2.),
                bounds.origin.y + px(geom.vol_bottom),
            ),
        );
        window.paint_quad(fill(rect, color));
    }

    // Crosshair.
    if let Some(hover) = snapshot.hover {
        if let Some(point_data) = data.grid.get(hover) {
            if let Some(candle) = &point_data.candle {
                let x = center_x(hover);
                let y = y_price(candle.close);
                paint_dashed_vline(window, bounds.origin, x, 0., geom.vol_bottom, c.muted_fg);
                paint_dashed_hline(
                    window,
                    bounds.origin,
                    geom.left,
                    geom.left + geom.plot_w,
                    y,
                    c.muted_fg,
                );
            }
        }
    }
    let _ = dark;

    PlotLabel::new(labels).paint(&bounds, window, cx);
}

fn paint_hline(
    window: &mut Window,
    origin: Point<Pixels>,
    x0: f32,
    x1: f32,
    y: f32,
    color: Hsla,
    dashed: bool,
) {
    if dashed {
        paint_dashed_hline(window, origin, x0, x1, y, color);
        return;
    }
    let rect = Bounds::from_corners(
        point(origin.x + px(x0), origin.y + px(y - 0.5)),
        point(origin.x + px(x1), origin.y + px(y + 0.5)),
    );
    window.paint_quad(fill(rect, color));
}

fn paint_vline(window: &mut Window, origin: Point<Pixels>, x: f32, y0: f32, y1: f32, color: Hsla) {
    let rect = Bounds::from_corners(
        point(origin.x + px(x - 0.5), origin.y + px(y0)),
        point(origin.x + px(x + 0.5), origin.y + px(y1)),
    );
    window.paint_quad(fill(rect, color));
}

fn paint_dashed_hline(
    window: &mut Window,
    origin: Point<Pixels>,
    x0: f32,
    x1: f32,
    y: f32,
    color: Hsla,
) {
    let dash = 4.;
    let gap = 3.;
    let mut x = x0;
    while x < x1 {
        let end = (x + dash).min(x1);
        let rect = Bounds::from_corners(
            point(origin.x + px(x), origin.y + px(y - 0.5)),
            point(origin.x + px(end), origin.y + px(y + 0.5)),
        );
        window.paint_quad(fill(rect, color));
        x += dash + gap;
    }
}

fn paint_dashed_vline(
    window: &mut Window,
    origin: Point<Pixels>,
    x: f32,
    y0: f32,
    y1: f32,
    color: Hsla,
) {
    let dash = 4.;
    let gap = 3.;
    let mut y = y0;
    while y < y1 {
        let end = (y + dash).min(y1);
        let rect = Bounds::from_corners(
            point(origin.x + px(x - 0.5), origin.y + px(y)),
            point(origin.x + px(x + 0.5), origin.y + px(end)),
        );
        window.paint_quad(fill(rect, color));
        y += dash + gap;
    }
}
