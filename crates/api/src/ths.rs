//! 同花顺公开接口客户端。
//!
//! 当前仅用于给东财股票池补充题材原因，避免依赖已不可用的选股宝 reason 字段。

use ahash::AHashMap;
use anyhow::{bail, Context, Result};
use reqwest::Client;
use serde_json::Value;
use std::time::Duration;

use crate::utils::compact_date;

const LIMIT_UP_URLS: [&str; 2] = [
    "https://data.10jqka.com.cn/dataapi/limit_up/limit_up_pool",
    "http://data.10jqka.com.cn/dataapi/limit_up/limit_up_pool",
];
const HOT_LIST_URL: &str = "https://dq.10jqka.com.cn/fuyao/hot_list_data/out/hot_list/v1/stock";
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const PAGE_LIMIT: u32 = 200;
const MAX_PAGES: u32 = 20;
const LIMIT_UP_FIELDS: &str =
    "199112,10,9001,330323,330324,330325,9002,330329,133971,133970,1968584,3475914,9003,9004";

#[derive(Clone)]
pub struct ThsClient {
    client: Client,
}

impl Default for ThsClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ThsClient {
    /// # Panics
    /// Panics if the HTTP client cannot be built.
    #[must_use]
    pub fn new() -> Self {
        Self {
            client: Client::builder()
                .user_agent(USER_AGENT)
                .timeout(REQUEST_TIMEOUT)
                .build()
                .unwrap_or_else(|error| panic!("failed to build THS HTTP client: {error}")),
        }
    }

    /// 同花顺涨停揭秘：返回 `股票代码 -> 题材原因`。
    ///
    /// 非交易日或暂无涨停时返回空映射。`date` 使用 `YYYYMMDD` / `YYYY-MM-DD`。
    ///
    /// # Errors
    /// 日期非法、请求失败或响应结构异常时返回错误。
    pub async fn limit_up_reasons(&self, date: &str) -> Result<AHashMap<String, String>> {
        let date = compact_date(date)?;
        let mut reasons = AHashMap::new();

        for page in 1..=MAX_PAGES {
            let response = self.fetch_limit_up_page(&date, page).await?;
            let status_code = response["status_code"].as_i64().unwrap_or_default();
            if status_code != 0 {
                let message = response["status_msg"].as_str().unwrap_or("未知错误");
                bail!("同花顺涨停池返回错误: {status_code} ({message})");
            }
            let row_count = response["data"]["info"].as_array().map_or(0, Vec::len);
            let (page_reasons, total) = parse_limit_up_page(&response);
            reasons.extend(page_reasons);
            if row_count == 0 || reasons.len() as u64 >= total {
                break;
            }
        }

        Ok(reasons)
    }

    /// 同花顺热榜：返回 `股票代码 -> 题材/人气原因`。
    ///
    /// 热榜只有前 100 只，因此只应作为涨停池之外的补充源。
    ///
    /// # Errors
    /// 请求失败或响应结构异常时返回错误。
    pub async fn hot_stock_reasons(&self) -> Result<AHashMap<String, String>> {
        let response: Value = self
            .client
            .get(HOT_LIST_URL)
            .query(&[
                ("stock_type", "a"),
                ("type", "hour"),
                ("list_type", "normal"),
            ])
            .header("Referer", "https://dq.10jqka.com.cn/")
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            .context("同花顺热榜请求失败")?
            .error_for_status()
            .context("同花顺热榜返回 HTTP 错误")?
            .json()
            .await
            .context("同花顺热榜响应不是合法 JSON")?;

        let status_code = response["status_code"].as_i64().unwrap_or_default();
        if status_code != 0 {
            let message = response["status_msg"].as_str().unwrap_or("未知错误");
            bail!("同花顺热榜返回错误: {status_code} ({message})");
        }
        Ok(parse_hot_stock_reasons(&response))
    }

    async fn fetch_limit_up_page(&self, date: &str, page: u32) -> Result<Value> {
        let params = [
            ("page", page.to_string()),
            ("limit", PAGE_LIMIT.to_string()),
            ("field", LIMIT_UP_FIELDS.to_string()),
            ("filter", "HS,GEM2STAR".to_string()),
            ("order_field", "330324".to_string()),
            ("order_type", "0".to_string()),
            ("date", date.to_string()),
        ];
        let mut last_error = None;

        for url in LIMIT_UP_URLS {
            let response = self
                .client
                .get(url)
                .query(&params)
                .header("Referer", "https://data.10jqka.com.cn/")
                .timeout(REQUEST_TIMEOUT)
                .send()
                .await;

            match response {
                Ok(response) => {
                    let status = response.status();
                    if !status.is_success() {
                        last_error = Some(anyhow::anyhow!("HTTP {status}"));
                        continue;
                    }
                    match response.json::<Value>().await {
                        Ok(value) => return Ok(value),
                        Err(error) => {
                            last_error = Some(anyhow::Error::new(error));
                        }
                    }
                }
                Err(error) => {
                    last_error = Some(anyhow::Error::new(error));
                }
            }
        }

        let error = last_error.unwrap_or_else(|| anyhow::anyhow!("没有可用的请求地址"));
        Err(error.context("同花顺涨停池请求失败"))
    }
}

fn parse_limit_up_page(response: &Value) -> (AHashMap<String, String>, u64) {
    let data = &response["data"];
    let total = data["page"]["total"].as_u64().unwrap_or_default();
    let mut reasons = AHashMap::new();
    let Some(rows) = data["info"].as_array() else {
        return (reasons, total);
    };

    for row in rows {
        let Some(code) = row["code"]
            .as_str()
            .map(str::trim)
            .filter(|code| !code.is_empty())
        else {
            continue;
        };
        let Some(reason) = row["reason_type"]
            .as_str()
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
        else {
            continue;
        };
        reasons.insert(code.to_string(), reason.to_string());
    }

    (reasons, total)
}

fn parse_hot_stock_reasons(response: &Value) -> AHashMap<String, String> {
    let Some(rows) = response["data"]["stock_list"].as_array() else {
        return AHashMap::new();
    };
    let mut reasons = AHashMap::new();

    for row in rows {
        let Some(code) = row["code"]
            .as_str()
            .map(str::trim)
            .filter(|code| !code.is_empty())
        else {
            continue;
        };
        let concept_tags = row["tag"]["concept_tag"]
            .as_array()
            .map(|tags| {
                tags.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .collect::<Vec<_>>()
                    .join("+")
            })
            .filter(|tags| !tags.is_empty());
        let analyse_title = row["analyse_title"]
            .as_str()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(str::to_string);
        if let Some(reason) = concept_tags.or(analyse_title) {
            reasons.insert(code.to_string(), reason);
        }
    }

    reasons
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_limit_up_reasons_page() {
        let response = json!({
            "status_code": 0,
            "data": {
                "page": { "total": 2 },
                "info": [
                    { "code": "603696", "reason_type": "复合调味品+沙县小吃+对台贸易" },
                    { "code": "603069", "reason_type": "海南自贸区+免税重组+道路客运" },
                    { "code": "000001", "reason_type": "" }
                ]
            }
        });
        let (reasons, total) = parse_limit_up_page(&response);
        assert_eq!(total, 2);
        assert_eq!(reasons.len(), 2);
        assert_eq!(
            reasons.get("603696").map(String::as_str),
            Some("复合调味品+沙县小吃+对台贸易")
        );
    }

    #[test]
    fn prefers_hot_list_concepts_and_falls_back_to_analyse_title() {
        let response = json!({
            "status_code": 0,
            "data": {
                "stock_list": [
                    {
                        "code": "002467",
                        "analyse_title": "未开展网络安全业务",
                        "tag": { "concept_tag": ["云办公", "Web3.0"] }
                    },
                    {
                        "code": "603069",
                        "analyse_title": "海南自贸区+免税重组",
                        "tag": { "concept_tag": [] }
                    }
                ]
            }
        });
        let reasons = parse_hot_stock_reasons(&response);
        assert_eq!(
            reasons.get("002467").map(String::as_str),
            Some("云办公+Web3.0")
        );
        assert_eq!(
            reasons.get("603069").map(String::as_str),
            Some("海南自贸区+免税重组")
        );
    }
}
