//! 涨停 / 跌停 / 昨日涨停 / 强势股股票池。
//!
//! 上游改为东方财富 `push2ex`（与 AKShare 的 `stock_zt_pool_*_em` 同源），
//! 题材原因由同花顺补全；同花顺失败时仍返回东财数据，并生成可解释的降级原因。

use ahash::AHashMap;
use anyhow::Result;
use chrono::{Datelike, FixedOffset, NaiveDate, NaiveTime, TimeZone, Weekday};

use crate::eastmoney::{
    BrokenBoardStock, EastmoneyClient, LimitDownStock, LimitUpStock, StrongStock,
    YesterdayLimitUpStock,
};
use crate::ths::ThsClient;
use crate::utils::{last_n_trading_days, to_yahoo_symbol};
use crate::xuangubao::{PlateReason, Stock, SurgeReason};

const POOL_DATE_LOOKBACK: usize = 12;
const PREVIOUS_TRADE_DATE_LOOKBACK: usize = 12;

#[derive(Clone)]
pub struct StockPoolClient {
    eastmoney: EastmoneyClient,
    ths: ThsClient,
}

impl Default for StockPoolClient {
    fn default() -> Self {
        Self::new()
    }
}

impl StockPoolClient {
    #[must_use]
    pub fn new() -> Self {
        Self {
            eastmoney: EastmoneyClient::new(),
            ths: ThsClient::new(),
        }
    }

    /// 今日涨停股票池。
    ///
    /// # Errors
    /// 东财接口请求失败或响应无法解析时返回错误。
    pub async fn fetch_limit_up(&self) -> Result<Vec<Stock>> {
        for date in last_n_trading_days(POOL_DATE_LOOKBACK) {
            let rows = self.eastmoney.limit_up_pool(&date).await?;
            if rows.is_empty() {
                continue;
            }
            let reasons = self.try_limit_up_reasons(&date).await;
            return Ok(rows
                .iter()
                .map(|row| map_limit_up(&date, row, &reasons))
                .collect());
        }
        Ok(Vec::new())
    }

    /// 今日跌停股票池。
    ///
    /// # Errors
    /// 东财接口请求失败或响应无法解析时返回错误。
    pub async fn fetch_limit_down(&self) -> Result<Vec<Stock>> {
        for date in last_n_trading_days(POOL_DATE_LOOKBACK) {
            let rows = self.eastmoney.limit_down_pool(&date).await?;
            if rows.is_empty() {
                continue;
            }
            return Ok(rows.iter().map(|row| map_limit_down(&date, row)).collect());
        }
        Ok(Vec::new())
    }

    /// 最新交易日的炸板股池（曾涨停但当前未封住）。
    ///
    /// # Errors
    /// 东财接口请求失败或响应无法解析时返回错误。
    pub async fn fetch_broken_board_pool(&self) -> Result<Vec<BrokenBoardStock>> {
        for date in last_n_trading_days(POOL_DATE_LOOKBACK) {
            if !self.eastmoney.limit_up_pool(&date).await?.is_empty() {
                return self.eastmoney.broken_board_pool(&date).await;
            }
        }
        Ok(Vec::new())
    }

    /// 昨日涨停股票池（含今日表现）。
    ///
    /// # Errors
    /// 东财接口请求失败或响应无法解析时返回错误。
    pub async fn fetch_yesterday_limit_up(&self) -> Result<Vec<Stock>> {
        for query_date in last_n_trading_days(POOL_DATE_LOOKBACK) {
            let rows = self.eastmoney.yesterday_limit_up_pool(&query_date).await?;
            if rows.is_empty() {
                continue;
            }
            let (reason_date, reasons) = self.previous_limit_up_reasons(&query_date).await;
            return Ok(rows
                .iter()
                .map(|row| map_yesterday_limit_up(reason_date.as_deref(), row, &reasons))
                .collect());
        }
        Ok(Vec::new())
    }

    /// 强势股股票池。
    ///
    /// # Errors
    /// 东财接口请求失败或响应无法解析时返回错误。
    pub async fn fetch_super_stock(&self) -> Result<Vec<Stock>> {
        for date in last_n_trading_days(POOL_DATE_LOOKBACK) {
            let rows = self.eastmoney.strong_stock_pool(&date).await?;
            if rows.is_empty() {
                continue;
            }
            let (limit_reasons, hot_reasons) = tokio::join!(
                self.try_limit_up_reasons(&date),
                self.try_hot_stock_reasons(),
            );
            return Ok(rows
                .iter()
                .map(|row| map_strong_stock(row, &limit_reasons, &hot_reasons))
                .collect());
        }
        Ok(Vec::new())
    }

    async fn try_limit_up_reasons(&self, date: &str) -> AHashMap<String, String> {
        match self.ths.limit_up_reasons(date).await {
            Ok(reasons) => reasons,
            Err(error) => {
                tracing::warn!(date, %error, "同花顺涨停原因获取失败，使用降级原因");
                AHashMap::new()
            }
        }
    }

    async fn try_hot_stock_reasons(&self) -> AHashMap<String, String> {
        match self.ths.hot_stock_reasons().await {
            Ok(reasons) => reasons,
            Err(error) => {
                tracing::warn!(%error, "同花顺热榜原因获取失败，使用降级原因");
                AHashMap::new()
            }
        }
    }

    async fn previous_limit_up_reasons(
        &self,
        query_date: &str,
    ) -> (Option<String>, AHashMap<String, String>) {
        for date in previous_weekday_dates(query_date) {
            match self.ths.limit_up_reasons(&date).await {
                Ok(reasons) if !reasons.is_empty() => return (Some(date), reasons),
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(date, %error, "同花顺昨日涨停原因获取失败，使用降级原因");
                    break;
                }
            }
        }
        (None, AHashMap::new())
    }
}

fn map_limit_up(date: &str, row: &LimitUpStock, reasons: &AHashMap<String, String>) -> Stock {
    let symbol = pool_symbol(&row.code);
    let fallback = format_with_industry("涨停", row.industry.as_deref());
    let surge_reason = build_reason(
        &symbol,
        reasons.get(&row.code),
        fallback,
        row.industry.as_deref(),
    );
    let (stats_days, stats_boards) = stats_fields(row.limit_up_stats);

    Stock {
        symbol,
        stock_chi_name: row.name.clone(),
        price: row.price.unwrap_or_default(),
        change_percent: percent_to_ratio(row.change_percent),
        limit_up_days: row.consecutive_boards.unwrap_or_default(),
        first_limit_up: seal_time_ts(date, row.first_seal_time.as_deref()),
        last_limit_up: seal_time_ts(date, row.last_seal_time.as_deref()),
        break_limit_up_times: row.broken_times.unwrap_or_default(),
        non_restricted_capital: row.float_market_cap.unwrap_or_default(),
        total_capital: row.total_market_cap.unwrap_or_default(),
        turnover_ratio: percent_to_ratio(row.turnover_rate),
        surge_reason: Some(surge_reason),
        m_days_n_boards_days: stats_days,
        m_days_n_boards_boards: stats_boards,
        ..Stock::default()
    }
}

fn map_limit_down(date: &str, row: &LimitDownStock) -> Stock {
    let symbol = pool_symbol(&row.code);
    let days = row.consecutive_limit_down.unwrap_or_default();
    let prefix = if days > 1 {
        format!("连续{days}跌停")
    } else {
        "跌停".to_string()
    };
    let fallback = format_with_industry(&prefix, row.industry.as_deref());
    let surge_reason = build_reason(&symbol, None, fallback, row.industry.as_deref());

    Stock {
        symbol,
        stock_chi_name: row.name.clone(),
        price: row.price.unwrap_or_default(),
        change_percent: percent_to_ratio(row.change_percent),
        limit_down_days: days,
        last_limit_down: seal_time_ts(date, row.last_seal_time.as_deref()),
        break_limit_down_times: row.open_times.unwrap_or_default(),
        non_restricted_capital: row.float_market_cap.unwrap_or_default(),
        total_capital: row.total_market_cap.unwrap_or_default(),
        turnover_ratio: percent_to_ratio(row.turnover_rate),
        surge_reason: Some(surge_reason),
        ..Stock::default()
    }
}

fn map_yesterday_limit_up(
    reason_date: Option<&str>,
    row: &YesterdayLimitUpStock,
    reasons: &AHashMap<String, String>,
) -> Stock {
    let symbol = pool_symbol(&row.code);
    let fallback = format_with_industry("昨日涨停", row.industry.as_deref());
    let surge_reason = build_reason(
        &symbol,
        reasons.get(&row.code),
        fallback,
        row.industry.as_deref(),
    );
    let (stats_days, stats_boards) = stats_fields(row.limit_up_stats);
    let yesterday_first_limit_up = reason_date
        .map(|date| seal_time_ts(date, row.yesterday_first_seal_time.as_deref()))
        .unwrap_or(0);

    Stock {
        symbol,
        stock_chi_name: row.name.clone(),
        price: row.price.unwrap_or_default(),
        change_percent: percent_to_ratio(row.change_percent),
        yesterday_first_limit_up,
        yesterday_limit_up_days: row.yesterday_consecutive_boards.unwrap_or_default(),
        non_restricted_capital: row.float_market_cap.unwrap_or_default(),
        total_capital: row.total_market_cap.unwrap_or_default(),
        turnover_ratio: percent_to_ratio(row.turnover_rate),
        surge_reason: Some(surge_reason),
        m_days_n_boards_days: stats_days,
        m_days_n_boards_boards: stats_boards,
        ..Stock::default()
    }
}

fn map_strong_stock(
    row: &StrongStock,
    limit_reasons: &AHashMap<String, String>,
    hot_reasons: &AHashMap<String, String>,
) -> Stock {
    let symbol = pool_symbol(&row.code);
    let reason = limit_reasons
        .get(&row.code)
        .or_else(|| hot_reasons.get(&row.code));
    let fallback = strong_selection_reason(row);
    let surge_reason = build_reason(&symbol, reason, fallback, row.industry.as_deref());

    Stock {
        symbol,
        stock_chi_name: row.name.clone(),
        price: row.price.unwrap_or_default(),
        change_percent: percent_to_ratio(row.change_percent),
        non_restricted_capital: row.float_market_cap.unwrap_or_default(),
        total_capital: row.total_market_cap.unwrap_or_default(),
        turnover_ratio: percent_to_ratio(row.turnover_rate),
        volume_bias_ratio: row.volume_ratio.unwrap_or_default(),
        surge_reason: Some(surge_reason),
        ..Stock::default()
    }
}

fn strong_selection_reason(row: &StrongStock) -> String {
    let prefix = match row.selection_reason {
        Some(1) => "60日新高",
        Some(2) => "近期多次涨停",
        Some(3) => "60日新高且近期多次涨停",
        _ if row.is_new_high == Some(true) => "60日新高",
        _ => "走势强劲",
    };
    format_with_industry(prefix, row.industry.as_deref())
}

fn build_reason(
    symbol: &str,
    reason: Option<&String>,
    fallback: String,
    industry: Option<&str>,
) -> SurgeReason {
    let raw_reason = reason
        .map(String::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());

    if let Some(raw_reason) = raw_reason {
        let tags = split_reason_tags(raw_reason);
        let related_plates = if tags.is_empty() {
            industry_plates(industry)
        } else {
            tags.into_iter()
                .map(|plate_name| PlateReason {
                    plate_id: 0,
                    plate_name,
                    plate_reason: None,
                })
                .collect()
        };
        SurgeReason {
            symbol: symbol.to_string(),
            stock_reason: raw_reason.to_string(),
            related_plates,
        }
    } else {
        SurgeReason {
            symbol: symbol.to_string(),
            stock_reason: fallback,
            related_plates: industry_plates(industry),
        }
    }
}

fn split_reason_tags(reason: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for tag in reason.split('+') {
        let tag = tag.trim();
        if !tag.is_empty() && !tags.iter().any(|existing| existing == tag) {
            tags.push(tag.to_string());
        }
    }
    tags
}

fn industry_plates(industry: Option<&str>) -> Vec<PlateReason> {
    industry
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|plate_name| PlateReason {
            plate_id: 0,
            plate_name: plate_name.to_string(),
            plate_reason: None,
        })
        .into_iter()
        .collect()
}

fn format_with_industry(prefix: &str, industry: Option<&str>) -> String {
    match industry.map(str::trim).filter(|value| !value.is_empty()) {
        Some(industry) if industry != prefix => format!("{prefix} · {industry}"),
        _ => prefix.to_string(),
    }
}

fn percent_to_ratio(value: Option<f64>) -> f64 {
    value.unwrap_or_default() / 100.0
}

fn stats_fields(stats: Option<crate::eastmoney::LimitUpStats>) -> (i32, i32) {
    match stats {
        Some(stats) => (
            i32::try_from(stats.days).unwrap_or(i32::MAX),
            i32::try_from(stats.count).unwrap_or(i32::MAX),
        ),
        None => (0, 0),
    }
}

fn pool_symbol(code: &str) -> String {
    to_yahoo_symbol(code).unwrap_or_else(|_| code.to_string())
}

pub(crate) fn seal_time_ts(date: &str, time: Option<&str>) -> i64 {
    let Some(time) = time else {
        return 0;
    };
    let Ok(date) = NaiveDate::parse_from_str(date, "%Y%m%d") else {
        return 0;
    };
    let Ok(time) = NaiveTime::parse_from_str(time, "%H:%M:%S") else {
        return 0;
    };
    let Some(offset) = FixedOffset::east_opt(8 * 3600) else {
        return 0;
    };
    offset
        .from_local_datetime(&date.and_time(time))
        .single()
        .map(|value| value.timestamp())
        .unwrap_or(0)
}

fn previous_weekday_dates(date: &str) -> Vec<String> {
    let Ok(mut current) = NaiveDate::parse_from_str(date, "%Y%m%d") else {
        return Vec::new();
    };
    let mut dates = Vec::with_capacity(PREVIOUS_TRADE_DATE_LOOKBACK);
    while dates.len() < PREVIOUS_TRADE_DATE_LOOKBACK {
        let Some(previous) = current.pred_opt() else {
            break;
        };
        current = previous;
        if !matches!(current.weekday(), Weekday::Sat | Weekday::Sun) {
            dates.push(current.format("%Y%m%d").to_string());
        }
    }
    dates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eastmoney::LimitUpStats;

    #[test]
    fn maps_limit_up_units_timestamps_and_reason_tags() {
        let row = LimitUpStock {
            code: "000573".to_string(),
            name: "粤宏远Ａ".to_string(),
            price: Some(6.14),
            change_percent: Some(10.0358),
            amount: Some(28_254_671.0),
            float_market_cap: Some(3_883_917_288.66),
            total_market_cap: Some(3_919_042_933.12),
            turnover_rate: Some(0.7274),
            consecutive_boards: Some(4),
            first_seal_time: Some("09:25:00".to_string()),
            last_seal_time: Some("09:25:00".to_string()),
            seal_funds: Some(311_162_342.0),
            broken_times: Some(0),
            industry: Some("房地产开".to_string()),
            limit_up_stats: Some(LimitUpStats { days: 4, count: 4 }),
        };
        let mut reasons = AHashMap::new();
        reasons.insert(
            "000573".to_string(),
            "人形机器人+精密传动+股权收购完成".to_string(),
        );

        let stock = map_limit_up("20261222", &row, &reasons);
        assert_eq!(stock.symbol, "000573.SZ");
        assert!((stock.change_percent - 0.100358).abs() < 1e-6);
        assert!((stock.turnover_ratio - 0.007274).abs() < 1e-6);
        assert_eq!(stock.limit_up_days, 4);
        assert_eq!(
            stock.first_limit_up,
            seal_time_ts("20261222", Some("09:25:00"))
        );
        let reason = stock.surge_reason.unwrap_or_default();
        assert_eq!(reason.stock_reason, "人形机器人+精密传动+股权收购完成");
        assert_eq!(reason.related_plates.len(), 3);
        assert_eq!(reason.related_plates[0].plate_name, "人形机器人");
    }

    #[test]
    fn falls_back_to_selection_reason_and_industry_for_strong_stock() {
        let row = StrongStock {
            code: "300320".to_string(),
            name: "海达股份".to_string(),
            price: Some(9.87),
            limit_up_price: Some(10.18),
            change_percent: Some(16.39),
            amount: None,
            float_market_cap: None,
            total_market_cap: None,
            turnover_rate: Some(10.05),
            volume_ratio: Some(16.47),
            speed: Some(0.0),
            is_new_high: Some(true),
            selection_reason: Some(3),
            industry: Some("橡胶".to_string()),
            limit_up_stats: None,
        };

        let stock = map_strong_stock(&row, &AHashMap::new(), &AHashMap::new());
        let reason = stock.surge_reason.unwrap_or_default();
        assert!(reason.stock_reason.contains("60日新高"));
        assert!(reason.stock_reason.contains("橡胶"));
        assert_eq!(reason.related_plates[0].plate_name, "橡胶");
    }

    #[test]
    fn maps_limit_down_and_yesterday_limit_up_without_blank_reason() {
        let down = LimitDownStock {
            code: "600567".to_string(),
            name: "山鹰国际".to_string(),
            price: Some(0.71),
            change_percent: Some(-10.12),
            amount: None,
            float_market_cap: None,
            total_market_cap: None,
            pe: None,
            turnover_rate: Some(7.79),
            seal_funds: None,
            last_seal_time: Some("10:37:24".to_string()),
            board_amount: None,
            consecutive_limit_down: Some(2),
            open_times: Some(7),
            industry: Some("造纸".to_string()),
        };
        let down_stock = map_limit_down("20261222", &down);
        assert_eq!(down_stock.limit_down_days, 2);
        assert_eq!(down_stock.break_limit_down_times, 7);
        assert!(down_stock
            .surge_reason
            .unwrap_or_default()
            .stock_reason
            .contains("连续2跌停"));

        let yesterday = YesterdayLimitUpStock {
            code: "000525".to_string(),
            name: "红太阳".to_string(),
            price: Some(5.88),
            limit_up_price: Some(6.06),
            change_percent: Some(6.71),
            amount: None,
            float_market_cap: None,
            total_market_cap: None,
            turnover_rate: Some(16.57),
            amplitude: None,
            speed: None,
            yesterday_first_seal_time: Some("14:09:36".to_string()),
            yesterday_consecutive_boards: Some(3),
            industry: Some("农化制品".to_string()),
            limit_up_stats: None,
        };
        let mut reasons = AHashMap::new();
        reasons.insert("000525".to_string(), "农药+化肥".to_string());
        let y_stock = map_yesterday_limit_up(Some("20261221"), &yesterday, &reasons);
        assert_eq!(y_stock.yesterday_limit_up_days, 3);
        assert_eq!(
            y_stock.yesterday_first_limit_up,
            seal_time_ts("20261221", Some("14:09:36"))
        );
        assert_eq!(
            y_stock.surge_reason.unwrap_or_default().stock_reason,
            "农药+化肥"
        );
    }

    #[test]
    fn previous_weekday_dates_skips_weekend() {
        let dates = previous_weekday_dates("20261221");
        assert_eq!(dates.first().map(String::as_str), Some("20261218"));
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn live_stock_pools_have_reasons() {
        let client = StockPoolClient::new();
        let pools = [
            ("limit_up", client.fetch_limit_up().await),
            ("limit_down", client.fetch_limit_down().await),
            (
                "yesterday_limit_up",
                client.fetch_yesterday_limit_up().await,
            ),
            ("super_stock", client.fetch_super_stock().await),
        ];

        for (name, result) in pools {
            let stocks = result.unwrap_or_else(|error| panic!("{name} failed: {error:#}"));
            assert!(!stocks.is_empty(), "{name} should not be empty");
            assert!(
                stocks.iter().all(|stock| stock
                    .surge_reason
                    .as_ref()
                    .is_some_and(|reason| !reason.stock_reason.trim().is_empty())),
                "{name} should fill every reason"
            );
        }
    }
}
