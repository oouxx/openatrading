import type { ReactNode } from "react"
import {
  ArrowLeftRight,
  Boxes,
  CandlestickChart,
  Gauge,
  Layers,
  MessageSquare,
  PanelRight,
  Star,
  Wallet,
} from "lucide-react"
import { RolePane, WatchlistPane } from "@/components/EmbeddedPages"
import MarketPane from "@/components/MarketPane"
import StockDetailPane from "@/components/StockDetailPane"
import { QuoteMetricsPane, SectorsPane } from "@/components/StockInfoPanes"
import { OrderBookPane, TradePane } from "@/components/TradePanes"
import {
  MARKET_PANE_KINDS,
  PANE_KINDS,
  resolvePaneKind,
  type MarketPaneKind,
  type PaneKind,
  type PaneLeaf,
  type WorkspaceLayout,
} from "@/lib/layoutTypes"
import { MARKET_VIEW_ICONS } from "@/lib/marketViews"

/** 面板类型注册表：新增可放进网格的内容时，只需在这里注册（并在 layoutTypes 补类型与尺寸）。 */
export interface PaneRenderContext {
  /** 对话面板内容由 AppShell 提供。 */
  chat: ReactNode
  layout: WorkspaceLayout
  presetKinds: Record<string, Record<string, PaneKind>>
}

interface PaneDefinition {
  icon: typeof MessageSquare
  /** 自己就是 Panel，LayoutNodeView 不再外包一层。 */
  selfPanel?: boolean
  render?: (leaf: PaneLeaf, ctx: PaneRenderContext) => ReactNode
}

/** 行情视图各自作为独立面板类型。 */
const MARKET_DEFINITIONS = Object.fromEntries(
  MARKET_PANE_KINDS.map((kind) => [
    kind,
    {
      icon: MARKET_VIEW_ICONS[kind] ?? MessageSquare,
      render: (leaf: PaneLeaf, ctx: PaneRenderContext) => (
        <MarketPane leafId={leaf.id} kind={resolvedMarketKind(leaf, ctx)} />
      ),
    },
  ])
) as Record<MarketPaneKind, PaneDefinition>

/** 内置布局里被换过内容的格子，按覆盖表解析实际类型。 */
function resolvedMarketKind(leaf: PaneLeaf, ctx: PaneRenderContext): MarketPaneKind {
  const effective = resolvePaneKind(ctx.layout, leaf, ctx.presetKinds)
  return (MARKET_PANE_KINDS as readonly string[]).includes(effective)
    ? (effective as MarketPaneKind)
    : "strong-stocks"
}

/** 看盘格的公共入参；解绑固定值由 usePaneStock 从自定义叶子和覆盖表取舍。 */
function stockPaneProps(leaf: PaneLeaf, ctx: PaneRenderContext) {
  return {
    leafId: leaf.id,
    layoutId: ctx.layout.id,
    symbol: leaf.symbol,
    symbolName: leaf.symbolName,
  }
}

export const PANE_DEFINITIONS: Record<PaneKind, PaneDefinition> = {
  ...MARKET_DEFINITIONS,
  chat: {
    icon: MessageSquare,
    render: (_leaf, ctx) => ctx.chat,
  },
  detail: {
    icon: CandlestickChart,
    render: (leaf, ctx) => (
      <StockDetailPane
        leafId={leaf.id}
        layoutId={ctx.layout.id}
        symbol={leaf.symbol}
        symbolName={leaf.symbolName}
      />
    ),
  },
  "market-tabs": {
    icon: PanelRight,
    selfPanel: true,
  },
  watchlist: {
    icon: Star,
    render: (leaf, ctx) => <WatchlistPane leafId={leaf.id} layoutId={ctx.layout.id} />,
  },
  roles: {
    icon: Wallet,
    render: () => <RolePane />,
  },
  orderbook: {
    icon: Layers,
    render: (leaf, ctx) => <OrderBookPane {...stockPaneProps(leaf, ctx)} />,
  },
  trade: {
    icon: ArrowLeftRight,
    render: (leaf, ctx) => <TradePane {...stockPaneProps(leaf, ctx)} />,
  },
  metrics: {
    icon: Gauge,
    render: (leaf, ctx) => <QuoteMetricsPane {...stockPaneProps(leaf, ctx)} />,
  },
  sectors: {
    icon: Boxes,
    render: (leaf, ctx) => <SectorsPane {...stockPaneProps(leaf, ctx)} />,
  },
}

/** 下拉里可切换的类型；`chat` 每个布局最多一条，由选择器禁用重复项。 */
export const SWITCHABLE_PANE_KINDS: readonly PaneKind[] = PANE_KINDS.filter(
  (kind) => kind !== "market-tabs"
)

export function paneIcon(kind: PaneKind): typeof MessageSquare {
  return PANE_DEFINITIONS[kind].icon
}

/** 类型到图标的映射；渲染期直接查表，避免把函数返回值当作组件。 */
export const PANE_ICONS: Record<PaneKind, typeof MessageSquare> = Object.fromEntries(
  PANE_KINDS.map((kind) => [kind, PANE_DEFINITIONS[kind].icon])
) as Record<PaneKind, typeof MessageSquare>

/** 渲染一格内容；selfPanel 类型由 LayoutNodeView 处理，这里返回 null。 */
export function renderWorkspacePane(leaf: PaneLeaf, ctx: PaneRenderContext): ReactNode {
  const kind = resolvePaneKind(ctx.layout, leaf, ctx.presetKinds)
  const definition = PANE_DEFINITIONS[kind] ?? PANE_DEFINITIONS[leaf.kind]
  return definition.render ? definition.render(leaf, ctx) : null
}
