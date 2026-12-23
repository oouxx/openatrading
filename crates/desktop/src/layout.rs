//! 工作区布局模型：分割树、内置预设、自定义布局与持久化。
//!
//! 与旧 Web 前端共用 `{atrading_home}/workspace-layouts.json` 的快照结构：
//! 自定义布局 + 内置布局的内容/固定标的覆盖 + 当前布局。桌面端额外把每个分割
//! 组的面板像素尺寸记在 `desktopSizes` 字段里（Web 端会忽略未知字段）。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{Context, Keystroke};
use gpui_kit::assets::IconName;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn new_id(prefix: &str) -> String {
    let millis = chrono::Utc::now().timestamp_millis();
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{millis:x}{seq:x}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PaneKind {
    Chat,
    Detail,
    Kline,
    Watchlist,
    Roles,
    Orderbook,
    Trade,
    Metrics,
    Sectors,
    StrongStocks,
    Promotion,
    PlateRanking,
    BoardFundFlow,
    StockRanking,
    StockFundFlow,
    DragonTiger,
    Timeline,
    SentimentChip,
    News,
    Replay,
    #[serde(rename = "market-tabs")]
    MarketTabs,
}

impl PaneKind {
    pub const MARKET_KINDS: [PaneKind; 11] = [
        PaneKind::StrongStocks,
        PaneKind::Promotion,
        PaneKind::PlateRanking,
        PaneKind::BoardFundFlow,
        PaneKind::StockRanking,
        PaneKind::StockFundFlow,
        PaneKind::DragonTiger,
        PaneKind::Timeline,
        PaneKind::SentimentChip,
        PaneKind::News,
        PaneKind::Replay,
    ];

    pub const SWITCHABLE: [PaneKind; 20] = [
        PaneKind::Chat,
        PaneKind::Detail,
        PaneKind::Kline,
        PaneKind::Watchlist,
        PaneKind::Roles,
        PaneKind::Orderbook,
        PaneKind::Trade,
        PaneKind::Metrics,
        PaneKind::Sectors,
        PaneKind::StrongStocks,
        PaneKind::Promotion,
        PaneKind::PlateRanking,
        PaneKind::BoardFundFlow,
        PaneKind::StockRanking,
        PaneKind::StockFundFlow,
        PaneKind::DragonTiger,
        PaneKind::Timeline,
        PaneKind::SentimentChip,
        PaneKind::News,
        PaneKind::Replay,
    ];

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "chat" => Some(PaneKind::Chat),
            "detail" => Some(PaneKind::Detail),
            "kline" => Some(PaneKind::Kline),
            "watchlist" => Some(PaneKind::Watchlist),
            "roles" => Some(PaneKind::Roles),
            "orderbook" => Some(PaneKind::Orderbook),
            "trade" => Some(PaneKind::Trade),
            "metrics" => Some(PaneKind::Metrics),
            "sectors" => Some(PaneKind::Sectors),
            "strong-stocks" => Some(PaneKind::StrongStocks),
            "promotion" => Some(PaneKind::Promotion),
            "plate-ranking" => Some(PaneKind::PlateRanking),
            "board-fund-flow" => Some(PaneKind::BoardFundFlow),
            "stock-ranking" => Some(PaneKind::StockRanking),
            "stock-fund-flow" => Some(PaneKind::StockFundFlow),
            "dragon-tiger" => Some(PaneKind::DragonTiger),
            "timeline" => Some(PaneKind::Timeline),
            "sentiment-chip" => Some(PaneKind::SentimentChip),
            "news" => Some(PaneKind::News),
            "replay" => Some(PaneKind::Replay),
            "market-tabs" => Some(PaneKind::MarketTabs),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            PaneKind::Chat => "chat",
            PaneKind::Detail => "detail",
            PaneKind::Kline => "kline",
            PaneKind::Watchlist => "watchlist",
            PaneKind::Roles => "roles",
            PaneKind::Orderbook => "orderbook",
            PaneKind::Trade => "trade",
            PaneKind::Metrics => "metrics",
            PaneKind::Sectors => "sectors",
            PaneKind::StrongStocks => "strong-stocks",
            PaneKind::Promotion => "promotion",
            PaneKind::PlateRanking => "plate-ranking",
            PaneKind::BoardFundFlow => "board-fund-flow",
            PaneKind::StockRanking => "stock-ranking",
            PaneKind::StockFundFlow => "stock-fund-flow",
            PaneKind::DragonTiger => "dragon-tiger",
            PaneKind::Timeline => "timeline",
            PaneKind::SentimentChip => "sentiment-chip",
            PaneKind::News => "news",
            PaneKind::Replay => "replay",
            PaneKind::MarketTabs => "market-tabs",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PaneKind::Chat => "对话",
            PaneKind::Detail => "个股详情",
            PaneKind::Kline => "K线",
            PaneKind::Watchlist => "自选",
            PaneKind::Roles => "模拟盘",
            PaneKind::Orderbook => "五档行情",
            PaneKind::Trade => "下单",
            PaneKind::Metrics => "关键指标",
            PaneKind::Sectors => "所属板块",
            PaneKind::StrongStocks => "强势股",
            PaneKind::Promotion => "晋级分析",
            PaneKind::PlateRanking => "板块排行",
            PaneKind::BoardFundFlow => "板块资金",
            PaneKind::StockRanking => "个股排行",
            PaneKind::StockFundFlow => "个股资金",
            PaneKind::DragonTiger => "龙虎榜",
            PaneKind::Timeline => "时间线",
            PaneKind::SentimentChip => "情绪筹码",
            PaneKind::News => "资讯",
            PaneKind::Replay => "行情回放",
            PaneKind::MarketTabs => "行情面板",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            PaneKind::Chat => IconName::MessageSquare,
            PaneKind::Detail => IconName::FileText,
            PaneKind::Kline => IconName::ChartCandlestick,
            PaneKind::Watchlist => IconName::Star,
            PaneKind::Roles => IconName::Wallet,
            PaneKind::Orderbook => IconName::Layers,
            PaneKind::Trade => IconName::ArrowLeftRight,
            PaneKind::Metrics => IconName::Gauge,
            PaneKind::Sectors => IconName::Boxes,
            PaneKind::StrongStocks => IconName::TrendingUp,
            PaneKind::Promotion => IconName::Layers,
            PaneKind::PlateRanking => IconName::ListOrdered,
            PaneKind::BoardFundFlow => IconName::Landmark,
            PaneKind::StockRanking => IconName::ChartColumn,
            PaneKind::StockFundFlow => IconName::Banknote,
            PaneKind::DragonTiger => IconName::Trophy,
            PaneKind::Timeline => IconName::Clock,
            PaneKind::SentimentChip => IconName::Gauge,
            PaneKind::News => IconName::Rss,
            PaneKind::Replay => IconName::CirclePlay,
            PaneKind::MarketTabs => IconName::PanelRight,
        }
    }

    pub fn is_market(self) -> bool {
        Self::MARKET_KINDS.contains(&self) || self == PaneKind::MarketTabs
    }

    /// 行情视图在 `MarketView` 的 `TabKey::ALL` 中的下标。
    pub fn market_tab_index(self) -> Option<usize> {
        match self {
            PaneKind::StrongStocks | PaneKind::MarketTabs => Some(0),
            PaneKind::Promotion => Some(1),
            PaneKind::PlateRanking => Some(2),
            PaneKind::BoardFundFlow => Some(3),
            PaneKind::StockRanking => Some(4),
            PaneKind::StockFundFlow => Some(5),
            PaneKind::DragonTiger => Some(6),
            PaneKind::Timeline => Some(7),
            PaneKind::SentimentChip => Some(8),
            PaneKind::News => Some(9),
            PaneKind::Replay => Some(10),
            _ => None,
        }
    }

    pub fn is_stock_pane(self) -> bool {
        matches!(
            self,
            PaneKind::Detail
                | PaneKind::Kline
                | PaneKind::Orderbook
                | PaneKind::Metrics
                | PaneKind::Sectors
        )
    }

    pub fn default_weight(self) -> f32 {
        match self {
            PaneKind::Chat => 420.,
            PaneKind::Detail | PaneKind::Kline => 480.,
            PaneKind::Watchlist => 340.,
            PaneKind::Roles | PaneKind::Trade => 520.,
            PaneKind::Orderbook => 300.,
            PaneKind::Metrics => 280.,
            PaneKind::Sectors => 320.,
            _ => 420.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitOrientation {
    Horizontal,
    Vertical,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum LayoutNode {
    Pane {
        id: String,
        kind: PaneKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symbol: Option<String>,
        #[serde(
            default,
            rename = "symbolName",
            skip_serializing_if = "Option::is_none"
        )]
        symbol_name: Option<String>,
    },
    Split {
        id: String,
        orientation: SplitOrientation,
        children: Vec<LayoutNode>,
    },
}

impl LayoutNode {
    pub fn id(&self) -> &str {
        match self {
            LayoutNode::Pane { id, .. } | LayoutNode::Split { id, .. } => id,
        }
    }

    pub fn count_leaves(&self) -> usize {
        match self {
            LayoutNode::Pane { .. } => 1,
            LayoutNode::Split { children, .. } => {
                children.iter().map(LayoutNode::count_leaves).sum()
            }
        }
    }

    pub fn each_leaf(&self, visit: &mut impl FnMut(&str, PaneKind, Option<&str>, Option<&str>)) {
        match self {
            LayoutNode::Pane {
                id,
                kind,
                symbol,
                symbol_name,
            } => visit(id, *kind, symbol.as_deref(), symbol_name.as_deref()),
            LayoutNode::Split { children, .. } => {
                for child in children {
                    child.each_leaf(visit);
                }
            }
        }
    }

    pub fn find_leaf(&self, leaf_id: &str) -> Option<(PaneKind, Option<String>, Option<String>)> {
        match self {
            LayoutNode::Pane {
                id,
                kind,
                symbol,
                symbol_name,
            } => {
                if id == leaf_id {
                    Some((*kind, symbol.clone(), symbol_name.clone()))
                } else {
                    None
                }
            }
            LayoutNode::Split { children, .. } => {
                for child in children {
                    if let Some(found) = child.find_leaf(leaf_id) {
                        return Some(found);
                    }
                }
                None
            }
        }
    }

    fn replace_leaf_kind(&mut self, leaf_id: &str, kind: PaneKind) -> bool {
        match self {
            LayoutNode::Pane {
                id,
                kind: current,
                symbol,
                symbol_name,
            } => {
                if id == leaf_id {
                    *current = kind;
                    if !kind.is_stock_pane() {
                        *symbol = None;
                        *symbol_name = None;
                    }
                    true
                } else {
                    false
                }
            }
            LayoutNode::Split { children, .. } => children
                .iter_mut()
                .any(|child| child.replace_leaf_kind(leaf_id, kind)),
        }
    }

    fn set_leaf_symbol(
        &mut self,
        leaf_id: &str,
        symbol: Option<String>,
        symbol_name: Option<String>,
    ) -> bool {
        match self {
            LayoutNode::Pane {
                id,
                symbol: current_symbol,
                symbol_name: current_name,
                ..
            } => {
                if id == leaf_id {
                    *current_symbol = symbol;
                    *current_name = symbol_name;
                    true
                } else {
                    false
                }
            }
            LayoutNode::Split { children, .. } => children
                .iter_mut()
                .any(|child| child.set_leaf_symbol(leaf_id, symbol.clone(), symbol_name.clone())),
        }
    }

    fn replace_node(&mut self, id: &str, replacement: LayoutNode) -> bool {
        if self.id() == id {
            *self = replacement;
            return true;
        }
        match self {
            LayoutNode::Pane { .. } => false,
            LayoutNode::Split { children, .. } => children
                .iter_mut()
                .any(|child| child.replace_node(id, replacement.clone())),
        }
    }

    fn remove_leaf(&self, leaf_id: &str) -> Option<LayoutNode> {
        match self {
            LayoutNode::Pane { id, .. } => {
                if id == leaf_id {
                    None
                } else {
                    Some(self.clone())
                }
            }
            LayoutNode::Split {
                id,
                orientation,
                children,
            } => {
                let remaining: Vec<LayoutNode> = children
                    .iter()
                    .filter_map(|child| child.remove_leaf(leaf_id))
                    .collect();
                match remaining.len() {
                    0 => None,
                    1 => remaining.into_iter().next(),
                    _ => Some(LayoutNode::Split {
                        id: id.clone(),
                        orientation: *orientation,
                        children: remaining,
                    }),
                }
            }
        }
    }

    fn sanitize(value: &Value, depth: usize) -> Option<LayoutNode> {
        if depth > 6 {
            return None;
        }
        let obj = value.as_object()?;
        let id = obj.get("id").and_then(Value::as_str)?.to_string();
        match obj.get("type").and_then(Value::as_str) {
            Some("pane") => {
                let kind = match obj.get("kind").and_then(Value::as_str) {
                    Some("market") => {
                        let view = obj.get("view").and_then(Value::as_str)?;
                        PaneKind::from_id(view)?
                    }
                    Some(kind) => PaneKind::from_id(kind)?,
                    None => return None,
                };
                let symbol = obj
                    .get("symbol")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let symbol_name = obj
                    .get("symbolName")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                Some(LayoutNode::Pane {
                    id,
                    kind,
                    symbol,
                    symbol_name,
                })
            }
            Some("split") => {
                let orientation = match obj.get("orientation").and_then(Value::as_str) {
                    Some("horizontal") => SplitOrientation::Horizontal,
                    Some("vertical") => SplitOrientation::Vertical,
                    _ => return None,
                };
                let children = obj
                    .get("children")
                    .and_then(Value::as_array)?
                    .iter()
                    .filter_map(|child| LayoutNode::sanitize(child, depth + 1))
                    .collect::<Vec<_>>();
                if children.is_empty() {
                    return None;
                }
                Some(LayoutNode::Split {
                    id,
                    orientation,
                    children,
                })
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkspaceLayout {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub builtin: bool,
    #[serde(rename = "storageId")]
    pub storage_id: String,
    pub root: LayoutNode,
}

impl WorkspaceLayout {
    fn pane(id: &str, kind: PaneKind) -> LayoutNode {
        LayoutNode::Pane {
            id: id.to_string(),
            kind,
            symbol: None,
            symbol_name: None,
        }
    }

    fn split(id: &str, orientation: SplitOrientation, children: Vec<LayoutNode>) -> LayoutNode {
        LayoutNode::Split {
            id: id.to_string(),
            orientation,
            children,
        }
    }
}

pub fn preset_layouts() -> Vec<WorkspaceLayout> {
    vec![
        WorkspaceLayout {
            id: "review".into(),
            name: "复盘".into(),
            builtin: true,
            storage_id: "chat-layout".into(),
            root: WorkspaceLayout::pane("chat", PaneKind::Chat),
        },
        WorkspaceLayout {
            id: "ledger".into(),
            name: "记账".into(),
            builtin: true,
            storage_id: "layout-ledger".into(),
            root: WorkspaceLayout::split(
                "ledger-root",
                SplitOrientation::Horizontal,
                vec![
                    WorkspaceLayout::pane("chat", PaneKind::Chat),
                    WorkspaceLayout::split(
                        "ledger-stack",
                        SplitOrientation::Vertical,
                        vec![
                            WorkspaceLayout::pane("roles", PaneKind::Roles),
                            WorkspaceLayout::pane("watchlist", PaneKind::Watchlist),
                        ],
                    ),
                ],
            ),
        },
    ]
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct SymbolRef {
    pub code: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct LeafInfo {
    pub id: String,
    pub kind: PaneKind,
    pub symbol: Option<String>,
    pub symbol_name: Option<String>,
}

pub struct LayoutModel {
    pub layouts: Vec<WorkspaceLayout>,
    pub active_id: String,
    pub preset_kinds: HashMap<String, HashMap<String, PaneKind>>,
    pub preset_symbols: HashMap<String, HashMap<String, SymbolRef>>,
    pub desktop_sizes: HashMap<String, Vec<f32>>,
    pub editing_id: Option<String>,
    pub maximized_pane: Option<String>,
    pub active_pane: Option<String>,
}

impl LayoutModel {
    fn path() -> PathBuf {
        openatrading_core::atrading_home().join("workspace-layouts.json")
    }

    pub fn load() -> Self {
        let mut model = Self {
            layouts: preset_layouts(),
            active_id: "review".into(),
            preset_kinds: HashMap::new(),
            preset_symbols: HashMap::new(),
            desktop_sizes: HashMap::new(),
            editing_id: None,
            maximized_pane: None,
            active_pane: None,
        };
        let Ok(raw) = std::fs::read_to_string(Self::path()) else {
            return model;
        };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            return model;
        };
        let Some(obj) = value.as_object() else {
            return model;
        };

        if let Some(layouts) = obj.get("layouts").and_then(Value::as_array) {
            for item in layouts {
                let Some(record) = item.as_object() else {
                    continue;
                };
                let Some(id) = record.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if id.is_empty() || model.layouts.iter().any(|l| l.id == id) {
                    continue;
                }
                let Some(root) = record.get("root").and_then(|v| LayoutNode::sanitize(v, 0)) else {
                    continue;
                };
                let name = record
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("自定义布局")
                    .to_string();
                let storage_id = record
                    .get("storageId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("layout-{id}"));
                model.layouts.push(WorkspaceLayout {
                    id: id.to_string(),
                    name,
                    builtin: false,
                    storage_id,
                    root,
                });
            }
        }

        if let Some(map) = obj.get("presetKinds").and_then(Value::as_object) {
            for (layout_id, entries) in map {
                let Some(entries) = entries.as_object() else {
                    continue;
                };
                let mut kinds = HashMap::new();
                for (node_id, kind) in entries {
                    if let Some(kind) = kind.as_str().and_then(PaneKind::from_id) {
                        kinds.insert(node_id.clone(), kind);
                    }
                }
                if !kinds.is_empty() {
                    model.preset_kinds.insert(layout_id.clone(), kinds);
                }
            }
        }

        if let Some(map) = obj.get("presetSymbols").and_then(Value::as_object) {
            for (layout_id, entries) in map {
                let Some(entries) = entries.as_object() else {
                    continue;
                };
                let mut symbols = HashMap::new();
                for (node_id, entry) in entries {
                    let Some(code) = entry.get("code").and_then(Value::as_str) else {
                        continue;
                    };
                    if code.is_empty() {
                        continue;
                    }
                    let name = entry
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(code)
                        .to_string();
                    symbols.insert(
                        node_id.clone(),
                        SymbolRef {
                            code: code.to_string(),
                            name,
                        },
                    );
                }
                if !symbols.is_empty() {
                    model.preset_symbols.insert(layout_id.clone(), symbols);
                }
            }
        }

        if let Some(sizes) = obj.get("desktopSizes").and_then(Value::as_object) {
            for (key, values) in sizes {
                let Some(values) = values.as_array() else {
                    continue;
                };
                let parsed: Vec<f32> = values
                    .iter()
                    .filter_map(|v| v.as_f64().map(|f| f as f32))
                    .collect();
                if !parsed.is_empty() {
                    model.desktop_sizes.insert(key.clone(), parsed);
                }
            }
        }

        if let Some(active) = obj.get("activeId").and_then(Value::as_str) {
            if model.layouts.iter().any(|l| l.id == active) {
                model.active_id = active.to_string();
            }
        }
        model
    }

    pub fn save(&self) {
        let layouts: Vec<Value> = self
            .layouts
            .iter()
            .filter(|l| !l.builtin)
            .filter_map(|layout| {
                Some(json!({
                    "id": layout.id,
                    "name": layout.name,
                    "storageId": layout.storage_id,
                    "root": serde_json::to_value(&layout.root).ok()?,
                }))
            })
            .collect();
        let preset_kinds: serde_json::Map<String, Value> = self
            .preset_kinds
            .iter()
            .map(|(layout_id, entries)| {
                let map: serde_json::Map<String, Value> = entries
                    .iter()
                    .map(|(node_id, kind)| (node_id.clone(), json!(kind.id())))
                    .collect();
                (layout_id.clone(), Value::Object(map))
            })
            .collect();
        let preset_symbols: serde_json::Map<String, Value> = self
            .preset_symbols
            .iter()
            .map(|(layout_id, entries)| {
                let map: serde_json::Map<String, Value> = entries
                    .iter()
                    .map(|(node_id, symbol)| {
                        (
                            node_id.clone(),
                            json!({ "code": symbol.code, "name": symbol.name }),
                        )
                    })
                    .collect();
                (layout_id.clone(), Value::Object(map))
            })
            .collect();
        let sizes: serde_json::Map<String, Value> = self
            .desktop_sizes
            .iter()
            .map(|(key, values)| (key.clone(), json!(values)))
            .collect();
        let snapshot = json!({
            "version": 1,
            "updatedAt": chrono::Utc::now().timestamp_millis(),
            "activeId": self.active_id,
            "presetKinds": preset_kinds,
            "presetSymbols": preset_symbols,
            "desktopSizes": sizes,
            "layouts": layouts,
        });
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(&snapshot) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(tmp, path);
            }
        }
    }

    pub fn active_layout(&self) -> &WorkspaceLayout {
        self.layouts
            .iter()
            .find(|l| l.id == self.active_id)
            .unwrap_or_else(|| &self.layouts[0])
    }

    pub fn layout(&self, id: &str) -> Option<&WorkspaceLayout> {
        self.layouts.iter().find(|l| l.id == id)
    }

    pub fn effective_kind(
        &self,
        layout: &WorkspaceLayout,
        leaf_id: &str,
        kind: PaneKind,
    ) -> PaneKind {
        if layout.builtin {
            self.preset_kinds
                .get(&layout.id)
                .and_then(|entries| entries.get(leaf_id))
                .copied()
                .unwrap_or(kind)
        } else {
            kind
        }
    }

    pub fn effective_symbol(
        &self,
        layout: &WorkspaceLayout,
        leaf_id: &str,
        symbol: Option<&str>,
        symbol_name: Option<&str>,
    ) -> Option<SymbolRef> {
        if layout.builtin {
            self.preset_symbols
                .get(&layout.id)
                .and_then(|entries| entries.get(leaf_id))
                .cloned()
        } else {
            symbol.map(|code| SymbolRef {
                code: code.to_string(),
                name: symbol_name.unwrap_or(code).to_string(),
            })
        }
    }

    pub fn active_leaves(&self) -> Vec<LeafInfo> {
        let layout = self.active_layout();
        let mut leaves = Vec::new();
        layout.root.each_leaf(&mut |id, kind, symbol, symbol_name| {
            let kind = self.effective_kind(layout, id, kind);
            let symbol = self.effective_symbol(layout, id, symbol, symbol_name);
            leaves.push(LeafInfo {
                id: id.to_string(),
                kind,
                symbol: symbol.as_ref().map(|s| s.code.clone()),
                symbol_name: symbol.map(|s| s.name),
            });
        });
        leaves
    }

    pub fn set_active(&mut self, id: String, cx: &mut Context<Self>) {
        if self.layouts.iter().any(|l| l.id == id) && self.active_id != id {
            self.active_id = id;
            self.maximized_pane = None;
            self.editing_id = None;
            self.save();
            cx.notify();
        }
    }

    pub fn clone_layout(&mut self, id: &str, cx: &mut Context<Self>) -> Option<String> {
        let source = self.layout(id)?.clone();
        let new_id = new_id("custom-layout");
        let name = format!("{} 副本", source.name);
        let layout = WorkspaceLayout {
            id: new_id.clone(),
            name,
            builtin: false,
            storage_id: format!("layout-{new_id}"),
            root: source.root,
        };
        self.layouts.push(layout);
        self.save();
        cx.notify();
        Some(new_id)
    }

    pub fn create_blank_layout(&mut self, cx: &mut Context<Self>) -> String {
        let id = new_id("custom-layout");
        let index = self.layouts.iter().filter(|l| !l.builtin).count() + 1;
        let layout = WorkspaceLayout {
            id: id.clone(),
            name: format!("自定义布局 {index}"),
            builtin: false,
            storage_id: format!("layout-{id}"),
            root: WorkspaceLayout::pane(&new_id("pane"), PaneKind::Chat),
        };
        self.layouts.push(layout);
        self.active_id = id.clone();
        self.editing_id = Some(id.clone());
        self.save();
        cx.notify();
        id
    }

    pub fn delete_layout(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(index) = self.layouts.iter().position(|l| l.id == id && !l.builtin) else {
            return;
        };
        self.layouts.remove(index);
        self.preset_kinds.remove(id);
        self.preset_symbols.remove(id);
        if self.active_id == id {
            self.active_id = "review".into();
        }
        if self.editing_id.as_deref() == Some(id) {
            self.editing_id = None;
        }
        self.save();
        cx.notify();
    }

    pub fn reset_preset(&mut self, id: &str, cx: &mut Context<Self>) {
        self.preset_kinds.remove(id);
        self.preset_symbols.remove(id);
        self.save();
        cx.notify();
    }

    pub fn rename_layout(&mut self, id: &str, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        if let Some(layout) = self.layouts.iter_mut().find(|l| l.id == id) {
            layout.name = name;
            self.save();
            cx.notify();
        }
    }

    pub fn start_editing(&mut self, id: &str, cx: &mut Context<Self>) -> Option<String> {
        let layout = self.layout(id)?.clone();
        let target_id = if layout.builtin {
            self.clone_layout(id, cx)?
        } else {
            layout.id
        };
        self.active_id = target_id.clone();
        self.editing_id = Some(target_id.clone());
        self.save();
        cx.notify();
        Some(target_id)
    }

    pub fn stop_editing(&mut self, cx: &mut Context<Self>) {
        if self.editing_id.take().is_some() {
            self.save();
            cx.notify();
        }
    }

    pub fn split_leaf(
        &mut self,
        layout_id: &str,
        leaf_id: &str,
        orientation: SplitOrientation,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let Some(layout) = self
            .layouts
            .iter_mut()
            .find(|l| l.id == layout_id && !l.builtin)
        else {
            return None;
        };
        let (kind, _, _) = layout.root.find_leaf(leaf_id)?;
        let _ = kind;
        let used: Vec<PaneKind> = {
            let mut kinds = Vec::new();
            layout.root.each_leaf(&mut |_, kind, _, _| kinds.push(kind));
            kinds
        };
        let new_kind = PaneKind::MARKET_KINDS
            .iter()
            .copied()
            .find(|kind| !used.contains(kind))
            .unwrap_or(PaneKind::Watchlist);
        let new_leaf_id = new_id("pane");
        let new_leaf = WorkspaceLayout::pane(&new_leaf_id, new_kind);
        let original = match layout.root.find_leaf(leaf_id) {
            Some(_) => {
                let mut leaf = None;
                extract_leaf(&layout.root, leaf_id, &mut leaf);
                leaf?
            }
            None => return None,
        };
        let split = LayoutNode::Split {
            id: new_id("split"),
            orientation,
            children: vec![original, new_leaf],
        };
        if !layout.root.replace_node(leaf_id, split) {
            return None;
        }
        self.save();
        cx.notify();
        Some(new_leaf_id)
    }

    pub fn remove_leaf(&mut self, layout_id: &str, leaf_id: &str, cx: &mut Context<Self>) {
        let Some(layout) = self
            .layouts
            .iter_mut()
            .find(|l| l.id == layout_id && !l.builtin)
        else {
            return;
        };
        if layout.root.count_leaves() <= 1 {
            return;
        }
        if let Some(root) = layout.root.remove_leaf(leaf_id) {
            layout.root = root;
            self.save();
            cx.notify();
        }
    }

    pub fn set_leaf_kind(
        &mut self,
        layout_id: &str,
        leaf_id: &str,
        kind: PaneKind,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = self.layouts.iter_mut().find(|l| l.id == layout_id) else {
            return;
        };
        if layout.builtin {
            self.preset_kinds
                .entry(layout_id.to_string())
                .or_default()
                .insert(leaf_id.to_string(), kind);
            if !kind.is_stock_pane() {
                if let Some(symbols) = self.preset_symbols.get_mut(layout_id) {
                    symbols.remove(leaf_id);
                }
            }
        } else if !layout.root.replace_leaf_kind(leaf_id, kind) {
            return;
        }
        self.save();
        cx.notify();
    }

    pub fn set_leaf_symbol(
        &mut self,
        layout_id: &str,
        leaf_id: &str,
        symbol: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = self.layouts.iter_mut().find(|l| l.id == layout_id) else {
            return;
        };
        if layout.builtin {
            match symbol {
                Some((code, name)) => {
                    self.preset_symbols
                        .entry(layout_id.to_string())
                        .or_default()
                        .insert(leaf_id.to_string(), SymbolRef { code, name });
                }
                None => {
                    if let Some(symbols) = self.preset_symbols.get_mut(layout_id) {
                        symbols.remove(leaf_id);
                    }
                }
            }
        } else {
            let (code, name) = match symbol {
                Some((code, name)) => (Some(code), Some(name)),
                None => (None, None),
            };
            if !layout.root.set_leaf_symbol(leaf_id, code, name) {
                return;
            }
        }
        self.save();
        cx.notify();
    }

    pub fn toggle_maximized(&mut self, pane_id: Option<String>, cx: &mut Context<Self>) {
        let next = match (self.maximized_pane.as_deref(), pane_id) {
            (Some(current), Some(target)) if current == target => None,
            (_, target) => target,
        };
        if self.maximized_pane != next {
            self.maximized_pane = next;
            cx.notify();
        }
    }

    pub fn set_active_pane(&mut self, pane_id: Option<String>, cx: &mut Context<Self>) {
        if self.active_pane != pane_id {
            self.active_pane = pane_id;
            cx.notify();
        }
    }

    pub fn group_sizes(&self, key: &str) -> Option<Vec<f32>> {
        self.desktop_sizes.get(key).cloned()
    }

    pub fn set_group_sizes(
        &mut self,
        key: String,
        sizes: Vec<f32>,
        persist: bool,
        cx: &mut Context<Self>,
    ) {
        self.desktop_sizes.insert(key, sizes);
        if persist {
            self.save();
            cx.notify();
        }
    }

    pub fn import_layouts_json(
        &mut self,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<usize, String> {
        let value: Value = serde_json::from_str(text).map_err(|e| format!("JSON 解析失败：{e}"))?;
        let items: Vec<Value> = if let Some(array) = value.as_array() {
            array.clone()
        } else if let Some(array) = value.get("layouts").and_then(Value::as_array) {
            array.clone()
        } else if value.get("root").is_some() || value.get("type").is_some() {
            vec![value.clone()]
        } else {
            return Err("没有可用的布局：缺少 root 字段，或节点格式不对".into());
        };
        if items.is_empty() {
            return Err("没有可导入的布局".into());
        }
        let custom_count = self.layouts.iter().filter(|l| !l.builtin).count();
        if custom_count + items.len() > 50 {
            return Err("自定义布局最多 50 个".into());
        }
        let mut imported = Vec::new();
        for item in items {
            let Some(record) = item.as_object() else {
                continue;
            };
            let (root, name) =
                if let Some(root) = record.get("root").and_then(|v| LayoutNode::sanitize(v, 0)) {
                    let name = record
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("导入的布局")
                        .to_string();
                    (root, name)
                } else if let Some(root) = LayoutNode::sanitize(&item, 0) {
                    (root, "导入的布局".to_string())
                } else {
                    continue;
                };
            let id = new_id("custom-layout");
            imported.push(WorkspaceLayout {
                id: id.clone(),
                name,
                builtin: false,
                storage_id: format!("layout-{id}"),
                root,
            });
        }
        if imported.is_empty() {
            return Err("没有合法的布局".into());
        }
        let count = imported.len();
        let last_id = imported.last().map(|l| l.id.clone());
        self.layouts.extend(imported);
        if let Some(id) = last_id {
            self.active_id = id;
        }
        self.save();
        cx.notify();
        Ok(count)
    }

    pub fn export_layouts_json(&self, all_custom: bool) -> String {
        let targets: Vec<&WorkspaceLayout> = if all_custom {
            self.layouts.iter().filter(|l| !l.builtin).collect()
        } else {
            vec![self.active_layout()]
        };
        let layouts: Vec<Value> = targets
            .into_iter()
            .filter_map(|layout| {
                Some(json!({
                    "name": layout.name,
                    "root": serde_json::to_value(&layout.root).ok()?,
                }))
            })
            .collect();
        serde_json::to_string_pretty(&json!({
            "app": "openatrading",
            "kind": "workspace-layouts",
            "version": 1,
            "exportedAt": chrono::Utc::now().to_rfc3339(),
            "layouts": layouts,
        }))
        .unwrap_or_else(|_| "{}".to_string())
    }
}

fn extract_leaf(node: &LayoutNode, leaf_id: &str, out: &mut Option<LayoutNode>) {
    if out.is_some() {
        return;
    }
    match node {
        LayoutNode::Pane { id, .. } => {
            if id == leaf_id {
                *out = Some(node.clone());
            }
        }
        LayoutNode::Split { children, .. } => {
            for child in children {
                extract_leaf(child, leaf_id, out);
            }
        }
    }
}

impl Default for LayoutModel {
    fn default() -> Self {
        Self {
            layouts: preset_layouts(),
            active_id: "review".into(),
            preset_kinds: HashMap::new(),
            preset_symbols: HashMap::new(),
            desktop_sizes: HashMap::new(),
            editing_id: None,
            maximized_pane: None,
            active_pane: None,
        }
    }
}

// ── 布局快捷键（机器本地） ────────────────────────────────────────────────

/// 布局自定义快捷键：`布局 id → 组合键`。
///
/// `Some(combo)` 是用户改过的快捷键；`None` 表示用户主动清空（这个布局没有
/// 快捷键）；没有条目则沿用默认的第 n 个布局 `⌘n`（非 macOS 为 `⌃n`）。
pub struct ShortcutModel {
    pub combos: HashMap<String, Option<String>>,
    pub recording: Option<String>,
    pub recording_error: Option<String>,
}

impl ShortcutModel {
    fn path() -> PathBuf {
        openatrading_core::atrading_home().join("desktop-layout-shortcuts.json")
    }

    pub fn load() -> Self {
        let mut combos = HashMap::new();
        if let Ok(raw) = std::fs::read_to_string(Self::path()) {
            if let Ok(value) = serde_json::from_str::<Value>(&raw) {
                if let Some(map) = value.as_object() {
                    for (id, entry) in map {
                        if entry.is_null() {
                            combos.insert(id.clone(), None);
                        } else if let Some(text) = entry.as_str() {
                            combos.insert(id.clone(), Some(text.to_string()));
                        }
                    }
                }
            }
        }
        Self {
            combos,
            recording: None,
            recording_error: None,
        }
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(&self.combos) {
            let _ = std::fs::write(path, text);
        }
    }

    pub fn default_combo(index: usize, mac: bool) -> Option<String> {
        if index >= 9 {
            return None;
        }
        let primary = if mac { "Meta" } else { "Ctrl" };
        Some(format!("{primary}+{}", index + 1))
    }

    pub fn combo_for(&self, layout_id: &str, index: usize, mac: bool) -> Option<String> {
        match self.combos.get(layout_id) {
            Some(entry) => entry.clone(),
            None => Self::default_combo(index, mac),
        }
    }

    pub fn is_custom(&self, layout_id: &str) -> bool {
        self.combos.contains_key(layout_id)
    }

    pub fn start_recording(&mut self, layout_id: String, cx: &mut Context<Self>) {
        self.recording = Some(layout_id);
        self.recording_error = None;
        cx.notify();
    }

    pub fn reset_combo(&mut self, layout_id: &str, cx: &mut Context<Self>) {
        self.combos.remove(layout_id);
        self.recording_error = None;
        self.save();
        cx.notify();
    }

    pub fn set_combo(&mut self, layout_id: &str, combo: Option<String>, cx: &mut Context<Self>) {
        self.combos.insert(layout_id.to_string(), combo);
        self.save();
        cx.notify();
    }

    pub fn cancel_recording(&mut self, cx: &mut Context<Self>) {
        self.recording = None;
        self.recording_error = None;
        cx.notify();
    }

    /// 录制期间独占键盘：返回 true 表示这次按键已消费。
    pub fn handle_recording_key(
        &mut self,
        keystroke: &Keystroke,
        layouts: &[(String, String)],
        mac: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(layout_id) = self.recording.clone() else {
            return false;
        };
        let key = keystroke.key.to_lowercase();
        if keystroke.is_modifier_key()
            || matches!(
                key.as_str(),
                "shift" | "control" | "alt" | "platform" | "function" | "capslock"
            )
        {
            return true;
        }
        if key == "escape" {
            self.cancel_recording(cx);
            return true;
        }
        if key == "backspace" || key == "delete" {
            self.combos.insert(layout_id, None);
            self.recording = None;
            self.recording_error = None;
            self.save();
            cx.notify();
            return true;
        }
        match validate_recorded_combo(keystroke) {
            Err(reason) => {
                self.recording_error = Some(reason);
                cx.notify();
                true
            }
            Ok(combo) => {
                for (index, (id, name)) in layouts.iter().enumerate() {
                    if id != &layout_id
                        && self.combo_for(id, index, mac).as_deref() == Some(combo.as_str())
                    {
                        self.recording_error = Some(format!("已经给了「{name}」"));
                        cx.notify();
                        return true;
                    }
                }
                self.combos.insert(layout_id, Some(combo));
                self.recording = None;
                self.recording_error = None;
                self.save();
                cx.notify();
                true
            }
        }
    }
}

/// 把按键转成规范组合键字符串（`Meta+Shift+K`）。没有 ⌘/⌃ 时返回 `None`。
pub fn canonical_combo(keystroke: &Keystroke) -> Option<String> {
    if keystroke.is_modifier_key() {
        return None;
    }
    if !keystroke.modifiers.platform && !keystroke.modifiers.control {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    if keystroke.modifiers.control {
        parts.push("Ctrl");
    }
    if keystroke.modifiers.platform {
        parts.push("Meta");
    }
    if keystroke.modifiers.alt {
        parts.push("Alt");
    }
    if keystroke.modifiers.shift {
        parts.push("Shift");
    }
    let key = key_token(&keystroke.key);
    if key.is_empty() {
        return None;
    }
    parts.push(&key);
    Some(parts.join("+"))
}

fn key_token(key: &str) -> String {
    let lower = key.to_lowercase();
    match lower.as_str() {
        "enter" => "Enter".into(),
        "tab" => "Tab".into(),
        "space" | " " => "Space".into(),
        "backspace" => "Backspace".into(),
        "delete" => "Delete".into(),
        "escape" => "Escape".into(),
        "up" | "arrowup" => "Up".into(),
        "down" | "arrowdown" => "Down".into(),
        "left" | "arrowleft" => "Left".into(),
        "right" | "arrowright" => "Right".into(),
        "comma" | "," => ",".into(),
        "period" | "." => ".".into(),
        "minus" | "-" => "-".into(),
        "equal" | "=" => "=".into(),
        "slash" | "/" => "/".into(),
        "semicolon" | ";" => ";".into(),
        "quote" | "'" => "'".into(),
        "bracketleft" | "[" => "[".into(),
        "bracketright" | "]" => "]".into(),
        "backslash" | "\\" => "\\".into(),
        "backquote" | "`" => "`".into(),
        _ => {
            if key.chars().count() == 1 {
                key.to_uppercase()
            } else {
                key.trim_start_matches("Key").to_uppercase()
            }
        }
    }
}

fn validate_recorded_combo(keystroke: &Keystroke) -> Result<String, String> {
    if !keystroke.modifiers.platform && !keystroke.modifiers.control {
        return Err("快捷键需要带 ⌘ 或 ⌃".into());
    }
    let Some(combo) = canonical_combo(keystroke) else {
        return Err("需要再按一个字母或数字".into());
    };
    let reserved = match keystroke.key.to_lowercase().as_str() {
        "," => Some("⌘, 是打开设置的快捷键"),
        "e" => Some("⌘E 是编辑当前布局的快捷键"),
        "s" => Some("⌘S 是保存布局的快捷键"),
        "enter" => Some("⌘↵ 是放大当前格的快捷键"),
        _ => None,
    };
    if let Some(reason) = reserved {
        let only_primary = (keystroke.modifiers.platform ^ keystroke.modifiers.control)
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.shift;
        if only_primary {
            return Err(reason.to_string());
        }
    }
    Ok(combo)
}

/// `Meta+Shift+3` → `⌘⇧3`。
pub fn format_combo(combo: &str) -> String {
    let mut out = String::new();
    let parts: Vec<&str> = combo.split('+').collect();
    for (index, part) in parts.iter().enumerate() {
        if index + 1 == parts.len() {
            let label = match *part {
                "Enter" => "↵",
                "Tab" => "⇥",
                "Space" => "Space",
                "Up" => "↑",
                "Down" => "↓",
                "Left" => "←",
                "Right" => "→",
                other => other,
            };
            out.push_str(label);
        } else {
            out.push_str(match *part {
                "Ctrl" => "⌃",
                "Meta" => "⌘",
                "Alt" => "⌥",
                "Shift" => "⇧",
                other => other,
            });
        }
    }
    out
}
