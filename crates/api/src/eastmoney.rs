//! 东方财富接口客户端。
//!
//! 包含龙虎榜、研报、涨停/炸板池、分钟行情、资金流向和板块 K 线。

use ahash::AHashMap;
use anyhow::{bail, Context, Result};
use chrono::NaiveDateTime;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::str::FromStr;
use thiserror::Error;

use crate::utils::{compact_date, now_ts, to_yahoo_symbol};
// ─── Errors ───────────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum LhbError {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("API returned empty result")]
    EmptyResult,
    #[error("Invalid date format, expected YYYYMMDD: {0}")]
    InvalidDate(String),
    #[error("Invalid symbol: {0}")]
    InvalidSymbol(String),
}

// ─── Raw API types ────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct ApiResponse {
    result: Option<ApiResult>,
}

#[derive(Debug, Deserialize)]
struct ApiResult {
    data: Option<Vec<serde_json::Value>>,
    pages: Option<u32>,
}

// ─── Public domain types ──────────────────────────────────────────────────────

/// 龙虎榜详情条目
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LhbDetail {
    pub code: String,
    pub name: String,
    pub trade_date: String,
    pub close_price: Option<f64>,
    pub change_rate: Option<f64>,
    /// 龙虎榜净买额（元）
    pub billboard_net_amt: Option<f64>,
    /// 龙虎榜买入额
    pub billboard_buy_amt: Option<f64>,
    /// 龙虎榜卖出额
    pub billboard_sell_amt: Option<f64>,
    /// 龙虎榜成交额
    pub billboard_deal_amt: Option<f64>,
    /// 市场总成交额
    pub accum_amount: Option<f64>,
    pub turnover_rate: Option<f64>,
    pub free_market_cap: Option<f64>,
    pub explanation: Option<String>,
    /// 上榜后1/2/5/10日涨跌幅
    pub d1_chg: Option<f64>,
    pub d2_chg: Option<f64>,
    pub d5_chg: Option<f64>,
    pub d10_chg: Option<f64>,
}

/// 龙虎榜合并条目（详情 + 买卖席位）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LhbCombinedEntry {
    pub code: String,
    pub name: String,
    pub trade_date: String,
    pub close_price: Option<f64>,
    pub change_rate: Option<f64>,
    pub billboard_net_amt: Option<f64>,
    pub billboard_buy_amt: Option<f64>,
    pub billboard_sell_amt: Option<f64>,
    pub turnover_rate: Option<f64>,
    pub free_market_cap: Option<f64>,
    pub explanation: Option<String>,
    pub d1_chg: Option<f64>,
    pub d2_chg: Option<f64>,
    pub d5_chg: Option<f64>,
    pub d10_chg: Option<f64>,
    /// 买方席位
    pub buy_seats: Vec<LhbSeatDetail>,
    /// 卖方席位
    pub sell_seats: Vec<LhbSeatDetail>,
}

/// 个股席位明细（买入或卖出方向）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LhbSeatDetail {
    pub dept_name: String,
    /// 机构 / 游资
    pub seat_type: Option<String>,
    pub buy_amt: Option<f64>,
    pub buy_ratio: Option<f64>,
    pub sell_amt: Option<f64>,
    pub sell_ratio: Option<f64>,
    pub net_amt: Option<f64>,
}

/// 龙虎榜席位所属营业部（用于按营业部筛选个股）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LhbSeatRecord {
    pub code: String,
    pub trade_date: String,
    pub dept_name: String,
}

/// 营业部活跃记录
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LhbActiveYyb {
    pub dept_name: String,
    pub dept_code: String,
    pub onlist_date: String,
    pub buy_stock_count: Option<i64>,
    pub sell_stock_count: Option<i64>,
    pub buy_total_amt: Option<f64>,
    pub sell_total_amt: Option<f64>,
    pub net_amt: Option<f64>,
}

/// 统计周期
#[derive(Debug, Clone, Copy)]
pub enum StatsCycle {
    OneMonth,
    ThreeMonths,
    SixMonths,
    OneYear,
}

impl StatsCycle {
    const fn as_code(self) -> &'static str {
        match self {
            Self::OneMonth => "01",
            Self::ThreeMonths => "02",
            Self::SixMonths => "03",
            Self::OneYear => "04",
        }
    }
}

/// 席位方向
#[derive(Debug, Clone, Copy)]
pub enum SeatFlag {
    Buy,
    Sell,
}

// ─── Client ───────────────────────────────────────────────────────────────────

const BASE_URL: &str = "https://datacenter-web.eastmoney.com/api/data/v1/get";

/// 兼容旧名称：东方财富客户端。
pub type LhbClient = EastmoneyClient;

/// 东方财富接口客户端（龙虎榜、研报、涨停股池、分钟行情、资金流、板块 K 线）。
#[derive(Clone)]
pub struct EastmoneyClient {
    client: Client,
}

impl Default for EastmoneyClient {
    fn default() -> Self {
        Self::new()
    }
}

/// 标的类别。
///
/// 只有东财自己知道（`Classify` / `SecurityTypeName`），前端靠号码段只能猜个大概：
/// `159915`（创业板 ETF，±20%）和 `159919`（沪深 300 ETF，±10%）长得一模一样，
/// 却连涨跌幅限制都不同。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SecurityKind {
    /// 个股（含北交所）
    #[default]
    Stock,
    /// 指数（上证指数、沪深 300 等）
    Index,
    /// 场内基金（ETF / LOF）
    Fund,
    /// 债券（可转债、国债等）
    Bond,
}

/// 股票搜索候选
///
/// `code` 是交易所内的 6 位代码（展示用），`symbol` 是带交易所后缀的 Yahoo 代码
/// （后续 K 线/行情/自选都靠它）。指数与个股的 `code` 会撞车（`000001` 既是
/// 上证指数也是平安银行），只有 `symbol` 能区分，所以两个都留着。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockSearchItem {
    pub code: String,
    pub name: String,
    /// 东财用 `MktNum` 标的交易所定的后缀；无法映射的候选会被丢弃。
    #[serde(default)]
    pub symbol: String,
    /// 标的类别：决定 K 线走不走涨跌停网格、详情页显示哪些字段、能不能下单。
    #[serde(default)]
    pub kind: SecurityKind,
}

impl EastmoneyClient {
    /// Create a new `EastmoneyClient`.
    ///
    /// # Panics
    /// Panics if the reqwest client cannot be built (should never happen).
    pub fn new() -> Self {
        Self {
            client: Client::builder()
                .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36")
                .build()
                .unwrap_or_else(|e| panic!("failed to build reqwest client: {e}")),
        }
    }

    // ── helpers ──────────────────────────────────────────────────────────────

    /// 把 "`20_240_115`" 转成 "2024-01-15"
    fn fmt_date(date: &str) -> Result<String, LhbError> {
        if date.len() != 8 || !date.chars().all(|c| c.is_ascii_digit()) {
            return Err(LhbError::InvalidDate(date.to_string()));
        }
        Ok(format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..]))
    }

    fn f64_field(v: &serde_json::Value, key: &str) -> Option<f64> {
        v.get(key).and_then(serde_json::Value::as_f64)
    }

    fn str_field(v: &serde_json::Value, key: &str) -> Option<String> {
        v.get(key)
            .and_then(|x| x.as_str())
            .map(std::string::ToString::to_string)
    }

    async fn fetch_all_pages(
        &self,
        params: &mut AHashMap<&str, String>,
    ) -> Result<Vec<serde_json::Value>, LhbError> {
        let first: ApiResponse = self
            .client
            .get(BASE_URL)
            .query(&params.iter().collect::<Vec<_>>())
            .send()
            .await?
            .json()
            .await?;

        let Some(result) = first.result else {
            return Ok(vec![]);
        };
        let total_pages = result.pages.unwrap_or(1);
        let mut rows = result.data.unwrap_or_default();

        for page in 2..=total_pages {
            params.insert("pageNumber", page.to_string());
            let resp: ApiResponse = self
                .client
                .get(BASE_URL)
                .query(&params.iter().collect::<Vec<_>>())
                .send()
                .await?
                .json()
                .await?;
            if let Some(r) = resp.result {
                rows.extend(r.data.unwrap_or_default());
            }
        }

        Ok(rows)
    }

    // ── public API ───────────────────────────────────────────────────────────

    /// 龙虎榜详情列表（按日期范围）
    ///
    /// # Errors
    /// Returns an error if the HTTP request fails or the response cannot be parsed.
    pub async fn lhb_detail(
        &self,
        start_date: &str,
        end_date: &str,
    ) -> Result<Vec<LhbDetail>, LhbError> {
        let s = Self::fmt_date(start_date)?;
        let e = Self::fmt_date(end_date)?;
        let mut params: AHashMap<&str, String> = [
            ("reportName", "RPT_DAILYBILLBOARD_DETAILSNEW".into()),
            ("columns", "SECURITY_CODE,SECURITY_NAME_ABBR,TRADE_DATE,CLOSE_PRICE,CHANGE_RATE,BILLBOARD_NET_AMT,BILLBOARD_BUY_AMT,BILLBOARD_SELL_AMT,BILLBOARD_DEAL_AMT,ACCUM_AMOUNT,TURNOVERRATE,FREE_MARKET_CAP,EXPLANATION,D1_CLOSE_ADJCHRATE,D2_CLOSE_ADJCHRATE,D5_CLOSE_ADJCHRATE,D10_CLOSE_ADJCHRATE".into()),
            ("filter", format!("(TRADE_DATE<='{e}')(TRADE_DATE>='{s}')")),
            ("pageSize", "5000".into()),
            ("pageNumber", "1".into()),
            ("sortColumns", "TRADE_DATE,SECURITY_CODE".into()),
            ("sortTypes", "-1,1".into()),
            ("source", "WEB".into()),
            ("client", "WEB".into()),
        ].into();

        let rows = self.fetch_all_pages(&mut params).await?;
        Ok(rows
            .iter()
            .map(|v| LhbDetail {
                code: Self::str_field(v, "SECURITY_CODE").unwrap_or_default(),
                name: Self::str_field(v, "SECURITY_NAME_ABBR").unwrap_or_default(),
                trade_date: Self::str_field(v, "TRADE_DATE").unwrap_or_default(),
                close_price: Self::f64_field(v, "CLOSE_PRICE"),
                change_rate: Self::f64_field(v, "CHANGE_RATE"),
                billboard_net_amt: Self::f64_field(v, "BILLBOARD_NET_AMT"),
                billboard_buy_amt: Self::f64_field(v, "BILLBOARD_BUY_AMT"),
                billboard_sell_amt: Self::f64_field(v, "BILLBOARD_SELL_AMT"),
                billboard_deal_amt: Self::f64_field(v, "BILLBOARD_DEAL_AMT"),
                accum_amount: Self::f64_field(v, "ACCUM_AMOUNT"),
                turnover_rate: Self::f64_field(v, "TURNOVERRATE"),
                free_market_cap: Self::f64_field(v, "FREE_MARKET_CAP"),
                explanation: Self::str_field(v, "EXPLANATION"),
                d1_chg: Self::f64_field(v, "D1_CLOSE_ADJCHRATE"),
                d2_chg: Self::f64_field(v, "D2_CLOSE_ADJCHRATE"),
                d5_chg: Self::f64_field(v, "D5_CLOSE_ADJCHRATE"),
                d10_chg: Self::f64_field(v, "D10_CLOSE_ADJCHRATE"),
            })
            .collect())
    }

    /// 个股龙虎榜席位明细（买入 or 卖出）
    ///
    /// # Errors
    /// Returns an error if the HTTP request fails or the response cannot be parsed.
    pub async fn lhb_stock_seat(
        &self,
        code: &str,
        date: &str,
        flag: SeatFlag,
    ) -> Result<Vec<LhbSeatDetail>, LhbError> {
        if code.len() != 6 {
            return Err(LhbError::InvalidSymbol(code.to_string()));
        }
        let d = Self::fmt_date(date)?;
        let (report_name, sort_col) = match flag {
            SeatFlag::Buy => ("RPT_BILLBOARD_DAILYDETAILSBUY", "BUY"),
            SeatFlag::Sell => ("RPT_BILLBOARD_DAILYDETAILSSELL", "SELL"),
        };
        let mut params: AHashMap<&str, String> = [
            ("reportName", report_name.into()),
            ("columns", "ALL".into()),
            (
                "filter",
                format!("(TRADE_DATE='{d}')(SECURITY_CODE=\"{code}\")"),
            ),
            ("pageSize", "500".into()),
            ("pageNumber", "1".into()),
            ("sortTypes", "-1".into()),
            ("sortColumns", sort_col.into()),
            ("source", "WEB".into()),
            ("client", "WEB".into()),
        ]
        .into();

        let rows = self.fetch_all_pages(&mut params).await?;
        Ok(rows
            .iter()
            .map(|v| LhbSeatDetail {
                dept_name: Self::str_field(v, "OPERATEDEPT_NAME").unwrap_or_default(),
                seat_type: Self::str_field(v, "OPERATEDEPT_TYPE"),
                buy_amt: Self::f64_field(v, "BUY"),
                buy_ratio: Self::f64_field(v, "BUY_RATIO"),
                sell_amt: Self::f64_field(v, "SELL"),
                sell_ratio: Self::f64_field(v, "SELL_RATIO"),
                net_amt: Self::f64_field(v, "NET"),
            })
            .collect())
    }

    /// 日期范围内的全部龙虎榜席位记录（买入 or 卖出）
    ///
    /// 与 [`Self::lhb_stock_seat`] 的区别是不按个股过滤，用于把「营业部」
    /// 映射回它参与过的股票，从而支持按营业部筛选整个榜单。
    ///
    /// # Errors
    /// Returns an error if the HTTP request fails or the response cannot be parsed.
    pub async fn lhb_seats_range(
        &self,
        start_date: &str,
        end_date: &str,
        flag: SeatFlag,
    ) -> Result<Vec<LhbSeatRecord>, LhbError> {
        let s = Self::fmt_date(start_date)?;
        let e = Self::fmt_date(end_date)?;
        let (report_name, sort_col) = match flag {
            SeatFlag::Buy => ("RPT_BILLBOARD_DAILYDETAILSBUY", "BUY"),
            SeatFlag::Sell => ("RPT_BILLBOARD_DAILYDETAILSSELL", "SELL"),
        };
        let mut params: AHashMap<&str, String> = [
            ("reportName", report_name.into()),
            (
                "columns",
                "SECURITY_CODE,TRADE_DATE,OPERATEDEPT_NAME".into(),
            ),
            ("filter", format!("(TRADE_DATE>='{s}')(TRADE_DATE<='{e}')")),
            ("pageSize", "500".into()),
            ("pageNumber", "1".into()),
            ("sortTypes", "-1".into()),
            ("sortColumns", sort_col.into()),
            ("source", "WEB".into()),
            ("client", "WEB".into()),
        ]
        .into();

        let rows = self.fetch_all_pages(&mut params).await?;
        Ok(rows
            .iter()
            .filter_map(|v| {
                let code = Self::str_field(v, "SECURITY_CODE")?;
                let dept_name = Self::str_field(v, "OPERATEDEPT_NAME")?;
                if code.is_empty() || dept_name.is_empty() {
                    return None;
                }
                let trade_date = Self::str_field(v, "TRADE_DATE")
                    .and_then(|d| d.split(' ').next().map(str::to_string))
                    .unwrap_or_default();
                Some(LhbSeatRecord {
                    code,
                    trade_date,
                    dept_name,
                })
            })
            .collect())
    }

    /// 龙虎榜合并数据（详情 + 买卖席位），并发请求，用于前端一次性渲染
    ///
    /// # Errors
    /// Returns an error if the HTTP request fails or the response cannot be parsed.
    pub async fn lhb_combined(
        &self,
        start_date: &str,
        end_date: &str,
    ) -> Result<Vec<LhbCombinedEntry>, LhbError> {
        let details = self.lhb_detail(start_date, end_date).await?;

        let futures: Vec<_> = details
            .iter()
            .enumerate()
            .map(|(idx, d)| {
                let code = d.code.clone();
                let date = d.trade_date[..10].replace('-', "");
                async move {
                    let buy_seats = self
                        .lhb_stock_seat(&code, &date, SeatFlag::Buy)
                        .await
                        .unwrap_or_default();
                    let sell_seats = self
                        .lhb_stock_seat(&code, &date, SeatFlag::Sell)
                        .await
                        .unwrap_or_default();
                    (idx, buy_seats, sell_seats)
                }
            })
            .collect();

        let mut results: Vec<(usize, Vec<LhbSeatDetail>, Vec<LhbSeatDetail>)> =
            futures::future::join_all(futures).await;
        results.sort_by_key(|(idx, _, _)| *idx);

        let combined = results
            .into_iter()
            .zip(details.iter())
            .map(|((_, buy_seats, sell_seats), d)| LhbCombinedEntry {
                code: d.code.clone(),
                name: d.name.clone(),
                trade_date: d.trade_date.clone(),
                close_price: d.close_price,
                change_rate: d.change_rate,
                billboard_net_amt: d.billboard_net_amt,
                billboard_buy_amt: d.billboard_buy_amt,
                billboard_sell_amt: d.billboard_sell_amt,
                turnover_rate: d.turnover_rate,
                free_market_cap: d.free_market_cap,
                explanation: d.explanation.clone(),
                d1_chg: d.d1_chg,
                d2_chg: d.d2_chg,
                d5_chg: d.d5_chg,
                d10_chg: d.d10_chg,
                buy_seats,
                sell_seats,
            })
            .collect();

        Ok(combined)
    }

    /// 每日活跃营业部
    ///
    /// # Errors
    /// Returns an error if the HTTP request fails or the response cannot be parsed.
    pub async fn lhb_active_yyb(
        &self,
        start_date: &str,
        end_date: &str,
    ) -> Result<Vec<LhbActiveYyb>, LhbError> {
        let s = Self::fmt_date(start_date)?;
        let e = Self::fmt_date(end_date)?;
        let mut params: AHashMap<&str, String> = [
            ("reportName", "RPT_OPERATEDEPT_ACTIVE".into()),
            ("columns", "ALL".into()),
            (
                "filter",
                format!("(ONLIST_DATE>='{s}')(ONLIST_DATE<='{e}')"),
            ),
            ("pageSize", "5000".into()),
            ("pageNumber", "1".into()),
            (
                "sortColumns",
                "TOTAL_NETAMT,ONLIST_DATE,OPERATEDEPT_CODE".into(),
            ),
            ("sortTypes", "-1,-1,1".into()),
            ("source", "WEB".into()),
            ("client", "WEB".into()),
        ]
        .into();

        let rows = self.fetch_all_pages(&mut params).await?;
        Ok(rows
            .iter()
            .map(|v| LhbActiveYyb {
                dept_name: Self::str_field(v, "OPERATEDEPT_NAME").unwrap_or_default(),
                dept_code: Self::str_field(v, "OPERATEDEPT_CODE").unwrap_or_default(),
                onlist_date: Self::str_field(v, "ONLIST_DATE").unwrap_or_default(),
                buy_stock_count: v.get("BUY_STOCK_COUNT").and_then(serde_json::Value::as_i64),
                sell_stock_count: v
                    .get("SELL_STOCK_COUNT")
                    .and_then(serde_json::Value::as_i64),
                buy_total_amt: Self::f64_field(v, "BUY_AMT"),
                sell_total_amt: Self::f64_field(v, "SELL_AMT"),
                net_amt: Self::f64_field(v, "TOTAL_NETAMT"),
            })
            .collect())
    }

    /// 个股上榜统计（近一月/三月/六月/一年）
    ///
    /// # Errors
    /// Returns an error if the HTTP request fails or the response cannot be parsed.
    pub async fn lhb_stock_statistic(
        &self,
        cycle: StatsCycle,
    ) -> Result<Vec<serde_json::Value>, LhbError> {
        let mut params: AHashMap<&str, String> = [
            ("reportName", "RPT_BILLBOARD_TRADEALL".into()),
            ("columns", "ALL".into()),
            (
                "filter",
                format!("(STATISTICS_CYCLE=\"{}\")", cycle.as_code()),
            ),
            ("pageSize", "5000".into()),
            ("pageNumber", "1".into()),
            (
                "sortColumns",
                "BILLBOARD_TIMES,LATEST_TDATE,SECURITY_CODE".into(),
            ),
            ("sortTypes", "-1,-1,1".into()),
            ("source", "WEB".into()),
            ("client", "WEB".into()),
        ]
        .into();
        self.fetch_all_pages(&mut params).await
    }

    /// Search stocks by keyword (name or code) via 东方财富 suggestion API.
    ///
    /// # Errors
    /// Returns an error if the HTTP request fails or the response cannot be parsed.
    pub async fn search_stocks(&self, keyword: &str) -> Result<Vec<StockSearchItem>, LhbError> {
        let url = "https://searchapi.eastmoney.com/api/suggest/get";
        let params = [
            ("input", keyword),
            ("type", "14"),
            ("token", "D43BF722C8E33BDC906FB84D85E326E8"),
            ("count", "12"),
        ];
        let resp = self
            .client
            .get(url)
            .query(&params)
            .send()
            .await?
            .json::<serde_json::Value>()
            .await?;

        let data = resp
            .pointer("/QuotationCodeTable/Data")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let items: Vec<StockSearchItem> = data
            .iter()
            .filter_map(|v| {
                let code = v.get("Code")?.as_str()?;
                let name = v.get("Name")?.as_str()?.to_string();
                let mkt_num = v
                    .get("MktNum")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let classify = v
                    .get("Classify")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let type_name = v
                    .get("SecurityTypeName")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                // 映射不出交易所的候选（港股、场外基金等 6 位数字码）直接丢掉：
                // 留着也只会在打开 K 线时才报错。
                let symbol = suggestion_symbol(code, mkt_num)?;
                Some(StockSearchItem {
                    code: code.to_string(),
                    name,
                    symbol,
                    kind: security_kind(classify, type_name),
                })
            })
            .collect();

        Ok(items)
    }
}

/// 把东财 suggest 的一条候选映射成 Yahoo 代码。
///
/// 交易所优先信东财的 `MktNum`（`1` = 上交所、`0` = 深交所），但北交所也报 `0`，
/// 所以京市号段（43/83/87/88 存量 + 920 新代码段 + 899 北证指数）先按代码段定为
/// `.BJ`。非 6 位数字（港股、美股）返回 `None`。
fn suggestion_symbol(code: &str, mkt_num: &str) -> Option<String> {
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let p2 = &code[0..2];
    let p3 = &code[0..3];
    let exchange = if matches!(p2, "43" | "83" | "87" | "88") || p3 == "920" || p3 == "899" {
        "BJ"
    } else {
        match mkt_num {
            "1" => "SS",
            "0" => "SZ",
            _ => return None,
        }
    };
    Some(format!("{code}.{exchange}"))
}

/// 候选的标的类别。
///
/// `Classify` 通常够用（`Index` / `Fund` / `Bond` / `AStock` / `NEEQ`），但北证 50
/// 报的是 `"34"`、科创板报 `"23"`，所以再看 `SecurityTypeName`
/// （指数 / 基金 / 债券 / 沪A / 深A / 京A / 科创板…）。
fn security_kind(classify: &str, security_type_name: &str) -> SecurityKind {
    if classify.eq_ignore_ascii_case("index") || security_type_name == "指数" {
        return SecurityKind::Index;
    }
    if classify.eq_ignore_ascii_case("fund") || security_type_name == "基金" {
        return SecurityKind::Fund;
    }
    if classify.eq_ignore_ascii_case("bond") || security_type_name == "债券" {
        return SecurityKind::Bond;
    }
    SecurityKind::Stock
}

// ─── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── 单元测试（纯逻辑，无网络）────────────────────────────────────────────

    #[test]
    fn test_fmt_date_valid() {
        assert_eq!(
            EastmoneyClient::fmt_date("20240115").unwrap_or_else(|_| panic!("test failed")),
            "2024-01-15"
        );
        assert_eq!(
            EastmoneyClient::fmt_date("20230101").unwrap_or_else(|_| panic!("test failed")),
            "2023-01-01"
        );
    }

    #[test]
    fn test_fmt_date_too_short() {
        assert!(matches!(
            EastmoneyClient::fmt_date("202401"),
            Err(LhbError::InvalidDate(_))
        ));
    }

    #[test]
    fn test_suggestion_symbol() {
        // 1 = 上交所，0 = 深交所
        assert_eq!(
            suggestion_symbol("600519", "1").as_deref(),
            Some("600519.SS")
        );
        assert_eq!(
            suggestion_symbol("000001", "0").as_deref(),
            Some("000001.SZ")
        );
        // 指数与个股同代码：靠 MktNum 区分上证指数 / 平安银行
        assert_eq!(
            suggestion_symbol("000001", "1").as_deref(),
            Some("000001.SS")
        );
        assert_eq!(
            suggestion_symbol("399001", "0").as_deref(),
            Some("399001.SZ")
        );
        // 北交所也报 0，得靠代码段判成 .BJ
        assert_eq!(
            suggestion_symbol("430047", "0").as_deref(),
            Some("430047.BJ")
        );
        assert_eq!(
            suggestion_symbol("920819", "0").as_deref(),
            Some("920819.BJ")
        );
        assert_eq!(
            suggestion_symbol("899050", "0").as_deref(),
            Some("899050.BJ")
        );
        // 港股/场外基金：没有可用交易所，直接丢弃
        assert_eq!(suggestion_symbol("00700", "116"), None);
        assert_eq!(suggestion_symbol("017512", "150"), None);
    }

    #[test]
    fn test_security_kind() {
        assert_eq!(security_kind("Index", "指数"), SecurityKind::Index);
        // 北证 50 的 Classify 是 "34"，只能靠 SecurityTypeName 认出来
        assert_eq!(security_kind("34", "指数"), SecurityKind::Index);
        assert_eq!(security_kind("Fund", "基金"), SecurityKind::Fund);
        assert_eq!(security_kind("Bond", "债券"), SecurityKind::Bond);
        assert_eq!(security_kind("AStock", "沪A"), SecurityKind::Stock);
        assert_eq!(security_kind("NEEQ", "京A"), SecurityKind::Stock);
        assert_eq!(security_kind("23", "科创板"), SecurityKind::Stock);
    }

    #[test]
    fn test_fmt_date_non_digit() {
        assert!(matches!(
            EastmoneyClient::fmt_date("2024-115"),
            Err(LhbError::InvalidDate(_))
        ));
    }

    #[test]
    fn test_f64_field_present() {
        let v = serde_json::json!({"CLOSE_PRICE": 12.34});
        assert_eq!(EastmoneyClient::f64_field(&v, "CLOSE_PRICE"), Some(12.34));
    }

    #[test]
    fn test_f64_field_missing() {
        let v = serde_json::json!({});
        assert_eq!(EastmoneyClient::f64_field(&v, "CLOSE_PRICE"), None);
    }

    #[test]
    fn test_f64_field_null() {
        let v = serde_json::json!({"CLOSE_PRICE": null});
        assert_eq!(EastmoneyClient::f64_field(&v, "CLOSE_PRICE"), None);
    }

    #[test]
    fn test_str_field() {
        let v = serde_json::json!({"SECURITY_NAME_ABBR": "东方财富"});
        assert_eq!(
            EastmoneyClient::str_field(&v, "SECURITY_NAME_ABBR"),
            Some("东方财富".to_string())
        );
    }

    #[test]
    fn test_stats_cycle_codes() {
        assert_eq!(StatsCycle::OneMonth.as_code(), "01");
        assert_eq!(StatsCycle::ThreeMonths.as_code(), "02");
        assert_eq!(StatsCycle::SixMonths.as_code(), "03");
        assert_eq!(StatsCycle::OneYear.as_code(), "04");
    }

    #[test]
    fn test_invalid_symbol_too_short() {
        let client = EastmoneyClient::new();
        let result = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap_or_else(|e| panic!("failed to build reqwest client: {e}"))
            .block_on(client.lhb_stock_seat("123", "20240115", SeatFlag::Buy));
        assert!(matches!(result, Err(LhbError::InvalidSymbol(_))));
    }

    #[test]
    fn test_invalid_symbol_too_long() {
        let client = EastmoneyClient::new();
        let result = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap_or_else(|e| panic!("failed to build reqwest client: {e}"))
            .block_on(client.lhb_stock_seat("1_234_567", "20240115", SeatFlag::Buy));
        assert!(matches!(result, Err(LhbError::InvalidSymbol(_))));
    }

    #[test]
    fn test_invalid_symbol_empty() {
        let client = EastmoneyClient::new();
        let result = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap_or_else(|e| panic!("failed to build reqwest client: {e}"))
            .block_on(client.lhb_stock_seat("", "20240115", SeatFlag::Buy));
        assert!(matches!(result, Err(LhbError::InvalidSymbol(_))));
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_lhb_stock_seat_valid_symbol() {
        let client = EastmoneyClient::new();
        let result = client
            .lhb_stock_seat("000001", "20240115", SeatFlag::Buy)
            .await;
        assert!(!matches!(result, Err(LhbError::InvalidSymbol(_))));
    }

    #[test]
    fn test_lhb_stock_seat_invalid_date() {
        let client = EastmoneyClient::new();
        let result = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap_or_else(|e| panic!("failed to build reqwest client: {e}"))
            .block_on(client.lhb_stock_seat("000001", "2024-115", SeatFlag::Buy));
        assert!(matches!(result, Err(LhbError::InvalidDate(_))));
    }

    // ── 集成测试（真实网络，加 #[ignore = "integration test, requires network"] 默认跳过）────────────────────────────
    // 运行：cargo test -- --ignored

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_lhb_detail_returns_data() {
        let client = EastmoneyClient::new();
        let rows = client
            .lhb_detail("20_240_415", "20_240_417")
            .await
            .unwrap_or_else(|e| panic!("request failed: {e}"));

        assert!(!rows.is_empty(), "should have at least one row");

        let first = &rows[0];
        assert_eq!(first.code.len(), 6, "code should be 6 digits");
        assert!(!first.name.is_empty(), "name should not be empty");
        assert!(first.close_price.unwrap_or(0.0) > 0.0);

        println!("lhb_detail: {} rows, first={:?}", rows.len(), first);
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_lhb_stock_seat_buy() {
        let client = EastmoneyClient::new();
        // 用一个确定有龙虎榜记录的日期和股票
        let rows = client
            .lhb_stock_seat("000788", "20_220_315", SeatFlag::Buy)
            .await
            .unwrap_or_else(|e| panic!("request failed: {e}"));

        println!("lhb_stock_seat buy: {} seats", rows.len());
        for seat in &rows {
            println!("  {} buy={:?}", seat.dept_name, seat.buy_amt);
        }
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_lhb_active_yyb() {
        let client = EastmoneyClient::new();
        let rows = client
            .lhb_active_yyb("20_240_415", "20_240_417")
            .await
            .unwrap_or_else(|e| panic!("request failed: {e}"));

        assert!(!rows.is_empty());
        println!("active yyb: {} rows", rows.len());
        println!("top dept: {} net={:?}", rows[0].dept_name, rows[0].net_amt);
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_search_maps_index_and_stock_symbols() {
        let client = EastmoneyClient::new();
        let items = client
            .search_stocks("上证指数")
            .await
            .unwrap_or_else(|e| panic!("request failed: {e}"));

        let index = items
            .iter()
            .find(|i| i.name == "上证指数")
            .unwrap_or_else(|| panic!("上证指数 should be in suggestions: {items:?}"));
        assert_eq!(
            index.kind,
            SecurityKind::Index,
            "上证指数 should be an index"
        );
        // 指数与平安银行同代码，只能靠交易所后缀区分
        assert_eq!(index.symbol, "000001.SS");
        // 场外基金等映射不出交易所的候选应被过滤
        assert!(items.iter().all(|i| i.symbol.contains('.')));
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_lhb_stock_statistic() {
        let client = EastmoneyClient::new();
        let rows = client
            .lhb_stock_statistic(StatsCycle::OneMonth)
            .await
            .unwrap_or_else(|e| panic!("request failed: {e}"));

        assert!(!rows.is_empty());
        println!("stock statistic: {} rows", rows.len());
    }
    // ── lhb_detail 数据映射测试 ─────────────────────────────

    #[test]
    fn test_lhb_detail_maps_all_fields() {
        let raw = serde_json::json!({
            "SECURITY_CODE": "600519",
            "SECURITY_NAME_ABBR": "贵州茅台",
            "TRADE_DATE": "2025-01-20 00:00:00",
            "CLOSE_PRICE": 1685.0,
            "CHANGE_RATE": 2.35,
            "BILLBOARD_NET_AMT": 320_000_000.0,
            "BILLBOARD_BUY_AMT": 437_000_000.0,
            "BILLBOARD_SELL_AMT": 117_000_000.0,
            "BILLBOARD_DEAL_AMT": 554_000_000.0,
            "ACCUM_AMOUNT": 8_632_000_000.0,
            "TURNOVERRATE": 0.85,
            "FREE_MARKET_CAP": 2_112_000_000_000.0,
            "EXPLANATION": "日涨幅偏离值达7%",
            "D1_CLOSE_ADJCHRATE": 1.2,
            "D2_CLOSE_ADJCHRATE": -0.5,
            "D5_CLOSE_ADJCHRATE": 3.1,
            "D10_CLOSE_ADJCHRATE": 5.8
        });
        let detail = LhbDetail {
            code: EastmoneyClient::str_field(&raw, "SECURITY_CODE").unwrap_or_default(),
            name: EastmoneyClient::str_field(&raw, "SECURITY_NAME_ABBR").unwrap_or_default(),
            trade_date: EastmoneyClient::str_field(&raw, "TRADE_DATE").unwrap_or_default(),
            close_price: EastmoneyClient::f64_field(&raw, "CLOSE_PRICE"),
            change_rate: EastmoneyClient::f64_field(&raw, "CHANGE_RATE"),
            billboard_net_amt: EastmoneyClient::f64_field(&raw, "BILLBOARD_NET_AMT"),
            billboard_buy_amt: EastmoneyClient::f64_field(&raw, "BILLBOARD_BUY_AMT"),
            billboard_sell_amt: EastmoneyClient::f64_field(&raw, "BILLBOARD_SELL_AMT"),
            billboard_deal_amt: EastmoneyClient::f64_field(&raw, "BILLBOARD_DEAL_AMT"),
            accum_amount: EastmoneyClient::f64_field(&raw, "ACCUM_AMOUNT"),
            turnover_rate: EastmoneyClient::f64_field(&raw, "TURNOVERRATE"),
            free_market_cap: EastmoneyClient::f64_field(&raw, "FREE_MARKET_CAP"),
            explanation: EastmoneyClient::str_field(&raw, "EXPLANATION"),
            d1_chg: EastmoneyClient::f64_field(&raw, "D1_CLOSE_ADJCHRATE"),
            d2_chg: EastmoneyClient::f64_field(&raw, "D2_CLOSE_ADJCHRATE"),
            d5_chg: EastmoneyClient::f64_field(&raw, "D5_CLOSE_ADJCHRATE"),
            d10_chg: EastmoneyClient::f64_field(&raw, "D10_CLOSE_ADJCHRATE"),
        };
        assert_eq!(detail.code, "600519");
        assert_eq!(detail.name, "贵州茅台");
        assert_eq!(detail.close_price, Some(1685.0));
        assert_eq!(detail.change_rate, Some(2.35));
        assert_eq!(detail.billboard_net_amt, Some(320_000_000.0));
        assert_eq!(detail.billboard_buy_amt, Some(437_000_000.0));
        assert_eq!(detail.billboard_sell_amt, Some(117_000_000.0));
        assert_eq!(detail.explanation, Some("日涨幅偏离值达7%".to_string()));
        assert_eq!(detail.d1_chg, Some(1.2));
        assert_eq!(detail.d2_chg, Some(-0.5));
        assert_eq!(detail.d5_chg, Some(3.1));
        assert_eq!(detail.d10_chg, Some(5.8));
    }

    #[test]
    fn test_lhb_detail_missing_optional_fields() {
        let raw = serde_json::json!({
            "SECURITY_CODE": "000001",
            "SECURITY_NAME_ABBR": "平安银行",
            "TRADE_DATE": "2025-01-20 00:00:00"
        });
        let detail = LhbDetail {
            code: EastmoneyClient::str_field(&raw, "SECURITY_CODE").unwrap_or_default(),
            name: EastmoneyClient::str_field(&raw, "SECURITY_NAME_ABBR").unwrap_or_default(),
            trade_date: EastmoneyClient::str_field(&raw, "TRADE_DATE").unwrap_or_default(),
            close_price: EastmoneyClient::f64_field(&raw, "CLOSE_PRICE"),
            change_rate: EastmoneyClient::f64_field(&raw, "CHANGE_RATE"),
            billboard_net_amt: EastmoneyClient::f64_field(&raw, "BILLBOARD_NET_AMT"),
            billboard_buy_amt: EastmoneyClient::f64_field(&raw, "BILLBOARD_BUY_AMT"),
            billboard_sell_amt: EastmoneyClient::f64_field(&raw, "BILLBOARD_SELL_AMT"),
            billboard_deal_amt: EastmoneyClient::f64_field(&raw, "BILLBOARD_DEAL_AMT"),
            accum_amount: EastmoneyClient::f64_field(&raw, "ACCUM_AMOUNT"),
            turnover_rate: EastmoneyClient::f64_field(&raw, "TURNOVERRATE"),
            free_market_cap: EastmoneyClient::f64_field(&raw, "FREE_MARKET_CAP"),
            explanation: EastmoneyClient::str_field(&raw, "EXPLANATION"),
            d1_chg: EastmoneyClient::f64_field(&raw, "D1_CLOSE_ADJCHRATE"),
            d2_chg: EastmoneyClient::f64_field(&raw, "D2_CLOSE_ADJCHRATE"),
            d5_chg: EastmoneyClient::f64_field(&raw, "D5_CLOSE_ADJCHRATE"),
            d10_chg: EastmoneyClient::f64_field(&raw, "D10_CLOSE_ADJCHRATE"),
        };
        assert_eq!(detail.code, "000001");
        assert_eq!(detail.close_price, None);
        assert_eq!(detail.change_rate, None);
        assert_eq!(detail.billboard_net_amt, None);
        assert_eq!(detail.explanation, None);
        assert_eq!(detail.d1_chg, None);
    }

    // ── lhb_combined 数据映射测试 ──────────────────────────

    #[test]
    fn test_lhb_combined_maps_detail_fields() {
        let detail = LhbDetail {
            code: "600519".into(),
            name: "贵州茅台".into(),
            trade_date: "2025-01-20 00:00:00".into(),
            close_price: Some(1685.0),
            change_rate: Some(2.35),
            billboard_net_amt: Some(320_000_000.0),
            billboard_buy_amt: Some(437_000_000.0),
            billboard_sell_amt: Some(117_000_000.0),
            billboard_deal_amt: Some(554_000_000.0),
            accum_amount: Some(8_632_000_000.0),
            turnover_rate: Some(0.85),
            free_market_cap: Some(2_112_000_000_000.0),
            explanation: Some("日涨幅偏离值达7%".into()),
            d1_chg: Some(1.2),
            d2_chg: Some(-0.5),
            d5_chg: Some(3.1),
            d10_chg: Some(5.8),
        };
        let seats = vec![LhbSeatDetail {
            dept_name: "机构专用".into(),
            seat_type: Some("机构".into()),
            buy_amt: Some(152_000_000.0),
            buy_ratio: Some(0.035),
            sell_amt: None,
            sell_ratio: None,
            net_amt: Some(152_000_000.0),
        }];
        let combined = LhbCombinedEntry {
            code: detail.code.clone(),
            name: detail.name.clone(),
            trade_date: detail.trade_date.clone(),
            close_price: detail.close_price,
            change_rate: detail.change_rate,
            billboard_net_amt: detail.billboard_net_amt,
            billboard_buy_amt: detail.billboard_buy_amt,
            billboard_sell_amt: detail.billboard_sell_amt,
            turnover_rate: detail.turnover_rate,
            free_market_cap: detail.free_market_cap,
            explanation: detail.explanation.clone(),
            d1_chg: detail.d1_chg,
            d2_chg: detail.d2_chg,
            d5_chg: detail.d5_chg,
            d10_chg: detail.d10_chg,
            buy_seats: seats,
            sell_seats: vec![],
        };
        assert_eq!(combined.code, "600519");
        assert_eq!(combined.name, "贵州茅台");
        assert_eq!(combined.billboard_net_amt, Some(320_000_000.0));
        assert_eq!(combined.buy_seats.len(), 1);
        assert_eq!(combined.buy_seats[0].dept_name, "机构专用");
        assert_eq!(combined.sell_seats.len(), 0);
    }

    #[test]
    fn test_lhb_combined_empty_seats() {
        let detail = LhbDetail {
            code: "000001".into(),
            name: "平安银行".into(),
            trade_date: "2025-01-20 00:00:00".into(),
            close_price: Some(12.5),
            change_rate: Some(-3.2),
            billboard_net_amt: None,
            billboard_buy_amt: None,
            billboard_sell_amt: None,
            billboard_deal_amt: None,
            accum_amount: None,
            turnover_rate: None,
            free_market_cap: None,
            explanation: None,
            d1_chg: None,
            d2_chg: None,
            d5_chg: None,
            d10_chg: None,
        };
        let combined = LhbCombinedEntry {
            code: detail.code.clone(),
            name: detail.name.clone(),
            trade_date: detail.trade_date.clone(),
            close_price: detail.close_price,
            change_rate: detail.change_rate,
            billboard_net_amt: detail.billboard_net_amt,
            billboard_buy_amt: detail.billboard_buy_amt,
            billboard_sell_amt: detail.billboard_sell_amt,
            turnover_rate: detail.turnover_rate,
            free_market_cap: detail.free_market_cap,
            explanation: detail.explanation,
            d1_chg: detail.d1_chg,
            d2_chg: detail.d2_chg,
            d5_chg: detail.d5_chg,
            d10_chg: detail.d10_chg,
            buy_seats: vec![],
            sell_seats: vec![],
        };
        assert_eq!(combined.code, "000001");
        assert_eq!(combined.billboard_net_amt, None);
        assert_eq!(combined.buy_seats.len(), 0);
        assert_eq!(combined.sell_seats.len(), 0);
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_lhb_combined() {
        let client = EastmoneyClient::new();
        let rows = client
            .lhb_combined("20_240_415", "20_240_417")
            .await
            .unwrap_or_else(|e| panic!("request failed: {e}"));
        assert!(!rows.is_empty(), "should have at least one row");
        let first = &rows[0];
        assert_eq!(first.code.len(), 6);
        assert!(!first.name.is_empty());
        println!(
            "lhb_combined: {} rows, first={} buy_seats={} sell_seats={}",
            rows.len(),
            first.name,
            first.buy_seats.len(),
            first.sell_seats.len()
        );
    }
}

// ─── 研究报告 ────────────────────────────────────────────────────────────────

/// 研报分类
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReportCategory {
    /// 策略报告
    StrategyReport,
    /// 宏观研究
    MacroResearch,
    /// 券商晨报
    BrokerReport,
    /// 行业研报
    Industry,
    /// 个股研报
    Stock,
}

/// 研报列表条目（非个股研报）
///
/// 东方财富列表接口返回 camelCase 字段（`orgName`/`publishDate`/`encodeUrl` 等），
/// 与 Rust 字段的 snake_case 通过 `rename_all` 映射。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportItem {
    #[serde(default)]
    pub id: i64,
    pub title: String,
    pub author: Vec<String>,
    pub org_name: String,
    /// 东方财富字段名为 `orgSName`（非 camelCase 规则的 orgShortName）
    #[serde(rename = "orgSName")]
    pub org_short_name: String,
    pub publish_date: String,
    pub encode_url: String,
    pub researcher: String,
    pub industry_name: String,
}

/// 个股研报条目（含盈利预测）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StockReportItem {
    pub title: String,
    pub stock_name: String,
    pub stock_code: String,
    pub org_name: String,
    /// 东方财富字段名 `orgSName`（非 camelCase 的 `orgShortName`）
    #[serde(rename = "orgSName")]
    pub org_short_name: String,
    pub publish_date: String,
    pub info_code: String,
    pub predict_this_year_eps: Option<String>,
    pub predict_this_year_pe: Option<String>,
    pub predict_next_year_eps: Option<String>,
    pub predict_next_year_pe: Option<String>,
    pub em_rating_name: String,
    /// 评级变动（上调/下调次数），东方财富返回整数或空字符串
    #[serde(default, deserialize_with = "deserialize_optional_i64")]
    pub rating_change: Option<i64>,
    pub industry_name: String,
    pub researcher: String,
    pub attach_pages: Option<i64>,
}

/// 研报详情（PDF 链接 + 摘要）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReportDetail {
    pub title: String,
    pub pdf_url: Option<String>,
    pub description: String,
    pub org_name: String,
    pub publish_date: String,
}

impl EastmoneyClient {
    /// 获取研报列表。
    ///
    /// `category` 研报分类，`page` 页码（从 1 开始），`size` 每页条数。
    pub async fn reports(
        &self,
        category: ReportCategory,
        page: u32,
        size: u32,
    ) -> Result<Vec<serde_json::Value>, LhbError> {
        let page = page.max(1);
        let size = size.clamp(1, 100);
        let (url, qtype, is_list) = match category {
            ReportCategory::Stock => (REPORT_LIST_URL, "0", true),
            ReportCategory::Industry => (REPORT_LIST_URL, "1", true),
            ReportCategory::StrategyReport => (REPORT_JG_URL, "2", false),
            ReportCategory::MacroResearch => (REPORT_JG_URL, "3", false),
            ReportCategory::BrokerReport => (REPORT_JG_URL, "4", false),
        };

        let page_text = page.to_string();
        let size_text = size.to_string();
        let mut params: AHashMap<&str, String> = [
            ("pageSize", size_text),
            ("pageNo", page_text.clone()),
            ("fields", String::new()),
            ("beginTime", String::new()),
            ("endTime", String::new()),
            ("qType", qtype.to_string()),
        ]
        .into();
        if is_list {
            params.extend([
                ("industryCode", "*".to_string()),
                ("industry", "*".to_string()),
                ("rating", "*".to_string()),
                ("ratingChange", "*".to_string()),
                ("orgCode", String::new()),
                ("code", String::new()),
                ("rcode", String::new()),
                ("p", page_text.clone()),
                ("pageNum", page_text.clone()),
                ("pageNumber", page_text),
            ]);
        }

        let response: serde_json::Value = self
            .client
            .get(url)
            .query(&params.iter().collect::<Vec<_>>())
            .header("Referer", "https://data.eastmoney.com/report/")
            .send()
            .await?
            .json()
            .await?;
        Ok(response["data"].as_array().cloned().unwrap_or_default())
    }

    /// 获取个股研报列表（含盈利预测）。
    pub async fn stock_reports(
        &self,
        page: u32,
        size: u32,
    ) -> Result<Vec<StockReportItem>, LhbError> {
        let items = self.reports(ReportCategory::Stock, page, size).await?;
        let reports: Vec<StockReportItem> = items
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        Ok(reports)
    }

    /// 获取非个股研报列表。
    pub async fn non_stock_reports(
        &self,
        category: ReportCategory,
        page: u32,
        size: u32,
    ) -> Result<Vec<ReportItem>, LhbError> {
        let items = self.reports(category, page, size).await?;
        let reports: Vec<ReportItem> = items
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        Ok(reports)
    }

    /// 获取研报详情（PDF 链接 + 摘要）。
    ///
    /// `info_code` 研报 infoCode（个股研报）或 encodeUrl（非个股研报）。
    /// `category` 研报分类，用于构造详情页 URL。
    pub async fn report_detail(
        &self,
        info_code: &str,
        category: ReportCategory,
    ) -> Result<ReportDetail, LhbError> {
        let url = if category == ReportCategory::Stock {
            format!("https://data.eastmoney.com/report/info/{}.html", info_code)
        } else {
            // 非个股研报详情页：encodeUrl/infocode 仅作为查询参数，不带路径段
            let (path, param) = match category {
                ReportCategory::BrokerReport => ("zw_brokerreport", "encodeUrl"),
                ReportCategory::Industry => ("zw_industry", "infocode"),
                ReportCategory::MacroResearch => ("zw_macresearch", "encodeUrl"),
                _ => ("zw_strategy", "encodeUrl"),
            };
            format!(
                "https://data.eastmoney.com/report/{}.jshtml?{}={}",
                path, param, info_code
            )
        };

        let resp = self.client.get(&url).send().await?;
        let html = resp.text().await?;

        let pdf_url = extract_pdf_url(&html);
        let description = extract_description(&html);

        Ok(ReportDetail {
            title: extract_title(&html),
            pdf_url,
            description,
            org_name: extract_org_name(&html),
            publish_date: extract_publish_date(&html),
        })
    }
}

/// 从研报详情页 HTML 中提取 PDF 链接。
fn extract_pdf_url(html: &str) -> Option<String> {
    // 个股研报: #ContentBody .rightlab href
    let re = regex::Regex::new(r#"(?i)class="rightlab"[^>]*href="([^"]+)""#).ok()?;
    if let Some(cap) = re.captures(html) {
        let url = cap[1].to_string();
        if url.starts_with("http") || url.starts_with("/") {
            return Some(if url.starts_with("http") {
                url
            } else {
                format!("https://data.eastmoney.com{url}")
            });
        }
    }
    // 非个股研报: .pdf-link href
    let re = regex::Regex::new(r#"(?i)class="pdf-link"[^>]*href="([^"]+)""#).ok()?;
    if let Some(cap) = re.captures(html) {
        let url = cap[1].to_string();
        return Some(if url.starts_with("http") {
            url
        } else {
            format!("https://data.eastmoney.com{url}")
        });
    }
    None
}

/// 容忍东方财富 `ratingChange` 的空字符串（`""`）/ null / 整数三种形态。
fn deserialize_optional_i64<'de, D>(de: D) -> Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = serde_json::Value::deserialize(de)?;
    match v {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(s) if s.trim().is_empty() => Ok(None),
        serde_json::Value::Number(n) => n
            .as_i64()
            .map(Some)
            .ok_or_else(|| serde::de::Error::custom("expected integer")),
        _ => Err(serde::de::Error::custom("unexpected ratingChange value")),
    }
}

/// 去掉 HTML 标签、折叠空白，得到纯文本。
fn strip_html(raw: &str) -> String {
    let strip_tags = regex::Regex::new(r"<[^>]+>").ok();
    let collapse = regex::Regex::new(r"\s+").ok();
    let text = strip_tags
        .map(|re| re.replace_all(raw, " "))
        .unwrap_or_else(|| raw.into());
    collapse
        .map(|re| re.replace_all(&text, " ").trim().to_string())
        .unwrap_or_else(|| text.trim().to_string())
}

/// 从研报详情页 HTML 中提取正文摘要（纯文本）。
///
/// 个股与非个股详情页的正文都位于 `.ctx-content`（旧版个股页为 `.newsContent`），
/// 内容为多行 HTML（`<p>` 等标签），提取后去掉标签、折叠空白得到纯文本。
fn extract_description(html: &str) -> String {
    let Some(re) =
        regex::Regex::new(r#"(?is)class="(?:ctx-content|newsContent)"[^>]*>(.*?)</div>"#).ok()
    else {
        return String::new();
    };
    let Some(cap) = re.captures(html) else {
        return String::new();
    };
    strip_html(&cap[1])
}

/// 从研报详情页 HTML 中提取标题（`<h1>` 标签内容）。
fn extract_title(html: &str) -> String {
    let Some(re) = regex::Regex::new(r#"(?is)<h1[^>]*>(.*?)</h1>"#).ok() else {
        return String::new();
    };
    let Some(cap) = re.captures(html) else {
        return String::new();
    };
    strip_html(&cap[1])
}

/// 从研报详情页 HTML 中提取机构名称（`publish-date` 后的下一个 `<span>`）。
fn extract_org_name(html: &str) -> String {
    let Some(re) =
        regex::Regex::new(r#"(?is)<span id="publish-date"[^>]*></span>\s*<span>([^<]+)</span>"#)
            .ok()
    else {
        return String::new();
    };
    let Some(cap) = re.captures(html) else {
        return String::new();
    };
    cap[1].trim().to_string()
}

/// 从研报详情页 HTML 中提取发布日期（`notice_date` 字段，格式 `YYYY-MM-DD HH:MM:SS`）。
fn extract_publish_date(html: &str) -> String {
    let Some(re) = regex::Regex::new(r#""notice_date":"([^"]+)""#).ok() else {
        return String::new();
    };
    let Some(cap) = re.captures(html) else {
        return String::new();
    };
    cap[1].to_string()
}

// ─── 行情接口（按 akshare 移植） ─────────────────────────────────────────

const ZT_POOL_URL: &str = "https://push2ex.eastmoney.com/getTopicZTPool";
const ZB_POOL_URL: &str = "https://push2ex.eastmoney.com/getTopicZBPool";
const DT_POOL_URL: &str = "https://push2ex.eastmoney.com/getTopicDTPool";
const YESTERDAY_ZT_POOL_URL: &str = "https://push2ex.eastmoney.com/getYesterdayZTPool";
const QS_POOL_URL: &str = "https://push2ex.eastmoney.com/getTopicQSPool";
const STOCK_CHANGE_URL: &str = "https://push2ex.eastmoney.com/getAllStockChanges";
const BOARD_CHANGE_URL: &str = "https://push2ex.eastmoney.com/getAllBKChanges";
const QUOTE_SNAPSHOT_URL: &str = "https://push2.eastmoney.com/api/qt/ulist.np/get";
const REPORT_LIST_URL: &str = "https://reportapi.eastmoney.com/report/list";
const REPORT_JG_URL: &str = "https://reportapi.eastmoney.com/report/jg";
const TREND_URL: &str = "https://push2his.eastmoney.com/api/qt/stock/trends2/get";
const KLINE_URL: &str = "https://push2his.eastmoney.com/api/qt/stock/kline/get";
const FUND_FLOW_URL: &str = "https://push2his.eastmoney.com/api/qt/stock/fflow/daykline/get";
const BOARD_SEARCH_URL: &str = "https://searchapi.eastmoney.com/api/suggest/get";
const STOCK_BOARDS_URL: &str = "https://push2delay2.eastmoney.com/api/qt/slist/get";
const MARKET_LIST_URL: &str = "https://82.push2.eastmoney.com/api/qt/clist/get";
/// 东财榜单的备用网关：主站对部分 `fs`（如 `m:90` 板块）会直接掐连接，
/// 资金流榜单在两个网关之间轮一次。
const MARKET_LIST_URL_DELAY: &str = "https://push2delay.eastmoney.com/api/qt/clist/get";
const UT: &str = "7eea3edcaed734bea9cbfc24409ed989";
const SEARCH_TOKEN: &str = "D43BF722C8E33BDC906FB84D85E326E8";
const MARKET_LIST_PAGE_SIZE: u32 = 100;
const MARKET_LIST_MAX_PAGES: u32 = 100;
const MARKET_LIST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const POOL_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// 资金流榜单一次最多取多少条（东财单页上限）。
const FUND_FLOW_LIST_MAX: usize = 100;
const FUND_FLOW_STOCK_FS: &str = "m:0+t:6,m:0+t:80,m:1+t:2,m:1+t:23";
const FUND_FLOW_STOCK_FIELDS: &str = "f2,f3,f12,f13,f14,f62,f66,f72,f78,f84,f184";
const FUND_FLOW_UT: &str = "8dec03ba335b81bf4ebdf7b29ec27d15";
const FUND_FLOW_BOARD_FIELDS: &str = "f3,f12,f14,f62,f104,f105,f106,f128,f136,f184";
const STOCK_BOARD_FIELDS: &str = "f3,f12,f13,f14,f104,f105,f106,f128,f136,f140,f141";
const BOARD_RANKING_FIELDS: &str = "f3,f12,f14,f62,f104,f105,f106,f128,f136,f184";
const BOARD_RANKING_SAFE_FIELDS: &str = "f3,f12,f14,f104,f105,f106";
const BOARD_CONSTITUENT_FIELDS: &str = "f2,f3,f4,f8,f9,f10,f12,f13,f14,f20,f21";
const QUOTE_SNAPSHOT_FIELDS: &str = "f2,f3,f5,f6,f8,f9,f10,f12,f13,f14,f20,f21,f23,f26";
const QUOTE_SNAPSHOT_CHUNK_SIZE: usize = 80;

/// 东财盘口异动类型：`(代码, 名称, 方向)`，方向 1=偏多，-1=偏空。
pub static STOCK_CHANGE_TYPES: [(&str, &str, i32); 22] = [
    ("8201", "火箭发射", 1),
    ("8202", "快速反弹", 1),
    ("8193", "大笔买入", 1),
    ("4", "封涨停板", 1),
    ("32", "打开跌停板", 1),
    ("64", "有大买盘", 1),
    ("8207", "竞价上涨", 1),
    ("8209", "高开5日线", 1),
    ("8211", "向上缺口", 1),
    ("8213", "60日新高", 1),
    ("8215", "60日大幅上涨", 1),
    ("8204", "加速下跌", -1),
    ("8203", "高台跳水", -1),
    ("8194", "大笔卖出", -1),
    ("8", "封跌停板", -1),
    ("16", "打开涨停板", -1),
    ("128", "有大卖盘", -1),
    ("8208", "竞价下跌", -1),
    ("8210", "低开5日线", -1),
    ("8212", "向下缺口", -1),
    ("8214", "60日新低", -1),
    ("8216", "60日大幅下跌", -1),
];

/// 个股实时快照（东财 `ulist.np/get` 字段）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockQuote {
    pub symbol: String,
    pub code: String,
    pub name: String,
    pub price: Option<f64>,
    /// 单位：百分比（例如 10.05）。
    pub change_percent: Option<f64>,
    pub volume: Option<f64>,
    pub amount: Option<f64>,
    /// 单位：百分比。
    pub turnover_rate: Option<f64>,
    pub pe: Option<f64>,
    pub volume_ratio: Option<f64>,
    pub total_market_cap: Option<f64>,
    pub float_market_cap: Option<f64>,
    pub pb: Option<f64>,
    /// 上市日期，格式 `YYYYMMDD`。
    pub listing_date: Option<String>,
}

/// 个股盘口异动事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockChangeEvent {
    /// 发生时间，格式 `HH:MM:SS`。
    pub time: String,
    pub code: String,
    pub symbol: String,
    pub name: String,
    pub event_type_code: i32,
    pub event_type: String,
    pub direction: i32,
    /// 原始附加信息，字段随异动类型变化。
    pub info: String,
}

/// 板块异动聚合条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardChangeSummary {
    pub code: String,
    pub name: String,
    /// 单位：百分比。
    pub change_percent: Option<f64>,
    pub main_net_inflow: Option<f64>,
    pub total_changes: u32,
    pub top_stock_code: Option<String>,
    pub top_stock_name: Option<String>,
    pub top_direction: Option<String>,
    pub event_types: Vec<BoardEventTypeCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardEventTypeCount {
    pub event_type_code: i32,
    pub event_type: String,
    pub count: u32,
}

// ─── Domain types ────────────────────────────────────────────────────────────

/// 涨停统计：最近 `days` 个交易日内涨停 `count` 次。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitUpStats {
    pub days: u32,
    pub count: u32,
}

/// 涨停股池条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LimitUpStock {
    pub code: String,
    pub name: String,
    pub price: Option<f64>,
    pub change_percent: Option<f64>,
    pub amount: Option<f64>,
    pub float_market_cap: Option<f64>,
    pub total_market_cap: Option<f64>,
    pub turnover_rate: Option<f64>,
    pub consecutive_boards: Option<u32>,
    /// 首次封板时间，格式 `HH:MM:SS`。
    pub first_seal_time: Option<String>,
    /// 最后封板时间，格式 `HH:MM:SS`。
    pub last_seal_time: Option<String>,
    /// 封板资金（元）。
    pub seal_funds: Option<f64>,
    pub broken_times: Option<u32>,
    pub industry: Option<String>,
    pub limit_up_stats: Option<LimitUpStats>,
}

/// 炸板股池条目（曾触及涨停但当前未封住）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrokenBoardStock {
    pub code: String,
    pub name: String,
    pub price: Option<f64>,
    /// 涨停价。
    pub limit_up_price: Option<f64>,
    pub change_percent: Option<f64>,
    pub amount: Option<f64>,
    pub float_market_cap: Option<f64>,
    pub total_market_cap: Option<f64>,
    pub turnover_rate: Option<f64>,
    /// 首次封板时间，格式 `HH:MM:SS`。
    pub first_seal_time: Option<String>,
    pub broken_times: Option<u32>,
    pub amplitude: Option<f64>,
    /// 涨速。
    pub speed: Option<f64>,
    pub industry: Option<String>,
    pub limit_up_stats: Option<LimitUpStats>,
}

/// 跌停股池条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LimitDownStock {
    pub code: String,
    pub name: String,
    pub price: Option<f64>,
    pub change_percent: Option<f64>,
    pub amount: Option<f64>,
    pub float_market_cap: Option<f64>,
    pub total_market_cap: Option<f64>,
    pub pe: Option<f64>,
    pub turnover_rate: Option<f64>,
    /// 封单资金（元）。
    pub seal_funds: Option<f64>,
    /// 最后封板时间，格式 `HH:MM:SS`。
    pub last_seal_time: Option<String>,
    /// 板上成交额（元）。
    pub board_amount: Option<f64>,
    pub consecutive_limit_down: Option<u32>,
    pub open_times: Option<u32>,
    pub industry: Option<String>,
}

/// 昨日涨停股池条目（含今日表现）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct YesterdayLimitUpStock {
    pub code: String,
    pub name: String,
    pub price: Option<f64>,
    pub limit_up_price: Option<f64>,
    pub change_percent: Option<f64>,
    pub amount: Option<f64>,
    pub float_market_cap: Option<f64>,
    pub total_market_cap: Option<f64>,
    pub turnover_rate: Option<f64>,
    pub amplitude: Option<f64>,
    pub speed: Option<f64>,
    /// 昨日封板时间，格式 `HH:MM:SS`。
    pub yesterday_first_seal_time: Option<String>,
    pub yesterday_consecutive_boards: Option<u32>,
    pub industry: Option<String>,
    pub limit_up_stats: Option<LimitUpStats>,
}

/// 强势股池条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrongStock {
    pub code: String,
    pub name: String,
    pub price: Option<f64>,
    pub limit_up_price: Option<f64>,
    pub change_percent: Option<f64>,
    pub amount: Option<f64>,
    pub float_market_cap: Option<f64>,
    pub total_market_cap: Option<f64>,
    pub turnover_rate: Option<f64>,
    pub volume_ratio: Option<f64>,
    pub speed: Option<f64>,
    pub is_new_high: Option<bool>,
    /// 东财入选理由编码：1=60日新高，2=近期多次涨停，3=两者兼有。
    pub selection_reason: Option<u32>,
    pub industry: Option<String>,
    pub limit_up_stats: Option<LimitUpStats>,
}

/// 全市场个股行情条目。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketStock {
    /// 股票原始代码（6 位）。
    pub code: String,
    /// 规范化代码，例如 `600519.SS`、`300750.SZ`、`920001.BJ`。
    pub symbol: String,
    pub name: String,
    pub price: Option<f64>,
    /// 涨跌幅，单位：%。
    pub change_percent: Option<f64>,
    pub turnover_rate: Option<f64>,
    pub total_market_cap: Option<f64>,
    pub float_market_cap: Option<f64>,
}

/// 个股排行榜请求。
#[derive(Debug, Clone, Copy)]
pub struct StockRankingRequest {
    pub order: StockRankingOrder,
    pub market: StockMarketFilter,
    pub exclude_st: bool,
    pub offset: usize,
    pub limit: usize,
}

impl Default for StockRankingRequest {
    fn default() -> Self {
        Self {
            order: StockRankingOrder::Gainers,
            market: StockMarketFilter::All,
            exclude_st: false,
            offset: 0,
            limit: 100,
        }
    }
}

/// 一页个股排行。`next_offset` 为 `None` 表示已到末尾。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockRankingPage {
    pub items: Vec<MarketStock>,
    pub next_offset: Option<usize>,
}

/// 个股排行榜方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StockRankingOrder {
    Gainers,
    Losers,
}

impl StockRankingOrder {
    const fn sort_order(self) -> &'static str {
        match self {
            Self::Gainers => "1",
            Self::Losers => "0",
        }
    }
}

impl FromStr for StockRankingOrder {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "gainers" | "gain" | "up" | "涨幅" => Ok(Self::Gainers),
            "losers" | "lose" | "down" | "跌幅" => Ok(Self::Losers),
            other => bail!("不支持的个股排行方向: {other}（可选 gainers/losers）"),
        }
    }
}

/// 个股市场/板块过滤。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StockMarketFilter {
    All,
    MainBoard,
    ChiNext,
    StarMarket,
}

impl StockMarketFilter {
    const fn fs(self) -> &'static str {
        match self {
            Self::All => "m:0+t:6,m:0+t:80,m:1+t:2,m:1+t:23",
            Self::MainBoard => "m:1+t:2,m:0+t:6",
            Self::ChiNext => "m:0+t:80",
            Self::StarMarket => "m:1+t:23",
        }
    }
}

impl FromStr for StockMarketFilter {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "all" | "全部" => Ok(Self::All),
            "main" | "main-board" | "主板" => Ok(Self::MainBoard),
            "chinext" | "cyb" | "创业板" => Ok(Self::ChiNext),
            "star" | "star-market" | "kcb" | "科创板" => Ok(Self::StarMarket),
            other => bail!("不支持的个股市场: {other}"),
        }
    }
}

/// 分钟周期。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MinutePeriod {
    One,
    Five,
    Fifteen,
    Thirty,
    Sixty,
}

impl MinutePeriod {
    const fn as_klt(self) -> &'static str {
        match self {
            Self::One => "1",
            Self::Five => "5",
            Self::Fifteen => "15",
            Self::Thirty => "30",
            Self::Sixty => "60",
        }
    }
}

impl FromStr for MinutePeriod {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "1" | "1m" | "one" => Ok(Self::One),
            "5" | "5m" | "five" => Ok(Self::Five),
            "15" | "15m" | "fifteen" => Ok(Self::Fifteen),
            "30" | "30m" | "thirty" => Ok(Self::Thirty),
            "60" | "60m" | "sixty" => Ok(Self::Sixty),
            other => bail!("不支持的分钟周期: {other}（可选 1/5/15/30/60）"),
        }
    }
}

/// 复权方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Adjust {
    #[default]
    None,
    Qfq,
    Hfq,
}

impl Adjust {
    const fn as_code(self) -> &'static str {
        match self {
            Self::None => "0",
            Self::Qfq => "1",
            Self::Hfq => "2",
        }
    }
}

/// 个股分钟 K 线。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MinuteCandle {
    /// `YYYY-MM-DD HH:MM:SS`
    pub time: String,
    pub open: Option<f64>,
    pub close: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    /// 成交量（手）。
    pub volume: Option<f64>,
    /// 成交额（元）。
    pub amount: Option<f64>,
    /// 均价，仅 1 分钟接口提供。
    pub avg_price: Option<f64>,
    pub change_percent: Option<f64>,
    pub change_amount: Option<f64>,
    pub amplitude: Option<f64>,
    pub turnover_rate: Option<f64>,
}

/// 分钟 K 线请求（可选参数较多，使用 builder）。
#[derive(Debug, Clone)]
pub struct MinuteHistRequest {
    pub symbol: String,
    pub period: MinutePeriod,
    pub adjust: Adjust,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    /// 只保留最后 N 根 K 线；`None` 表示全部。
    pub limit: Option<usize>,
}

impl MinuteHistRequest {
    pub fn new(symbol: impl Into<String>) -> Self {
        Self {
            symbol: symbol.into(),
            period: MinutePeriod::Five,
            adjust: Adjust::None,
            start_time: None,
            end_time: None,
            limit: None,
        }
    }

    #[must_use]
    pub fn period(mut self, period: MinutePeriod) -> Self {
        self.period = period;
        self
    }

    #[must_use]
    pub fn adjust(mut self, adjust: Adjust) -> Self {
        self.adjust = adjust;
        self
    }

    #[must_use]
    pub fn start_time(mut self, value: impl Into<String>) -> Self {
        self.start_time = Some(value.into());
        self
    }

    #[must_use]
    pub fn end_time(mut self, value: impl Into<String>) -> Self {
        self.end_time = Some(value.into());
        self
    }

    #[must_use]
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }
}

/// 个股单日资金流向。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FundFlowDay {
    pub date: String,
    pub close: Option<f64>,
    pub change_percent: Option<f64>,
    /// 主力净流入（元）。
    pub main_net: Option<f64>,
    /// 主力净流入占比（%）。
    pub main_net_ratio: Option<f64>,
    pub super_large_net: Option<f64>,
    pub super_large_ratio: Option<f64>,
    pub large_net: Option<f64>,
    pub large_ratio: Option<f64>,
    pub medium_net: Option<f64>,
    pub medium_ratio: Option<f64>,
    pub small_net: Option<f64>,
    pub small_ratio: Option<f64>,
}

/// 资金流榜单方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FundFlowOrder {
    /// 主力净额降序（净流入最多在前）。
    Inflow,
    /// 主力净额升序（净流出最多在前）。
    Outflow,
}

impl FundFlowOrder {
    const fn po(self) -> &'static str {
        match self {
            Self::Inflow => "1",
            Self::Outflow => "0",
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inflow => "inflow",
            Self::Outflow => "outflow",
        }
    }
}

impl FromStr for FundFlowOrder {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "inflow" | "in" | "净流入" => Ok(Self::Inflow),
            "outflow" | "out" | "净流出" => Ok(Self::Outflow),
            other => bail!("不支持的资金流方向: {other}（可选 inflow/outflow）"),
        }
    }
}

/// 资金流板块分类（东财 `m:90 t:2` 行业 / `m:90 t:3` 概念）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FundFlowBoardKind {
    Industry,
    Concept,
}

impl FundFlowBoardKind {
    const fn fs(self) -> &'static str {
        match self {
            // 东财「行业资金流」页自己的口径：`m:90 s:4` 是一份**互不重叠**
            // 的行业列表（128 个）；`m:90 t:2` 会把一级/二级/三级一起返回来
            // （电子 / 半导体 / 半导体设备 同时出现，同一笔钱算三遍）。
            Self::Industry => "m:90+s:4",
            Self::Concept => "m:90+t:3",
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Industry => "industry",
            Self::Concept => "concept",
        }
    }
}

impl FromStr for FundFlowBoardKind {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "industry" | "hy" | "行业" => Ok(Self::Industry),
            "concept" | "gn" | "概念" => Ok(Self::Concept),
            other => bail!("不支持的板块分类: {other}（可选 industry/concept）"),
        }
    }
}

/// 板块涨幅榜分类（对应原「板块排行」的全部/概念/行业/风格）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardRankingKind {
    All,
    Concept,
    Industry,
    Style,
}

impl BoardRankingKind {
    const fn fs(self) -> &'static str {
        match self {
            // 东财「领涨板块」首页同款口径：行业 + 概念 + 地域，合并排序。
            Self::All => "m:90+s:4,m:90+t:3+f:!50,m:90+t:1+f:!50",
            Self::Concept => "m:90+t:3+f:!50",
            // `s:4` 是互不重叠的行业列表（`t:2` 会把一/二/三级行业混在一起）。
            Self::Industry => "m:90+s:4",
            // 东财没有独立的「风格板块」分组，风格板在概念列表里，先沿用概念口径。
            Self::Style => "m:90+t:3+f:!50",
        }
    }
}

/// 个股资金流榜单条目（东财实时快照，金额单位元）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockFundFlow {
    pub symbol: String,
    pub code: String,
    pub name: String,
    pub price: Option<f64>,
    pub change_percent: Option<f64>,
    /// 主力净流入（元）。
    pub main_net: Option<f64>,
    /// 主力净占比（%）。
    pub main_net_ratio: Option<f64>,
    pub super_large_net: Option<f64>,
    pub large_net: Option<f64>,
    pub medium_net: Option<f64>,
    pub small_net: Option<f64>,
}

/// 板块资金流榜单条目（金额单位元）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardFundFlow {
    pub code: String,
    pub name: String,
    pub change_percent: Option<f64>,
    pub main_net: Option<f64>,
    pub main_net_ratio: Option<f64>,
    pub rise_count: u32,
    pub fall_count: u32,
    pub stay_count: u32,
    pub leading_stock: Option<String>,
    pub leading_stock_pct: Option<f64>,
    /// 领涨股的 Yahoo 风格代码（如 `603057.SS`），上游没给市场时为空。
    #[serde(default)]
    pub leading_stock_symbol: Option<String>,
}

/// 板块成分股（东财 clist `fs=b:BKxxxx`，涨跌幅单位为 %）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardConstituent {
    pub symbol: String,
    pub code: String,
    pub name: String,
    pub price: Option<f64>,
    pub change_percent: Option<f64>,
    pub change_amount: Option<f64>,
    pub turnover_rate: Option<f64>,
    pub volume_ratio: Option<f64>,
    pub pe_rate: Option<f64>,
    pub total_market_cap: Option<f64>,
    pub float_market_cap: Option<f64>,
}

/// 个股所属板块（东财 `slist/get?spt=3`，涨跌幅单位为 %）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockBoard {
    pub code: String,
    pub name: String,
    pub change_percent: Option<f64>,
    pub rise_count: u32,
    pub fall_count: u32,
    pub stay_count: u32,
    pub leading_stock: Option<String>,
    pub leading_stock_pct: Option<f64>,
}

/// 板块 K 线周期。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BoardPeriod {
    #[default]
    Day,
    Week,
    Month,
}

impl BoardPeriod {
    const fn as_klt(self) -> &'static str {
        match self {
            Self::Day => "101",
            Self::Week => "102",
            Self::Month => "103",
        }
    }
}

impl FromStr for BoardPeriod {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "day" | "daily" | "日" | "日k" => Ok(Self::Day),
            "week" | "weekly" | "周" | "周k" => Ok(Self::Week),
            "month" | "monthly" | "月" | "月k" => Ok(Self::Month),
            other => bail!("不支持的板块周期: {other}（可选 day/week/month）"),
        }
    }
}

/// 板块历史 K 线。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardKline {
    pub date: String,
    pub open: Option<f64>,
    pub close: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub change_percent: Option<f64>,
    pub change_amount: Option<f64>,
    /// 成交量（手）。
    pub volume: Option<f64>,
    /// 成交额（元）。
    pub amount: Option<f64>,
    pub amplitude: Option<f64>,
    pub turnover_rate: Option<f64>,
}

/// 板块历史 K 线请求。
#[derive(Debug, Clone)]
pub struct BoardKlineRequest {
    /// 板块代码（`BKxxxx`）或板块名称。
    pub board: String,
    pub period: BoardPeriod,
    pub adjust: Adjust,
    /// `YYYYMMDD` 或 `YYYY-MM-DD`。
    pub start_date: String,
    /// `YYYYMMDD` 或 `YYYY-MM-DD`。
    pub end_date: String,
    /// 只保留最后 N 根 K 线；`None` 表示全部。
    pub limit: Option<usize>,
}

impl BoardKlineRequest {
    pub fn new(board: impl Into<String>) -> Self {
        Self {
            board: board.into(),
            period: BoardPeriod::Day,
            adjust: Adjust::None,
            start_date: "19900101".to_string(),
            end_date: "20500101".to_string(),
            limit: None,
        }
    }

    #[must_use]
    pub fn period(mut self, period: BoardPeriod) -> Self {
        self.period = period;
        self
    }

    #[must_use]
    pub fn adjust(mut self, adjust: Adjust) -> Self {
        self.adjust = adjust;
        self
    }

    #[must_use]
    pub fn date_range(
        mut self,
        start_date: impl Into<String>,
        end_date: impl Into<String>,
    ) -> Self {
        self.start_date = start_date.into();
        self.end_date = end_date.into();
        self
    }

    #[must_use]
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }
}

impl EastmoneyClient {
    /// 获取全市场个股涨幅/跌幅榜。
    ///
    /// 东方财富负责按 `f3`（涨跌幅）排序和分页；ST 使用股票名称中的
    /// `ST`/`*ST` 标识过滤。返回值已按请求方向排序。
    ///
    /// # Errors
    /// Returns an error if pagination parameters are invalid, the HTTP request
    /// fails, or the response cannot be parsed.
    pub async fn stock_rankings(&self, request: StockRankingRequest) -> Result<StockRankingPage> {
        if request.limit == 0 {
            bail!("个股排行数量必须大于 0");
        }

        let mut items = Vec::with_capacity(request.limit);
        let mut matched = 0usize;
        let mut page = 1u32;
        let mut reached_end = false;

        while items.len() < request.limit {
            if page > MARKET_LIST_MAX_PAGES {
                bail!("个股排行分页超过上限");
            }
            let response = self
                .client
                .get(MARKET_LIST_URL)
                .query(&[
                    ("pn", page.to_string()),
                    ("pz", MARKET_LIST_PAGE_SIZE.to_string()),
                    ("po", request.order.sort_order().to_string()),
                    ("np", "1".to_string()),
                    ("ut", UT.to_string()),
                    ("fltt", "2".to_string()),
                    ("invt", "2".to_string()),
                    ("fid", "f3".to_string()),
                    ("fs", request.market.fs().to_string()),
                    ("fields", "f2,f3,f8,f12,f13,f14,f20,f21".to_string()),
                ])
                .header(
                    "Referer",
                    "https://quote.eastmoney.com/center/gridlist.html",
                )
                .timeout(MARKET_LIST_TIMEOUT)
                .send()
                .await
                .context("个股排行请求失败")?
                .text()
                .await
                .context("个股排行响应读取失败")?;
            let response: Value =
                serde_json::from_str(&response).context("个股排行响应不是合法 JSON")?;

            let total = response["data"]["total"].as_u64().unwrap_or_default();
            let rows = response["data"]["diff"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if rows.is_empty() {
                reached_end = true;
                break;
            }

            for row in rows {
                let Some(stock) = parse_market_stock_row(&row) else {
                    continue;
                };
                if stock.symbol.ends_with(".BJ") {
                    continue;
                }
                if request.exclude_st && is_st_name(&stock.name) {
                    continue;
                }
                if matched < request.offset {
                    matched += 1;
                    continue;
                }
                matched += 1;
                items.push(stock);
                if items.len() == request.limit {
                    break;
                }
            }

            if page as u64 * u64::from(MARKET_LIST_PAGE_SIZE) >= total {
                reached_end = true;
                break;
            }
            page += 1;
        }

        let next_offset = if items.len() < request.limit || reached_end {
            None
        } else {
            Some(request.offset.saturating_add(items.len()))
        };
        Ok(StockRankingPage { items, next_offset })
    }

    /// 涨停股池。
    ///
    /// `date` 使用 `YYYYMMDD` 或 `YYYY-MM-DD`，例如 `20261021`。
    ///
    /// # Errors
    /// Returns an error if the date is invalid, the HTTP request fails, or the
    /// response cannot be parsed.
    pub async fn limit_up_pool(&self, date: &str) -> Result<Vec<LimitUpStock>> {
        let date = compact_date(date)?;
        let response: Value = self
            .client
            .get(ZT_POOL_URL)
            .query(&[
                ("ut", UT),
                ("dpt", "wz.ztzt"),
                ("Pageindex", "0"),
                ("pagesize", "10000"),
                ("sort", "fbt:asc"),
                ("date", date.as_str()),
            ])
            .timeout(POOL_REQUEST_TIMEOUT)
            .send()
            .await
            .context("涨停股池请求失败")?
            .json()
            .await
            .context("涨停股池响应不是合法 JSON")?;

        let Some(pool) = response["data"]["pool"].as_array() else {
            return Ok(Vec::new());
        };
        Ok(pool.iter().filter_map(parse_limit_up_row).collect())
    }

    /// 炸板股池（曾涨停但当前未封住）。
    ///
    /// 东方财富只提供最近约 30 个交易日的数据。
    ///
    /// # Errors
    /// Returns an error if the date is invalid, the HTTP request fails, or the
    /// response cannot be parsed.
    pub async fn broken_board_pool(&self, date: &str) -> Result<Vec<BrokenBoardStock>> {
        let date = compact_date(date)?;
        let response: Value = self
            .client
            .get(ZB_POOL_URL)
            .query(&[
                ("ut", UT),
                ("dpt", "wz.ztzt"),
                ("Pageindex", "0"),
                ("pagesize", "5000"),
                ("sort", "fbt:asc"),
                ("date", date.as_str()),
            ])
            .timeout(POOL_REQUEST_TIMEOUT)
            .send()
            .await
            .context("炸板股池请求失败")?
            .json()
            .await
            .context("炸板股池响应不是合法 JSON")?;

        let Some(pool) = response["data"]["pool"].as_array() else {
            return Ok(Vec::new());
        };
        Ok(pool.iter().filter_map(parse_broken_board_row).collect())
    }

    /// 跌停股池。
    ///
    /// `date` 使用 `YYYYMMDD` 或 `YYYY-MM-DD`。东方财富只提供最近约 30 个交易日的数据。
    ///
    /// # Errors
    /// Returns an error if the date is invalid, the HTTP request fails, or the
    /// response cannot be parsed.
    pub async fn limit_down_pool(&self, date: &str) -> Result<Vec<LimitDownStock>> {
        let date = compact_date(date)?;
        let response: Value = self
            .client
            .get(DT_POOL_URL)
            .query(&[
                ("ut", UT),
                ("dpt", "wz.ztzt"),
                ("Pageindex", "0"),
                ("pagesize", "10000"),
                ("sort", "fund:asc"),
                ("date", date.as_str()),
            ])
            .timeout(POOL_REQUEST_TIMEOUT)
            .send()
            .await
            .context("跌停股池请求失败")?
            .json()
            .await
            .context("跌停股池响应不是合法 JSON")?;

        let Some(pool) = response["data"]["pool"].as_array() else {
            return Ok(Vec::new());
        };
        Ok(pool.iter().filter_map(parse_limit_down_row).collect())
    }

    /// 昨日涨停股池（昨日封板、今日表现）。
    ///
    /// `date` 是查询交易日，接口返回该日之前一个交易日的涨停股。
    ///
    /// # Errors
    /// Returns an error if the date is invalid, the HTTP request fails, or the
    /// response cannot be parsed.
    pub async fn yesterday_limit_up_pool(&self, date: &str) -> Result<Vec<YesterdayLimitUpStock>> {
        let date = compact_date(date)?;
        let response: Value = self
            .client
            .get(YESTERDAY_ZT_POOL_URL)
            .query(&[
                ("ut", UT),
                ("dpt", "wz.ztzt"),
                ("Pageindex", "0"),
                ("pagesize", "5000"),
                ("sort", "zs:desc"),
                ("date", date.as_str()),
            ])
            .timeout(POOL_REQUEST_TIMEOUT)
            .send()
            .await
            .context("昨日涨停股池请求失败")?
            .json()
            .await
            .context("昨日涨停股池响应不是合法 JSON")?;

        let Some(pool) = response["data"]["pool"].as_array() else {
            return Ok(Vec::new());
        };
        Ok(pool
            .iter()
            .filter_map(parse_yesterday_limit_up_row)
            .collect())
    }

    /// 强势股池（60 日新高、近期多次涨停或两者兼有）。
    ///
    /// # Errors
    /// Returns an error if the date is invalid, the HTTP request fails, or the
    /// response cannot be parsed.
    pub async fn strong_stock_pool(&self, date: &str) -> Result<Vec<StrongStock>> {
        let date = compact_date(date)?;
        let response: Value = self
            .client
            .get(QS_POOL_URL)
            .query(&[
                ("ut", UT),
                ("dpt", "wz.ztzt"),
                ("Pageindex", "0"),
                ("pagesize", "5000"),
                ("sort", "zdp:desc"),
                ("date", date.as_str()),
            ])
            .timeout(POOL_REQUEST_TIMEOUT)
            .send()
            .await
            .context("强势股池请求失败")?
            .json()
            .await
            .context("强势股池响应不是合法 JSON")?;

        let Some(pool) = response["data"]["pool"].as_array() else {
            return Ok(Vec::new());
        };
        Ok(pool.iter().filter_map(parse_strong_stock_row).collect())
    }

    /// 批量个股实时快照（东财 `ulist.np/get`）。
    ///
    /// # Errors
    /// 代码无法识别、请求失败或响应结构不符合约定时返回错误。
    pub async fn quote_snapshots(&self, symbols: &[String]) -> Result<Vec<StockQuote>> {
        if symbols.is_empty() {
            return Ok(Vec::new());
        }

        let mut quotes = Vec::with_capacity(symbols.len());
        for chunk in symbols.chunks(QUOTE_SNAPSHOT_CHUNK_SIZE) {
            let mut secids = Vec::with_capacity(chunk.len());
            for symbol in chunk {
                secids.push(stock_secid(symbol)?);
            }
            let secids = secids.join(",");
            let response: Value = self
                .client
                .get(QUOTE_SNAPSHOT_URL)
                .query(&[
                    ("ut", UT),
                    ("fltt", "2"),
                    ("invt", "2"),
                    ("fields", QUOTE_SNAPSHOT_FIELDS),
                    ("secids", secids.as_str()),
                ])
                .header("Referer", "https://quote.eastmoney.com/")
                .timeout(POOL_REQUEST_TIMEOUT)
                .send()
                .await
                .context("个股快照请求失败")?
                .json()
                .await
                .context("个股快照响应不是合法 JSON")?;

            let rc = response["rc"].as_i64().unwrap_or_default();
            if rc != 0 {
                bail!("个股快照响应异常: rc={rc}");
            }
            let rows = collect_diff_rows(&response["data"]);
            quotes.extend(rows.iter().filter_map(parse_stock_quote_row));
        }
        Ok(quotes)
    }

    /// 个股盘口异动（东财 `getAllStockChanges`）。
    ///
    /// `event_type_code` 必须来自 [`STOCK_CHANGE_TYPES`]。
    ///
    /// # Errors
    /// 异动类型非法、请求失败或响应结构不符合约定时返回错误。
    pub async fn stock_changes(&self, event_type_code: &str) -> Result<Vec<StockChangeEvent>> {
        let (event_type, direction) = stock_change_type(event_type_code)
            .with_context(|| format!("不支持的盘口异动类型: {event_type_code}"))?;
        let response: Value = self
            .client
            .get(STOCK_CHANGE_URL)
            .query(&[
                ("type", event_type_code),
                ("pageindex", "0"),
                ("pagesize", "5000"),
                ("ut", UT),
                ("dpt", "wzchanges"),
            ])
            .header("Referer", "https://quote.eastmoney.com/")
            .timeout(POOL_REQUEST_TIMEOUT)
            .send()
            .await
            .context("个股盘口异动请求失败")?
            .json()
            .await
            .context("个股盘口异动响应不是合法 JSON")?;

        let Some(rows) = response["data"]["allstock"].as_array() else {
            return Ok(Vec::new());
        };
        let query_code = event_type_code.parse::<i32>().unwrap_or_default();
        Ok(rows
            .iter()
            .filter_map(|row| parse_stock_change_row(row, query_code, event_type, direction))
            .collect())
    }

    /// 当日板块异动聚合（东财 `getAllBKChanges`）。
    ///
    /// # Errors
    /// 请求失败或响应结构不符合约定时返回错误。
    pub async fn board_changes(&self) -> Result<Vec<BoardChangeSummary>> {
        let response: Value = self
            .client
            .get(BOARD_CHANGE_URL)
            .query(&[
                ("ut", UT),
                ("dpt", "wzchanges"),
                ("pageindex", "0"),
                ("pagesize", "5000"),
            ])
            .header("Referer", "https://quote.eastmoney.com/")
            .timeout(POOL_REQUEST_TIMEOUT)
            .send()
            .await
            .context("板块异动请求失败")?
            .json()
            .await
            .context("板块异动响应不是合法 JSON")?;

        let Some(rows) = response["data"]["allbk"].as_array() else {
            return Ok(Vec::new());
        };
        Ok(rows.iter().filter_map(parse_board_change_row).collect())
    }

    /// 个股分钟 K 线。
    ///
    /// 1 分钟周期返回均价；5/15/30/60 分钟周期返回涨跌幅、振幅、换手率等字段。
    ///
    /// # Errors
    /// Returns an error if the symbol is invalid, the HTTP request fails, or
    /// the response cannot be parsed.
    pub async fn minute_kline(&self, request: &MinuteHistRequest) -> Result<Vec<MinuteCandle>> {
        let secid = stock_secid(&request.symbol)?;
        let mut candles = if request.period == MinutePeriod::One {
            self.fetch_one_minute(&secid).await?
        } else {
            self.fetch_minute_kline(&secid, request.period, request.adjust)
                .await?
        };

        let start = request
            .start_time
            .as_deref()
            .map(normalize_range_start)
            .transpose()?;
        let end = request
            .end_time
            .as_deref()
            .map(normalize_range_end)
            .transpose()?;
        candles.retain(|candle| {
            start
                .as_deref()
                .map_or(true, |start| candle.time.as_str() >= start)
                && end
                    .as_deref()
                    .map_or(true, |end| candle.time.as_str() <= end)
        });

        if let Some(limit) = request.limit {
            if candles.len() > limit {
                candles.drain(..candles.len() - limit);
            }
        }
        Ok(candles)
    }

    /// 个股资金流向（按日）。
    ///
    /// # Errors
    /// Returns an error if the symbol is invalid, the HTTP request fails, or
    /// the response cannot be parsed.
    pub async fn individual_fund_flow(&self, symbol: &str) -> Result<Vec<FundFlowDay>> {
        let secid = stock_secid(symbol)?;
        let cache_buster = now_ts().to_string();
        let response: Value = self
            .client
            .get(FUND_FLOW_URL)
            .query(&[
                ("lmt", "0"),
                ("klt", "101"),
                ("secid", secid.as_str()),
                ("fields1", "f1,f2,f3,f7"),
                (
                    "fields2",
                    "f51,f52,f53,f54,f55,f56,f57,f58,f59,f60,f61,f62,f63,f64,f65",
                ),
                ("ut", "b2884a393a59ad64002292a3e90d46a5"),
                ("_", cache_buster.as_str()),
            ])
            .send()
            .await
            .context("个股资金流请求失败")?
            .json()
            .await
            .context("个股资金流响应不是合法 JSON")?;

        let klines = response["data"]["klines"]
            .as_array()
            .context("个股资金流缺少 data.klines")?;
        Ok(klines
            .iter()
            .filter_map(|line| line.as_str().and_then(parse_fund_flow_line))
            .collect())
    }

    /// 全市场个股主力资金流排行。
    ///
    /// # Errors
    /// `limit` 不在 1..=100 内、请求失败或响应无法解析时返回错误。
    pub async fn stock_fund_flow_ranking(
        &self,
        order: FundFlowOrder,
        limit: usize,
    ) -> Result<Vec<StockFundFlow>> {
        ensure_fund_flow_limit(limit)?;
        let rows = self
            .fund_flow_clist(
                FUND_FLOW_STOCK_FS,
                order.po(),
                limit,
                FUND_FLOW_STOCK_FIELDS,
                "个股资金流排行",
            )
            .await?;
        Ok(rows.iter().filter_map(parse_stock_fund_flow_row).collect())
    }

    /// 板块内个股资金流排行（`board` 支持板块名或 `BK` 代码）。
    ///
    /// # Errors
    /// `limit` 不在 1..=100 内、板块无法解析、请求失败或响应无法解析时返回错误。
    pub async fn board_constituent_fund_flow(
        &self,
        board: &str,
        order: FundFlowOrder,
        limit: usize,
    ) -> Result<Vec<StockFundFlow>> {
        ensure_fund_flow_limit(limit)?;
        let code = self.resolve_board_code(board).await?;
        let rows = self
            .fund_flow_clist(
                &format!("b:{code}"),
                order.po(),
                limit,
                FUND_FLOW_STOCK_FIELDS,
                "板块成分股资金流排行",
            )
            .await?;
        Ok(rows.iter().filter_map(parse_stock_fund_flow_row).collect())
    }

    /// 个股所属板块（行业/概念/地域/风格合并，按涨跌幅从高到低）。
    ///
    /// # Errors
    /// 股票代码无法识别、请求失败或响应无法解析时返回错误。
    pub async fn stock_boards(&self, symbol: &str) -> Result<Vec<StockBoard>> {
        let secid = stock_secid(symbol)?;
        let mut last_error = None;
        let mut response = Value::Null;
        for host in [
            "push2delay2.eastmoney.com",
            "push2test.eastmoney.com",
            "push2.eastmoney.com",
        ] {
            let url = STOCK_BOARDS_URL.replace("push2delay2.eastmoney.com", host);
            match self
                .client
                .get(&url)
                .query(&[
                    ("spt", "3"),
                    ("fltt", "2"),
                    ("invt", "2"),
                    ("ut", UT),
                    ("fields", STOCK_BOARD_FIELDS),
                    ("secid", secid.as_str()),
                    ("pn", "1"),
                    ("pz", "100"),
                    ("po", "1"),
                    ("fid", "f3"),
                ])
                .header("Referer", "https://quote.eastmoney.com/")
                .timeout(MARKET_LIST_TIMEOUT)
                .send()
                .await
            {
                Ok(resp) => match resp.json::<Value>().await {
                    Ok(value) if value["rc"].as_i64().unwrap_or_default() == 0 => {
                        response = value;
                        last_error = None;
                        break;
                    }
                    Ok(value) => {
                        last_error = Some(anyhow::anyhow!("所属板块响应异常: rc={}", value["rc"]));
                    }
                    Err(error) => last_error = Some(error.into()),
                },
                Err(error) => last_error = Some(error.into()),
            }
        }
        if let Some(error) = last_error {
            return Err(error).context("所属板块请求失败");
        }
        let mut boards: Vec<StockBoard> = collect_diff_rows(&response["data"])
            .iter()
            .filter_map(parse_stock_board_row)
            .collect();
        boards.sort_by(|left, right| {
            right
                .change_percent
                .unwrap_or(f64::NEG_INFINITY)
                .total_cmp(&left.change_percent.unwrap_or(f64::NEG_INFINITY))
                .then_with(|| left.code.cmp(&right.code))
        });
        Ok(boards)
    }

    /// 板块涨幅/跌幅排行（东财板块列表按 `f3` 排序）。
    ///
    /// # Errors
    /// `limit` 不在 1..=100 内、请求失败或响应无法解析时返回错误。
    pub async fn board_rankings(
        &self,
        kind: BoardRankingKind,
        order: StockRankingOrder,
        limit: usize,
    ) -> Result<Vec<BoardFundFlow>> {
        ensure_fund_flow_limit(limit)?;
        let rows = match self
            .clist_rows(
                kind.fs(),
                "f3",
                order.sort_order(),
                limit,
                BOARD_RANKING_FIELDS,
                // f62/f184/f128/f136 这些资金流/领涨股字段必须用资金流页面 token，
                // 用行情榜 UT 会被东财直接掐连接（表现为请求 0 响应）。
                FUND_FLOW_UT,
                "板块排行",
            )
            .await
        {
            Ok(rows) => rows,
            Err(rich_error) => {
                // f62 通道被限流/掐连接时，退回到不带资金流与领涨股的纯板块字段；
                // 涨跌幅榜本身仍然可用，避免整块面板进退避。
                self.clist_rows(
                    kind.fs(),
                    "f3",
                    order.sort_order(),
                    limit,
                    BOARD_RANKING_SAFE_FIELDS,
                    UT,
                    "板块排行",
                )
                .await
                .map_err(|safe_error| {
                    anyhow::anyhow!("{rich_error}; 简化字段回退也失败: {safe_error}")
                })?
            }
        };
        let mut items: Vec<BoardFundFlow> = rows
            .iter()
            .filter(|row| {
                row["f12"]
                    .as_str()
                    .is_some_and(|code| code.starts_with("BK"))
            })
            .filter_map(parse_board_fund_flow_row)
            .collect();
        items.truncate(limit);
        Ok(items)
    }

    /// 板块成分股（按涨跌幅从高到低）。
    ///
    /// # Errors
    /// `limit` 不在 1..=500 内、板块代码非法、请求失败或响应无法解析时返回错误。
    pub async fn board_constituents(
        &self,
        board: &str,
        limit: usize,
    ) -> Result<Vec<BoardConstituent>> {
        if !(1..=500).contains(&limit) {
            bail!("板块成分股数量必须在 1 到 500 之间");
        }
        let code = normalize_board_code(board)?;
        let rows = self
            .clist_rows(
                &format!("b:{code}"),
                "f3",
                "1",
                limit,
                BOARD_CONSTITUENT_FIELDS,
                UT,
                "板块成分股",
            )
            .await?;
        Ok(rows
            .iter()
            .filter_map(parse_board_constituent_row)
            .collect())
    }

    /// 板块资金流排行。
    ///
    /// # Errors
    /// `limit` 不在 1..=100 内、请求失败或响应无法解析时返回错误。
    pub async fn board_fund_flow_ranking(
        &self,
        kind: FundFlowBoardKind,
        order: FundFlowOrder,
        limit: usize,
    ) -> Result<Vec<BoardFundFlow>> {
        ensure_fund_flow_limit(limit)?;
        let rows = self
            .fund_flow_clist(
                kind.fs(),
                order.po(),
                limit,
                FUND_FLOW_BOARD_FIELDS,
                "板块资金流排行",
            )
            .await?;
        let mut items: Vec<BoardFundFlow> =
            rows.iter().filter_map(parse_board_fund_flow_row).collect();
        items.truncate(limit);
        Ok(items)
    }

    /// 板块资金流日线（`board` 支持板块名或 `BK` 代码）。
    ///
    /// 分时资金流接口（`fflow/kline`，`klt=1`）近段时间对未登录请求返回空 `klines`，
    /// 这里改用日线口径（`klt=101`），和个股 `individual_fund_flow` 同一套字段。
    ///
    /// # Errors
    /// 板块无法解析、请求失败或响应无法解析时返回错误。
    pub async fn board_fund_flow_history(&self, board: &str) -> Result<Vec<FundFlowDay>> {
        let code = self.resolve_board_code(board).await?;
        self.fund_flow_daykline(&format!("90.{code}")).await
    }

    async fn fund_flow_daykline(&self, secid: &str) -> Result<Vec<FundFlowDay>> {
        let cache_buster = now_ts().to_string();
        let response: Value = self
            .client
            .get(FUND_FLOW_URL)
            .query(&[
                ("lmt", "0"),
                ("klt", "101"),
                ("secid", secid),
                ("fields1", "f1,f2,f3,f7"),
                (
                    "fields2",
                    "f51,f52,f53,f54,f55,f56,f57,f58,f59,f60,f61,f62,f63,f64,f65",
                ),
                ("ut", "b2884a393a59ad64002292a3e90d46a5"),
                ("_", cache_buster.as_str()),
            ])
            .send()
            .await
            .context("板块资金流请求失败")?
            .json()
            .await
            .context("板块资金流响应不是合法 JSON")?;
        let klines = response["data"]["klines"]
            .as_array()
            .context("板块资金流缺少 data.klines")?;
        Ok(klines
            .iter()
            .filter_map(|line| line.as_str().and_then(parse_fund_flow_line))
            .collect())
    }

    /// 东财 clist 通用拉取。
    ///
    /// 同一条连接被上游掐掉（`peer closed connection`）在这家很常见，
    /// 榜单类请求又很小，重试一次比把错误抛给面板划算。
    async fn fund_flow_clist(
        &self,
        fs: &str,
        po: &str,
        size: usize,
        fields: &str,
        what: &str,
    ) -> Result<Vec<Value>> {
        self.clist_rows(fs, "f62", po, size, fields, FUND_FLOW_UT, what)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn clist_rows(
        &self,
        fs: &str,
        fid: &str,
        po: &str,
        size: usize,
        fields: &str,
        ut: &str,
        what: &str,
    ) -> Result<Vec<Value>> {
        let mut last_error = None;
        for url in [MARKET_LIST_URL, MARKET_LIST_URL_DELAY] {
            match self
                .clist_rows_once(url, fs, fid, po, size, fields, ut, what)
                .await
            {
                Ok(rows) => return Ok(rows),
                Err(error) => {
                    last_error = Some(error);
                    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow::anyhow!("{what}请求失败")))
    }

    #[allow(clippy::too_many_arguments)]
    async fn clist_rows_once(
        &self,
        url: &str,
        fs: &str,
        fid: &str,
        po: &str,
        size: usize,
        fields: &str,
        ut: &str,
        what: &str,
    ) -> Result<Vec<Value>> {
        let response = self
            .client
            .get(url)
            .query(&[
                ("pn", "1".to_string()),
                ("pz", size.to_string()),
                ("po", po.to_string()),
                ("np", "1".to_string()),
                // 资金流字段（f62/f184）要用东财资金流页面的 token；
                // 用行情榜的 UT 会被上游直接掐连接。
                ("ut", ut.to_string()),
                ("fltt", "2".to_string()),
                ("invt", "2".to_string()),
                ("fid", fid.to_string()),
                ("fs", fs.to_string()),
                ("fields", fields.to_string()),
            ])
            .header(
                "Referer",
                "https://quote.eastmoney.com/center/gridlist.html",
            )
            .timeout(MARKET_LIST_TIMEOUT)
            .send()
            .await
            .with_context(|| format!("{what}请求失败"))?
            .text()
            .await
            .with_context(|| format!("{what}响应读取失败"))?;
        let response: Value =
            serde_json::from_str(&response).with_context(|| format!("{what}响应不是合法 JSON"))?;
        Ok(collect_diff_rows(&response["data"]))
    }

    /// 概念板块历史 K 线。
    ///
    /// `board` 可以是板块名称（如 `绿色电力`）或 `BK` 代码。
    ///
    /// # Errors
    /// Returns an error if the board cannot be resolved, the date is invalid,
    /// the HTTP request fails, or the response cannot be parsed.
    pub async fn concept_kline(&self, request: &BoardKlineRequest) -> Result<Vec<BoardKline>> {
        self.board_kline(request).await
    }

    /// 行业板块历史 K 线。
    ///
    /// `board` 可以是板块名称（如 `小金属`）或 `BK` 代码。
    ///
    /// # Errors
    /// Returns an error if the board cannot be resolved, the date is invalid,
    /// the HTTP request fails, or the response cannot be parsed.
    pub async fn industry_kline(&self, request: &BoardKlineRequest) -> Result<Vec<BoardKline>> {
        self.board_kline(request).await
    }

    async fn fetch_one_minute(&self, secid: &str) -> Result<Vec<MinuteCandle>> {
        let response: Value = self
            .client
            .get(TREND_URL)
            .query(&[
                ("fields1", "f1,f2,f3,f4,f5,f6,f7,f8,f9,f10,f11,f12,f13"),
                ("fields2", "f51,f52,f53,f54,f55,f56,f57,f58"),
                ("ut", UT),
                ("ndays", "5"),
                ("iscr", "0"),
                ("secid", secid),
            ])
            .send()
            .await
            .context("分钟行情请求失败")?
            .json()
            .await
            .context("分钟行情响应不是合法 JSON")?;

        let trends = response["data"]["trends"]
            .as_array()
            .context("分钟行情缺少 data.trends")?;
        Ok(trends
            .iter()
            .filter_map(|line| line.as_str().and_then(parse_one_minute_line))
            .collect())
    }

    async fn fetch_minute_kline(
        &self,
        secid: &str,
        period: MinutePeriod,
        adjust: Adjust,
    ) -> Result<Vec<MinuteCandle>> {
        let response: Value = self
            .client
            .get(KLINE_URL)
            .query(&[
                ("fields1", "f1,f2,f3,f4,f5,f6"),
                ("fields2", "f51,f52,f53,f54,f55,f56,f57,f58,f59,f60,f61"),
                ("ut", UT),
                ("klt", period.as_klt()),
                ("fqt", adjust.as_code()),
                ("secid", secid),
                ("beg", "0"),
                ("end", "20500000"),
            ])
            .send()
            .await
            .context("分钟 K 线请求失败")?
            .json()
            .await
            .context("分钟 K 线响应不是合法 JSON")?;

        let klines = response["data"]["klines"]
            .as_array()
            .context("分钟 K 线缺少 data.klines")?;
        Ok(klines
            .iter()
            .filter_map(|line| line.as_str().and_then(parse_minute_kline_line))
            .collect())
    }

    async fn board_kline(&self, request: &BoardKlineRequest) -> Result<Vec<BoardKline>> {
        let board_code = self.resolve_board_code(&request.board).await?;
        let secid = format!("90.{board_code}");
        let start = compact_date(&request.start_date)?;
        let end = compact_date(&request.end_date)?;
        let response: Value = self
            .client
            .get(KLINE_URL)
            .query(&[
                ("secid", secid.as_str()),
                ("fields1", "f1,f2,f3,f4,f5,f6"),
                ("fields2", "f51,f52,f53,f54,f55,f56,f57,f58,f59,f60,f61"),
                ("klt", request.period.as_klt()),
                ("fqt", request.adjust.as_code()),
                ("beg", start.as_str()),
                ("end", end.as_str()),
                ("smplmt", "10000"),
                ("lmt", "1000000"),
            ])
            .send()
            .await
            .context("板块 K 线请求失败")?
            .json()
            .await
            .context("板块 K 线响应不是合法 JSON")?;

        let klines = response["data"]["klines"]
            .as_array()
            .context("板块 K 线缺少 data.klines")?;
        let mut candles: Vec<BoardKline> = klines
            .iter()
            .filter_map(|line| line.as_str().and_then(parse_board_kline_line))
            .collect();
        if let Some(limit) = request.limit {
            if candles.len() > limit {
                candles.drain(..candles.len() - limit);
            }
        }
        Ok(candles)
    }

    async fn resolve_board_code(&self, board: &str) -> Result<String> {
        let board = board.trim();
        if board.is_empty() {
            bail!("板块名称或代码不能为空");
        }
        let upper = board.to_ascii_uppercase();
        if let Some(rest) = upper.strip_prefix("BK") {
            if !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()) {
                return Ok(upper);
            }
        }

        let response: Value = self
            .client
            .get(BOARD_SEARCH_URL)
            .query(&[
                ("input", board),
                ("type", "14"),
                ("token", SEARCH_TOKEN),
                ("count", "20"),
            ])
            .send()
            .await
            .context("板块搜索请求失败")?
            .json()
            .await
            .context("板块搜索响应不是合法 JSON")?;
        let rows = response["QuotationCodeTable"]["Data"]
            .as_array()
            .context("板块搜索缺少 QuotationCodeTable.Data")?;

        for row in rows {
            let Some(code) = row["Code"].as_str() else {
                continue;
            };
            let Some(name) = row["Name"].as_str() else {
                continue;
            };
            if row["Classify"].as_str().is_some_and(|value| value == "BK")
                && code.to_ascii_uppercase().starts_with("BK")
                && name == board
            {
                return Ok(code.to_ascii_uppercase());
            }
        }
        bail!("未找到板块: {board}（可改用 BK 代码）")
    }
}

// ─── Parsing helpers ─────────────────────────────────────────────────────────

fn parse_limit_up_row(row: &Value) -> Option<LimitUpStock> {
    Some(LimitUpStock {
        code: row["c"].as_str()?.to_string(),
        name: row["n"].as_str()?.to_string(),
        price: json_f64(row, "p").map(|value| value / 1000.0),
        change_percent: json_f64(row, "zdp"),
        amount: json_f64(row, "amount"),
        float_market_cap: json_f64(row, "ltsz"),
        total_market_cap: json_f64(row, "tshare"),
        turnover_rate: json_f64(row, "hs"),
        consecutive_boards: json_u32(row, "lbc"),
        first_seal_time: format_seal_time(json_u64(row, "fbt")),
        last_seal_time: format_seal_time(json_u64(row, "lbt")),
        seal_funds: json_f64(row, "fund"),
        broken_times: json_u32(row, "zbc"),
        industry: row["hybk"].as_str().map(std::string::ToString::to_string),
        limit_up_stats: parse_limit_up_stats(&row["zttj"]),
    })
}

fn parse_market_stock_row(row: &Value) -> Option<MarketStock> {
    let code = row["f12"].as_str()?.to_string();
    let change_percent = json_f64(row, "f3")?;
    Some(MarketStock {
        symbol: market_symbol_from_row(row)?,
        code,
        name: row["f14"].as_str()?.to_string(),
        price: json_f64(row, "f2"),
        change_percent: Some(change_percent),
        turnover_rate: json_f64(row, "f8"),
        total_market_cap: json_f64(row, "f20"),
        float_market_cap: json_f64(row, "f21"),
    })
}

fn market_symbol_from_row(row: &Value) -> Option<String> {
    let code = row["f12"].as_str()?;
    let market = row["f13"].as_u64();
    market_suffix(code, market).map(|suffix| format!("{code}.{suffix}"))
}

fn is_st_name(name: &str) -> bool {
    name.to_ascii_uppercase().contains("ST")
}

fn market_suffix(code: &str, market: Option<u64>) -> Option<&'static str> {
    match market {
        Some(1) => Some("SS"),
        Some(0)
            if code.starts_with("83")
                || code.starts_with("43")
                || code.starts_with("87")
                || code.starts_with("88")
                || code.starts_with("920") =>
        {
            Some("BJ")
        }
        Some(0) => Some("SZ"),
        _ => None,
    }
}

fn parse_broken_board_row(row: &Value) -> Option<BrokenBoardStock> {
    Some(BrokenBoardStock {
        code: row["c"].as_str()?.to_string(),
        name: row["n"].as_str()?.to_string(),
        price: json_f64(row, "p").map(|value| value / 1000.0),
        limit_up_price: json_f64(row, "ztp").map(|value| value / 1000.0),
        change_percent: json_f64(row, "zdp"),
        amount: json_f64(row, "amount"),
        float_market_cap: json_f64(row, "ltsz"),
        total_market_cap: json_f64(row, "tshare"),
        turnover_rate: json_f64(row, "hs"),
        first_seal_time: format_seal_time(json_u64(row, "fbt")),
        broken_times: json_u32(row, "zbc"),
        amplitude: json_f64(row, "zf"),
        speed: json_f64(row, "zs"),
        industry: row["hybk"].as_str().map(std::string::ToString::to_string),
        limit_up_stats: parse_limit_up_stats(&row["zttj"]),
    })
}

fn parse_limit_down_row(row: &Value) -> Option<LimitDownStock> {
    Some(LimitDownStock {
        code: row["c"].as_str()?.to_string(),
        name: row["n"].as_str()?.to_string(),
        price: json_f64(row, "p").map(|value| value / 1000.0),
        change_percent: json_f64(row, "zdp"),
        amount: json_f64(row, "amount"),
        float_market_cap: json_f64(row, "ltsz"),
        total_market_cap: json_f64(row, "tshare"),
        pe: json_f64(row, "pe"),
        turnover_rate: json_f64(row, "hs"),
        seal_funds: json_f64(row, "fund"),
        last_seal_time: format_seal_time(json_u64(row, "lbt")),
        board_amount: json_f64(row, "fba"),
        consecutive_limit_down: json_u32(row, "days"),
        open_times: json_u32(row, "oc"),
        industry: row["hybk"].as_str().map(std::string::ToString::to_string),
    })
}

fn parse_yesterday_limit_up_row(row: &Value) -> Option<YesterdayLimitUpStock> {
    Some(YesterdayLimitUpStock {
        code: row["c"].as_str()?.to_string(),
        name: row["n"].as_str()?.to_string(),
        price: json_f64(row, "p").map(|value| value / 1000.0),
        limit_up_price: json_f64(row, "ztp").map(|value| value / 1000.0),
        change_percent: json_f64(row, "zdp"),
        amount: json_f64(row, "amount"),
        float_market_cap: json_f64(row, "ltsz"),
        total_market_cap: json_f64(row, "tshare"),
        turnover_rate: json_f64(row, "hs"),
        amplitude: json_f64(row, "zf"),
        speed: json_f64(row, "zs"),
        yesterday_first_seal_time: format_seal_time(json_u64(row, "yfbt")),
        yesterday_consecutive_boards: json_u32(row, "ylbc"),
        industry: row["hybk"].as_str().map(std::string::ToString::to_string),
        limit_up_stats: parse_limit_up_stats(&row["zttj"]),
    })
}

fn parse_strong_stock_row(row: &Value) -> Option<StrongStock> {
    Some(StrongStock {
        code: row["c"].as_str()?.to_string(),
        name: row["n"].as_str()?.to_string(),
        price: json_f64(row, "p").map(|value| value / 1000.0),
        limit_up_price: json_f64(row, "ztp").map(|value| value / 1000.0),
        change_percent: json_f64(row, "zdp"),
        amount: json_f64(row, "amount"),
        float_market_cap: json_f64(row, "ltsz"),
        total_market_cap: json_f64(row, "tshare"),
        turnover_rate: json_f64(row, "hs"),
        volume_ratio: json_f64(row, "lb"),
        speed: json_f64(row, "zs"),
        is_new_high: json_u32(row, "nh").map(|value| value == 1),
        selection_reason: json_u32(row, "cc"),
        industry: row["hybk"].as_str().map(std::string::ToString::to_string),
        limit_up_stats: parse_limit_up_stats(&row["zttj"]),
    })
}

/// 按异动类型编码查名称与方向。
#[must_use]
pub fn stock_change_type(code: &str) -> Option<(&'static str, i32)> {
    STOCK_CHANGE_TYPES
        .iter()
        .find(|(type_code, _, _)| *type_code == code)
        .map(|(_, name, direction)| (*name, *direction))
}

/// 按异动类型数字编码查名称与方向。
#[must_use]
pub fn stock_change_type_by_code(code: i32) -> Option<(&'static str, i32)> {
    STOCK_CHANGE_TYPES
        .iter()
        .find(|(type_code, _, _)| type_code.parse::<i32>().ok() == Some(code))
        .map(|(_, name, direction)| (*name, *direction))
}

fn parse_stock_quote_row(row: &Value) -> Option<StockQuote> {
    let code = row["f12"].as_str()?.trim().to_string();
    let name = row["f14"].as_str()?.trim().to_string();
    if code.is_empty() || name.is_empty() {
        return None;
    }
    Some(StockQuote {
        symbol: market_symbol_from_row(row)?,
        code,
        name,
        price: json_f64(row, "f2"),
        change_percent: json_f64(row, "f3"),
        volume: json_f64(row, "f5"),
        amount: json_f64(row, "f6"),
        turnover_rate: json_f64(row, "f8"),
        pe: json_f64(row, "f9"),
        volume_ratio: json_f64(row, "f10"),
        total_market_cap: json_f64(row, "f20"),
        float_market_cap: json_f64(row, "f21"),
        pb: json_f64(row, "f23"),
        listing_date: json_u64(row, "f26")
            .filter(|value| *value >= 19_000_101)
            .map(|value| value.to_string()),
    })
}

fn parse_stock_change_row(
    row: &Value,
    query_code: i32,
    query_name: &str,
    query_direction: i32,
) -> Option<StockChangeEvent> {
    let code = row["c"].as_str()?.trim().to_string();
    let name = row["n"].as_str()?.trim().to_string();
    if code.is_empty() || name.is_empty() {
        return None;
    }
    let event_type_code = row["t"]
        .as_i64()
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or(query_code);
    let (event_type, direction) =
        stock_change_type_by_code(event_type_code).unwrap_or((query_name, query_direction));
    Some(StockChangeEvent {
        time: format_seal_time(json_u64(row, "tm")).unwrap_or_default(),
        symbol: to_yahoo_symbol(&code).unwrap_or_else(|_| code.clone()),
        code,
        name,
        event_type_code,
        event_type: event_type.to_string(),
        direction,
        info: row["i"].as_str().unwrap_or_default().trim().to_string(),
    })
}

fn parse_board_change_row(row: &Value) -> Option<BoardChangeSummary> {
    let code = row["c"].as_str()?.trim().to_string();
    let name = row["n"].as_str()?.trim().to_string();
    if code.is_empty() || name.is_empty() {
        return None;
    }
    let top_direction = match row["ms"]["m"].as_i64() {
        Some(0) => Some("大笔买入".to_string()),
        Some(1) => Some("大笔卖出".to_string()),
        _ => None,
    };
    let event_types = row["ydl"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let event_type_code = item["t"]
                        .as_i64()
                        .and_then(|value| i32::try_from(value).ok())?;
                    let count = json_u32(item, "ct").unwrap_or_default();
                    let event_type = stock_change_type_by_code(event_type_code)
                        .map(|(name, _)| name.to_string())
                        .unwrap_or_else(|| event_type_code.to_string());
                    Some(BoardEventTypeCount {
                        event_type_code,
                        event_type,
                        count,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    Some(BoardChangeSummary {
        code,
        name,
        change_percent: json_f64(row, "u"),
        main_net_inflow: json_f64(row, "zjl"),
        total_changes: json_u32(row, "ct").unwrap_or_default(),
        top_stock_code: row["ms"]["c"].as_str().map(str::to_string),
        top_stock_name: row["ms"]["n"].as_str().map(str::to_string),
        top_direction,
        event_types,
    })
}

fn parse_limit_up_stats(value: &Value) -> Option<LimitUpStats> {
    Some(LimitUpStats {
        days: u32::try_from(value["days"].as_u64()?).ok()?,
        count: u32::try_from(value["ct"].as_u64()?).ok()?,
    })
}

fn parse_one_minute_line(line: &str) -> Option<MinuteCandle> {
    let parts: Vec<&str> = line.split(',').collect();
    if parts.len() < 8 {
        return None;
    }
    Some(MinuteCandle {
        time: normalize_minute_time(parts[0]),
        open: parse_number(parts[1]),
        close: parse_number(parts[2]),
        high: parse_number(parts[3]),
        low: parse_number(parts[4]),
        volume: parse_number(parts[5]),
        amount: parse_number(parts[6]),
        avg_price: parse_number(parts[7]),
        change_percent: None,
        change_amount: None,
        amplitude: None,
        turnover_rate: None,
    })
}

fn parse_minute_kline_line(line: &str) -> Option<MinuteCandle> {
    let parts: Vec<&str> = line.split(',').collect();
    if parts.len() < 11 {
        return None;
    }
    Some(MinuteCandle {
        time: normalize_minute_time(parts[0]),
        open: parse_number(parts[1]),
        close: parse_number(parts[2]),
        high: parse_number(parts[3]),
        low: parse_number(parts[4]),
        volume: parse_number(parts[5]),
        amount: parse_number(parts[6]),
        avg_price: None,
        change_percent: parse_number(parts[8]),
        change_amount: parse_number(parts[9]),
        amplitude: parse_number(parts[7]),
        turnover_rate: parse_number(parts[10]),
    })
}

fn parse_fund_flow_line(line: &str) -> Option<FundFlowDay> {
    let parts: Vec<&str> = line.split(',').collect();
    if parts.len() < 13 {
        return None;
    }
    Some(FundFlowDay {
        date: parts[0].to_string(),
        main_net: parse_number(parts[1]),
        small_net: parse_number(parts[2]),
        medium_net: parse_number(parts[3]),
        large_net: parse_number(parts[4]),
        super_large_net: parse_number(parts[5]),
        main_net_ratio: parse_number(parts[6]),
        small_ratio: parse_number(parts[7]),
        medium_ratio: parse_number(parts[8]),
        large_ratio: parse_number(parts[9]),
        super_large_ratio: parse_number(parts[10]),
        close: parse_number(parts[11]),
        change_percent: parse_number(parts[12]),
    })
}

fn parse_stock_fund_flow_row(row: &Value) -> Option<StockFundFlow> {
    Some(StockFundFlow {
        symbol: market_symbol_from_row(row)?,
        code: row["f12"].as_str()?.to_string(),
        name: row["f14"].as_str()?.to_string(),
        price: json_f64(row, "f2"),
        change_percent: json_f64(row, "f3"),
        main_net: json_f64(row, "f62"),
        main_net_ratio: json_f64(row, "f184"),
        super_large_net: json_f64(row, "f66"),
        large_net: json_f64(row, "f72"),
        medium_net: json_f64(row, "f78"),
        small_net: json_f64(row, "f84"),
    })
}

/// 东财 `diff` 可能返回数组，也可能返回 `{"0": {...}, "1": {...}}` 的对象；
/// 两种形态都按数字下标还原成行数组。
fn collect_diff_rows(data: &Value) -> Vec<Value> {
    let diff = &data["diff"];
    if let Some(rows) = diff.as_array() {
        return rows.clone();
    }
    let Some(map) = diff.as_object() else {
        return Vec::new();
    };
    let mut entries: Vec<(&String, &Value)> = map.iter().collect();
    entries.sort_by_key(|(key, _)| key.parse::<u64>().unwrap_or(u64::MAX));
    entries.into_iter().map(|(_, row)| row.clone()).collect()
}

fn parse_stock_board_row(row: &Value) -> Option<StockBoard> {
    let code = row["f12"].as_str()?.trim();
    let name = row["f14"].as_str()?.trim();
    if code.is_empty() || name.is_empty() {
        return None;
    }
    Some(StockBoard {
        code: code.to_string(),
        name: name.to_string(),
        change_percent: json_f64(row, "f3"),
        rise_count: json_u32(row, "f104").unwrap_or_default(),
        fall_count: json_u32(row, "f105").unwrap_or_default(),
        stay_count: json_u32(row, "f106").unwrap_or_default(),
        leading_stock: row["f128"]
            .as_str()
            .map(str::to_string)
            .filter(|value| !value.is_empty() && value != "-"),
        leading_stock_pct: json_f64(row, "f136"),
    })
}

fn parse_board_constituent_row(row: &Value) -> Option<BoardConstituent> {
    let code = row["f12"].as_str()?.trim();
    let name = row["f14"].as_str()?.trim();
    if code.is_empty() || name.is_empty() {
        return None;
    }
    Some(BoardConstituent {
        symbol: market_symbol_from_row(row)?,
        code: code.to_string(),
        name: name.to_string(),
        price: json_f64(row, "f2"),
        change_percent: json_f64(row, "f3"),
        change_amount: json_f64(row, "f4"),
        turnover_rate: json_f64(row, "f8"),
        pe_rate: json_f64(row, "f9"),
        volume_ratio: json_f64(row, "f10"),
        total_market_cap: json_f64(row, "f20"),
        float_market_cap: json_f64(row, "f21"),
    })
}

fn normalize_board_code(board: &str) -> Result<String> {
    let upper = board.trim().to_ascii_uppercase();
    let Some(digits) = upper.strip_prefix("BK") else {
        bail!("板块代码必须形如 BK0475: {board}");
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        bail!("板块代码必须形如 BK0475: {board}");
    }
    Ok(upper)
}

fn parse_board_fund_flow_row(row: &Value) -> Option<BoardFundFlow> {
    Some(BoardFundFlow {
        code: row["f12"].as_str()?.to_string(),
        name: row["f14"].as_str()?.to_string(),
        change_percent: json_f64(row, "f3"),
        main_net: json_f64(row, "f62"),
        main_net_ratio: json_f64(row, "f184"),
        rise_count: json_u32(row, "f104").unwrap_or_default(),
        fall_count: json_u32(row, "f105").unwrap_or_default(),
        stay_count: json_u32(row, "f106").unwrap_or_default(),
        leading_stock: row["f128"]
            .as_str()
            .map(str::to_string)
            .filter(|name| !name.is_empty() && name != "-"),
        leading_stock_pct: json_f64(row, "f136"),
        leading_stock_symbol: row["f140"]
            .as_str()
            .filter(|code| !code.is_empty() && *code != "-")
            .and_then(|code| {
                market_suffix(code, row["f141"].as_u64()).map(|suffix| format!("{code}.{suffix}"))
            }),
    })
}

fn ensure_fund_flow_limit(limit: usize) -> Result<()> {
    if !(1..=FUND_FLOW_LIST_MAX).contains(&limit) {
        bail!("资金流榜单数量必须在 1 到 {FUND_FLOW_LIST_MAX} 之间");
    }
    Ok(())
}
fn parse_board_kline_line(line: &str) -> Option<BoardKline> {
    let parts: Vec<&str> = line.split(',').collect();
    if parts.len() < 11 {
        return None;
    }
    Some(BoardKline {
        date: parts[0].to_string(),
        open: parse_number(parts[1]),
        close: parse_number(parts[2]),
        high: parse_number(parts[3]),
        low: parse_number(parts[4]),
        volume: parse_number(parts[5]),
        amount: parse_number(parts[6]),
        amplitude: parse_number(parts[7]),
        change_percent: parse_number(parts[8]),
        change_amount: parse_number(parts[9]),
        turnover_rate: parse_number(parts[10]),
    })
}

fn parse_number(value: &str) -> Option<f64> {
    value.trim().parse().ok()
}

fn json_f64(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(|value| {
        value
            .as_f64()
            .or_else(|| value.as_str().and_then(parse_number))
    })
}

fn json_u64(value: &Value, key: &str) -> Option<u64> {
    value
        .get(key)
        .and_then(|value| value.as_u64().or_else(|| value.as_str()?.parse().ok()))
}

fn json_u32(value: &Value, key: &str) -> Option<u32> {
    u32::try_from(json_u64(value, key)?).ok()
}

fn format_seal_time(value: Option<u64>) -> Option<String> {
    let value = value?;
    if value == 0 || value > 235_959 {
        return None;
    }
    let text = format!("{value:06}");
    Some(format!("{}:{}:{}", &text[0..2], &text[2..4], &text[4..6]))
}

fn stock_secid(symbol: &str) -> Result<String> {
    let normalized = to_yahoo_symbol(symbol)?;
    let (code, suffix) = normalized
        .split_once('.')
        .with_context(|| format!("无法识别股票代码: {symbol}"))?;
    let market = match suffix {
        "SS" => "1",
        "SZ" | "BJ" => "0",
        other => bail!("不支持的股票市场后缀: {other}"),
    };
    Ok(format!("{market}.{code}"))
}

fn normalize_minute_time(value: &str) -> String {
    let value = value.trim();
    if value.len() == 16 {
        format!("{value}:00")
    } else {
        value.to_string()
    }
}

fn normalize_range_start(value: &str) -> Result<String> {
    normalize_range(value, false)
}

fn normalize_range_end(value: &str) -> Result<String> {
    normalize_range(value, true)
}

fn normalize_range(value: &str, end: bool) -> Result<String> {
    let value = value.trim();
    if value.len() == 10 {
        return Ok(format!(
            "{value} {}",
            if end { "23:59:59" } else { "00:00:00" }
        ));
    }
    if value.len() == 16 {
        return Ok(format!("{value}:{}", if end { "59" } else { "00" }));
    }
    if value.len() == 19 {
        NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S")
            .with_context(|| format!("非法时间: {value}"))?;
        return Ok(value.to_string());
    }
    bail!("时间格式应为 YYYY-MM-DD、YYYY-MM-DD HH:MM 或 YYYY-MM-DD HH:MM:SS: {value}")
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod market_tests {
    use super::*;

    #[test]
    fn parses_limit_up_pool_row() {
        let row = serde_json::json!({
            "c": "002313",
            "n": "日海智能",
            "p": 9680,
            "zdp": 10.0,
            "amount": 64_604_320,
            "ltsz": 3_623_991_624.0,
            "tshare": 3_624_192_000.0,
            "hs": 1.7826,
            "lbc": 2,
            "fbt": 92500,
            "lbt": 92500,
            "fund": 95_359_616,
            "zbc": 0,
            "hybk": "通信设备",
            "zttj": { "days": 2, "ct": 2 }
        });
        let row = parse_limit_up_row(&row).unwrap_or_else(|| panic!("row should parse"));
        assert_eq!(row.code, "002313");
        assert_eq!(row.price, Some(9.68));
        assert_eq!(row.consecutive_boards, Some(2));
        assert_eq!(row.first_seal_time.as_deref(), Some("09:25:00"));
        assert_eq!(row.seal_funds, Some(95_359_616.0));
        assert_eq!(row.industry.as_deref(), Some("通信设备"));
        assert_eq!(row.limit_up_stats, Some(LimitUpStats { days: 2, count: 2 }));
    }

    #[test]
    fn parses_broken_board_row() {
        let row = serde_json::json!({
            "c": "000032",
            "n": "深桑达Ａ",
            "p": 13200,
            "ztp": 13950,
            "zdp": 4.1009,
            "amount": 1_709_858_160,
            "ltsz": 16_040_366_905.2,
            "tshare": 16_040_366_918.4,
            "hs": 10.4745,
            "fbt": 92500,
            "zbc": 1,
            "zf": 7.4921,
            "zs": 0.0,
            "hybk": "专业工程",
            "zttj": { "days": 0, "ct": 0 }
        });
        let row = parse_broken_board_row(&row).unwrap_or_else(|| panic!("row should parse"));
        assert_eq!(row.code, "000032");
        assert_eq!(row.limit_up_price, Some(13.95));
        assert_eq!(row.first_seal_time.as_deref(), Some("09:25:00"));
        assert_eq!(row.broken_times, Some(1));
        assert_eq!(row.industry.as_deref(), Some("专业工程"));
    }

    #[test]
    fn parses_limit_down_yesterday_and_strong_pool_rows() {
        let down = parse_limit_down_row(&serde_json::json!({
            "c": "600567",
            "n": "山鹰国际",
            "p": 710,
            "zdp": -10.12,
            "amount": 347_630_624,
            "ltsz": 4_405_875_255.26,
            "tshare": 4_405_875_304.96,
            "pe": -2.89,
            "hs": 7.79,
            "fund": 30_364_381,
            "lbt": 103724,
            "fba": 2_297_072_940_u64,
            "days": 2,
            "oc": 7,
            "hybk": "造纸"
        }))
        .unwrap_or_else(|| panic!("limit-down row should parse"));
        assert_eq!(down.price, Some(0.71));
        assert_eq!(down.consecutive_limit_down, Some(2));
        assert_eq!(down.last_seal_time.as_deref(), Some("10:37:24"));
        assert_eq!(down.open_times, Some(7));

        let yesterday = parse_yesterday_limit_up_row(&serde_json::json!({
            "c": "000525",
            "n": "红太阳",
            "p": 5880,
            "ztp": 6060,
            "zdp": 6.71,
            "amount": 1_006_211_856,
            "ltsz": 6_537_148_829.4,
            "tshare": 7_661_279_203.2,
            "hs": 16.57,
            "zf": 13.25,
            "zs": 0.51,
            "yfbt": 140936,
            "ylbc": 3,
            "hybk": "农化制品",
            "zttj": { "days": 2, "ct": 1 }
        }))
        .unwrap_or_else(|| panic!("yesterday limit-up row should parse"));
        assert_eq!(
            yesterday.yesterday_first_seal_time.as_deref(),
            Some("14:09:36")
        );
        assert_eq!(yesterday.yesterday_consecutive_boards, Some(3));

        let strong = parse_strong_stock_row(&serde_json::json!({
            "c": "300320",
            "n": "海达股份",
            "p": 9870,
            "ztp": 10180,
            "zdp": 16.39,
            "amount": 460_107_248,
            "ltsz": 4_802_136_189.27,
            "tshare": 5_934_181_475.04,
            "hs": 10.05,
            "nh": 1,
            "cc": 3,
            "lb": 16.47,
            "zs": 0.0,
            "hybk": "橡胶",
            "zttj": { "days": 0, "ct": 0 }
        }))
        .unwrap_or_else(|| panic!("strong-stock row should parse"));
        assert_eq!(strong.is_new_high, Some(true));
        assert_eq!(strong.selection_reason, Some(3));
        assert_eq!(strong.volume_ratio, Some(16.47));
        assert_eq!(strong.industry.as_deref(), Some("橡胶"));
    }

    #[test]
    fn parses_quote_snapshot_and_change_rows() {
        let quote = parse_stock_quote_row(&serde_json::json!({
            "f2": 1517.24,
            "f3": 1.09,
            "f5": 16446,
            "f6": 2479974906.0,
            "f8": 0.13,
            "f9": 22.07,
            "f10": 1.08,
            "f12": "600519",
            "f13": 1,
            "f14": "贵州茅台",
            "f20": 1896673808301_u64,
            "f21": 1896673808301_u64,
            "f23": 7.93,
            "f26": 20010827
        }))
        .unwrap_or_else(|| panic!("quote row should parse"));
        assert_eq!(quote.symbol, "600519.SS");
        assert_eq!(quote.listing_date.as_deref(), Some("20010827"));
        assert_eq!(quote.pb, Some(7.93));

        let stock_change = parse_stock_change_row(
            &serde_json::json!({
                "tm": 104427,
                "c": "603069",
                "m": 1,
                "n": "海汽集团",
                "t": 4,
                "i": "13.37,2317600"
            }),
            4,
            "封涨停板",
            1,
        )
        .unwrap_or_else(|| panic!("stock change row should parse"));
        assert_eq!(stock_change.symbol, "603069.SS");
        assert_eq!(stock_change.time, "10:44:27");
        assert_eq!(stock_change.event_type, "封涨停板");
        assert_eq!(stock_change.direction, 1);

        let board_change = parse_board_change_row(&serde_json::json!({
            "c": "BK0596",
            "m": 90,
            "n": "融资融券",
            "u": "-0.65",
            "zjl": -2307779.6864,
            "ct": 4772,
            "ms": { "c": "688827", "m": 1, "n": "钶锐锶", "t": 8193 },
            "ydl": [
                { "t": 8201, "ct": 682 },
                { "t": 8193, "ct": 120 }
            ]
        }))
        .unwrap_or_else(|| panic!("board change row should parse"));
        assert_eq!(board_change.name, "融资融券");
        assert_eq!(board_change.top_direction.as_deref(), Some("大笔卖出"));
        assert_eq!(board_change.event_types.len(), 2);
        assert_eq!(board_change.event_types[0].event_type, "火箭发射");
    }

    #[test]
    fn parses_one_minute_line() {
        let candle = parse_one_minute_line(
            "2026-10-21 09:31,1330.88,1323.36,1331.98,1323.33,721,95668150.00,1328.633",
        )
        .unwrap_or_else(|| panic!("line should parse"));
        assert_eq!(candle.time, "2026-10-21 09:31:00");
        assert_eq!(candle.open, Some(1330.88));
        assert_eq!(candle.close, Some(1323.36));
        assert_eq!(candle.volume, Some(721.0));
        assert_eq!(candle.avg_price, Some(1328.633));
    }

    #[test]
    fn parses_five_minute_line() {
        let candle = parse_minute_kline_line(
            "2026-08-31 09:35,1297.99,1297.01,1305.00,1293.70,2046,265829477.00,0.87,-0.03,-0.39,0.02",
        )
        .unwrap_or_else(|| panic!("line should parse"));
        assert_eq!(candle.time, "2026-08-31 09:35:00");
        assert_eq!(candle.close, Some(1297.01));
        assert_eq!(candle.amplitude, Some(0.87));
        assert_eq!(candle.change_percent, Some(-0.03));
        assert_eq!(candle.turnover_rate, Some(0.02));
        assert_eq!(candle.avg_price, None);
    }

    #[test]
    fn parses_fund_flow_line() {
        let row = parse_fund_flow_line(
            "2026-04-22,-28038096.0,-2637216.0,30675328.0,-152804032.0,124765936.0,-0.74,-0.07,0.81,-4.03,3.29,1381.48,-0.18,0.00,0.00",
        )
        .unwrap_or_else(|| panic!("line should parse"));
        assert_eq!(row.date, "2026-04-22");
        assert_eq!(row.main_net, Some(-28_038_096.0));
        assert_eq!(row.super_large_net, Some(124_765_936.0));
        assert_eq!(row.main_net_ratio, Some(-0.74));
        assert_eq!(row.close, Some(1381.48));
    }

    #[test]
    fn parses_board_kline_line() {
        let row = parse_board_kline_line(
            "2026-01-05,1097.74,1103.80,1108.63,1081.81,19318555,44360341030.00,2.47,1.77,19.17,3.02",
        )
        .unwrap_or_else(|| panic!("line should parse"));
        assert_eq!(row.date, "2026-01-05");
        assert_eq!(row.close, Some(1103.80));
        assert_eq!(row.amount, Some(44_360_341_030.0));
        assert_eq!(row.change_percent, Some(1.77));
    }

    #[test]
    fn parses_fund_flow_points_and_rank_rows() {
        let stock = parse_stock_fund_flow_row(&serde_json::json!({
            "f2": 24.39, "f3": 5.53, "f12": "300859", "f13": 0, "f14": "西域旅游",
            "f62": 213000000.0, "f66": 90000000.0, "f72": 123000000.0,
            "f78": -30000000.0, "f84": -183000000.0, "f184": 12.4
        }))
        .unwrap_or_else(|| panic!("row should parse"));
        assert_eq!(stock.symbol, "300859.SZ");
        assert_eq!(stock.main_net, Some(213_000_000.0));
        assert_eq!(stock.main_net_ratio, Some(12.4));

        let board = parse_board_fund_flow_row(&serde_json::json!({
            "f3": 2.11, "f12": "BK0475", "f14": "银行Ⅱ", "f62": -556000000.0,
            "f104": 3, "f105": 38, "f106": 1, "f128": "-", "f136": "-", "f184": -6.1
        }))
        .unwrap_or_else(|| panic!("row should parse"));
        assert_eq!(board.code, "BK0475");
        assert_eq!(board.main_net, Some(-556_000_000.0));
        assert_eq!(
            (board.rise_count, board.fall_count, board.stay_count),
            (3, 38, 1)
        );
        assert_eq!(board.leading_stock, None);
        assert_eq!(board.leading_stock_pct, None);
    }

    #[test]
    fn parses_stock_boards_from_object_diff() {
        let data = serde_json::json!({
            "total": 2,
            "diff": {
                "0": {
                    "f3": -0.88, "f12": "BK1743", "f13": 90, "f14": "券商金股",
                    "f104": 7, "f105": 21, "f106": 0,
                    "f128": "儒意电影", "f136": 0.29, "f140": "002739", "f141": 0
                },
                "1": {
                    "f3": 1.2, "f12": "BK0438", "f13": 90, "f14": "食品饮料",
                    "f104": 19, "f105": 101, "f106": 13,
                    "f128": "-", "f136": "-", "f140": "-", "f141": "-"
                }
            }
        });
        let rows = collect_diff_rows(&data);
        assert_eq!(rows.len(), 2);
        let board = parse_stock_board_row(&rows[0]).unwrap_or_else(|| panic!("row should parse"));
        assert_eq!(board.code, "BK1743");
        assert_eq!(board.name, "券商金股");
        assert_eq!(board.change_percent, Some(-0.88));
        assert_eq!(
            (board.rise_count, board.fall_count, board.stay_count),
            (7, 21, 0)
        );
        assert_eq!(board.leading_stock.as_deref(), Some("儒意电影"));
        assert_eq!(board.leading_stock_pct, Some(0.29));

        let empty = parse_stock_board_row(&rows[1]).unwrap_or_else(|| panic!("row should parse"));
        assert_eq!(empty.leading_stock, None);
        assert_eq!(empty.leading_stock_pct, None);

        assert_eq!(
            normalize_board_code("bk0475")
                .unwrap_or_else(|error| panic!("board code should normalize: {error}")),
            "BK0475"
        );
        let constituent = parse_board_constituent_row(&serde_json::json!({
            "f2": 8.1, "f3": 1.23, "f4": 0.1, "f8": 1.2, "f9": 5.6,
            "f10": 0.9, "f12": "601577", "f13": 1, "f14": "长沙银行",
            "f20": 32_000_000_000.0, "f21": 31_000_000_000.0
        }))
        .unwrap_or_else(|| panic!("constituent should parse"));
        assert_eq!(constituent.symbol, "601577.SS");
        assert_eq!(constituent.change_percent, Some(1.23));
        assert_eq!(constituent.float_market_cap, Some(31_000_000_000.0));
    }

    #[test]
    fn formats_seal_times() {
        assert_eq!(format_seal_time(Some(92500)).as_deref(), Some("09:25:00"));
        assert_eq!(format_seal_time(Some(150000)).as_deref(), Some("15:00:00"));
        assert_eq!(format_seal_time(Some(0)), None);
        assert_eq!(format_seal_time(None), None);
    }

    #[test]
    fn normalizes_time_ranges() {
        assert_eq!(
            normalize_range_start("2026-10-21").unwrap_or_default(),
            "2026-10-21 00:00:00"
        );
        assert_eq!(
            normalize_range_end("2026-10-21").unwrap_or_default(),
            "2026-10-21 23:59:59"
        );
        assert_eq!(
            normalize_range_start("2026-10-21 09:30").unwrap_or_default(),
            "2026-10-21 09:30:00"
        );
    }

    #[test]
    fn infers_stock_secid() {
        assert_eq!(stock_secid("600519.SS").unwrap_or_default(), "1.600519");
        assert_eq!(stock_secid("000001").unwrap_or_default(), "0.000001");
    }

    #[test]
    fn parses_market_stock_row_and_symbols() {
        let row = serde_json::json!({
            "f2": 12.34,
            "f3": 5.67,
            "f8": 2.1,
            "f12": "920001",
            "f13": 0,
            "f14": "北交样本",
            "f20": 1000000000.0,
            "f21": 500000000.0
        });
        let stock = parse_market_stock_row(&row).unwrap_or_else(|| panic!("row should parse"));
        assert_eq!(stock.symbol, "920001.BJ");
        assert_eq!(stock.change_percent, Some(5.67));

        let star = serde_json::json!({"f12":"688001","f13":1});
        assert_eq!(market_symbol_from_row(&star).as_deref(), Some("688001.SS"));

        let legacy_beijing = serde_json::json!({"f12":"430001","f13":0});
        assert_eq!(
            market_symbol_from_row(&legacy_beijing).as_deref(),
            Some("430001.BJ")
        );
    }

    #[test]
    fn market_row_requires_exchange_id() {
        let missing_market = serde_json::json!({
            "f2": 12.34,
            "f3": 5.67,
            "f12": "600001",
            "f14": "样本"
        });
        assert!(parse_market_stock_row(&missing_market).is_none());
    }

    #[test]
    fn all_market_filter_excludes_beijing() {
        let fs = StockMarketFilter::All.fs();
        assert!(!fs.contains("t:81"));
        assert!(fs.contains("t:80"));
        assert!(fs.contains("t:23"));
    }

    #[test]
    fn detects_st_names() {
        assert!(is_st_name("ST交昂"));
        assert!(is_st_name("*ST禾信"));
        assert!(!is_st_name("东方财富"));
    }

    #[test]
    fn parses_rank_order_and_market_filters() {
        assert_eq!(
            "gainers".parse::<StockRankingOrder>().ok(),
            Some(StockRankingOrder::Gainers)
        );
        assert_eq!(
            "跌幅".parse::<StockRankingOrder>().ok(),
            Some(StockRankingOrder::Losers)
        );
        assert_eq!(
            "创业板".parse::<StockMarketFilter>().ok(),
            Some(StockMarketFilter::ChiNext)
        );
        assert_eq!(
            "科创板".parse::<StockMarketFilter>().ok(),
            Some(StockMarketFilter::StarMarket)
        );
        assert!("北交所".parse::<StockMarketFilter>().is_err());
    }

    #[test]
    fn stock_ranking_page_reports_next_offset_and_end() {
        let stock = |code: &str| MarketStock {
            code: code.to_string(),
            symbol: format!("{code}.SZ"),
            name: format!("股票{code}"),
            price: Some(10.0),
            change_percent: Some(1.0),
            turnover_rate: Some(1.0),
            total_market_cap: Some(1_000_000.0),
            float_market_cap: Some(500_000.0),
        };
        let page = StockRankingPage {
            items: vec![stock("000001"), stock("000002")],
            next_offset: Some(102),
        };
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.next_offset, Some(102));

        let end = StockRankingPage {
            items: vec![],
            next_offset: None,
        };
        assert_eq!(end.next_offset, None);
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_stock_rankings_losers() {
        let rows = EastmoneyClient::new()
            .stock_rankings(StockRankingRequest {
                order: StockRankingOrder::Losers,
                market: StockMarketFilter::All,
                exclude_st: true,
                offset: 0,
                limit: 10,
            })
            .await
            .unwrap_or_else(|error| panic!("request failed: {error}"));
        assert_eq!(rows.items.len(), 10);
        assert!(rows
            .items
            .windows(2)
            .all(|window| window[0].change_percent <= window[1].change_percent));
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_stock_rankings_second_page() {
        let client = EastmoneyClient::new();
        let first = client
            .stock_rankings(StockRankingRequest {
                order: StockRankingOrder::Gainers,
                market: StockMarketFilter::MainBoard,
                exclude_st: true,
                offset: 0,
                limit: 20,
            })
            .await
            .unwrap_or_else(|error| panic!("first page failed: {error}"));
        let second = client
            .stock_rankings(StockRankingRequest {
                order: StockRankingOrder::Gainers,
                market: StockMarketFilter::MainBoard,
                exclude_st: true,
                offset: 20,
                limit: 20,
            })
            .await
            .unwrap_or_else(|error| panic!("second page failed: {error}"));
        assert_eq!(first.items.len(), 20);
        assert_eq!(second.items.len(), 20);
        assert!(first
            .items
            .iter()
            .all(|left| second.items.iter().all(|right| left.symbol != right.symbol)));
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_stock_rankings_market_filters() {
        let client = EastmoneyClient::new();
        for market in [
            StockMarketFilter::MainBoard,
            StockMarketFilter::ChiNext,
            StockMarketFilter::StarMarket,
        ] {
            let rows = client
                .stock_rankings(StockRankingRequest {
                    order: StockRankingOrder::Gainers,
                    market,
                    exclude_st: false,
                    offset: 0,
                    limit: 5,
                })
                .await
                .unwrap_or_else(|error| panic!("request failed for {market:?}: {error}"));
            assert_eq!(rows.items.len(), 5, "market {market:?}");
        }
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_stock_rankings() {
        let rows = EastmoneyClient::new()
            .stock_rankings(StockRankingRequest {
                order: StockRankingOrder::Gainers,
                market: StockMarketFilter::All,
                exclude_st: true,
                offset: 0,
                limit: 10,
            })
            .await
            .unwrap_or_else(|error| panic!("request failed: {error}"));
        assert_eq!(rows.items.len(), 10);
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_limit_up_pool() {
        let rows = EastmoneyClient::new()
            .limit_up_pool("20261021")
            .await
            .unwrap_or_else(|error| panic!("request failed: {error}"));
        assert!(!rows.is_empty());
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_broken_board_pool() {
        let rows = EastmoneyClient::new()
            .broken_board_pool("20261021")
            .await
            .unwrap_or_else(|error| panic!("request failed: {error}"));
        assert!(!rows.is_empty());
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_minute_and_fund_flow() {
        let client = EastmoneyClient::new();
        let request = MinuteHistRequest::new("600519.SS")
            .period(MinutePeriod::One)
            .limit(10);
        let candles = client
            .minute_kline(&request)
            .await
            .unwrap_or_else(|error| panic!("minute request failed: {error}"));
        assert!(!candles.is_empty());
        assert!(candles[0].avg_price.is_some());

        let flow = client
            .individual_fund_flow("600519")
            .await
            .unwrap_or_else(|error| panic!("fund flow request failed: {error}"));
        assert!(!flow.is_empty());
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_board_kline() {
        let client = EastmoneyClient::new();
        let request = BoardKlineRequest::new("绿色电力")
            .date_range("20260101", "20261021")
            .limit(20);
        let concept_rows = client
            .concept_kline(&request)
            .await
            .unwrap_or_else(|error| panic!("concept board request failed: {error}"));
        assert!(!concept_rows.is_empty());

        let request = BoardKlineRequest::new("小金属")
            .date_range("20260101", "20261021")
            .limit(20);
        let industry_rows = client
            .industry_kline(&request)
            .await
            .unwrap_or_else(|error| panic!("industry board request failed: {error}"));
        assert!(!industry_rows.is_empty());
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_reports_pagination_and_categories() {
        let client = EastmoneyClient::new();
        let stock_page_1 = client
            .reports(ReportCategory::Stock, 1, 5)
            .await
            .unwrap_or_else(|error| panic!("stock reports page 1 failed: {error}"));
        let stock_page_2 = client
            .reports(ReportCategory::Stock, 2, 5)
            .await
            .unwrap_or_else(|error| panic!("stock reports page 2 failed: {error}"));
        assert_eq!(stock_page_1.len(), 5);
        assert_eq!(stock_page_2.len(), 5);
        assert_ne!(stock_page_1[0]["title"], stock_page_2[0]["title"]);

        for category in [
            ReportCategory::Industry,
            ReportCategory::StrategyReport,
            ReportCategory::MacroResearch,
            ReportCategory::BrokerReport,
        ] {
            let rows = client
                .reports(category, 1, 5)
                .await
                .unwrap_or_else(|error| panic!("reports {category:?} failed: {error}"));
            assert!(!rows.is_empty(), "{category:?} should return rows");
        }
    }

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn integration_quote_snapshots() {
        let client = EastmoneyClient::new();
        let rows = client
            .quote_snapshots(&["600519.SS".to_string(), "000001.SZ".to_string()])
            .await
            .unwrap_or_else(|error| panic!("quote snapshots failed: {error}"));
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.price.unwrap_or_default() > 0.0));
    }
}
