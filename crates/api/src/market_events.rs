//! 盘中个股/板块异动聚合。
//!
//! 使用东财 `getAllStockChanges`（22 类个股盘口异动）和 `getAllBKChanges`
//! （板块异动聚合），替代不可用的选股宝 flash-api 异动事件。

use anyhow::Result;
use futures::StreamExt;
use serde::{Deserialize, Serialize};

use crate::eastmoney::{BoardChangeSummary, EastmoneyClient, StockChangeEvent, STOCK_CHANGE_TYPES};

const EVENT_FETCH_CONCURRENCY: usize = 4;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketEventsSnapshot {
    /// 当日个股盘口异动，按时间倒序。
    pub stock_events: Vec<StockChangeEvent>,
    /// 当日板块异动聚合，按异动总次数降序。
    pub board_changes: Vec<BoardChangeSummary>,
}

#[derive(Clone)]
pub struct MarketEventsClient {
    eastmoney: EastmoneyClient,
}

impl Default for MarketEventsClient {
    fn default() -> Self {
        Self::new()
    }
}

impl MarketEventsClient {
    #[must_use]
    pub fn new() -> Self {
        Self {
            eastmoney: EastmoneyClient::new(),
        }
    }

    /// 当前交易日板块异动榜。
    ///
    /// # Errors
    /// 东财板块异动接口请求失败时返回错误。
    pub async fn fetch_plate_abnormal(&self, limit: usize) -> Result<Vec<BoardChangeSummary>> {
        let mut boards = self.eastmoney.board_changes().await?;
        boards.sort_by(|left, right| {
            right
                .total_changes
                .cmp(&left.total_changes)
                .then_with(|| left.name.cmp(&right.name))
        });
        if limit > 0 {
            boards.truncate(limit);
        }
        Ok(boards)
    }

    /// 当前交易日全量个股盘口异动 + 板块异动聚合。
    ///
    /// 个股异动按 22 个东财类型分别拉取，限流并发 4 路；某一类失败时保留其余
    /// 成功结果，全部失败才返回错误。
    ///
    /// # Errors
    /// 所有个股异动和板块异动请求均失败时返回错误。
    pub async fn fetch_all_day_events(&self) -> Result<MarketEventsSnapshot> {
        let eastmoney = self.eastmoney.clone();
        let board_client = self.eastmoney.clone();
        let event_types: Vec<(String, String)> = STOCK_CHANGE_TYPES
            .iter()
            .map(|(code, name, _)| ((*code).to_string(), (*name).to_string()))
            .collect();
        let stock_events_future = async move {
            let results = futures::stream::iter(event_types)
                .map(move |(code, name)| {
                    let client = eastmoney.clone();
                    async move {
                        let result = client.stock_changes(&code).await;
                        (code, name, result)
                    }
                })
                .buffer_unordered(EVENT_FETCH_CONCURRENCY)
                .collect::<Vec<_>>()
                .await;
            results
        };
        let (stock_results, board_result) =
            tokio::join!(stock_events_future, board_client.board_changes());

        let mut stock_events = Vec::new();
        let mut stock_successes = 0usize;
        let mut stock_errors = Vec::new();
        for (code, name, result) in stock_results {
            match result {
                Ok(rows) => {
                    stock_successes += 1;
                    stock_events.extend(rows);
                }
                Err(error) => stock_errors.push(format!("{name}({code}): {error:#}")),
            }
        }
        let board_changes = match board_result {
            Ok(mut rows) => {
                rows.sort_by(|left, right| {
                    right
                        .total_changes
                        .cmp(&left.total_changes)
                        .then_with(|| left.name.cmp(&right.name))
                });
                rows
            }
            Err(error) => {
                tracing::warn!(%error, "东财板块异动请求失败");
                Vec::new()
            }
        };

        if stock_successes == 0 && board_changes.is_empty() {
            let detail = if stock_errors.is_empty() {
                "没有可用的异动数据".to_string()
            } else {
                stock_errors.join("; ")
            };
            anyhow::bail!("当日异动事件获取失败: {detail}");
        }

        stock_events.sort_by(|left, right| {
            right
                .time
                .cmp(&left.time)
                .then_with(|| left.event_type_code.cmp(&right.event_type_code))
                .then_with(|| left.code.cmp(&right.code))
        });

        Ok(MarketEventsSnapshot {
            stock_events,
            board_changes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "integration test, requires network"]
    async fn live_plate_and_all_day_events() {
        let client = MarketEventsClient::new();
        let boards = client
            .fetch_plate_abnormal(10)
            .await
            .unwrap_or_else(|error| panic!("plate abnormal failed: {error:#}"));
        assert!(!boards.is_empty());

        let snapshot = client
            .fetch_all_day_events()
            .await
            .unwrap_or_else(|error| panic!("all day events failed: {error:#}"));
        assert!(!snapshot.stock_events.is_empty() || !snapshot.board_changes.is_empty());
    }
}
