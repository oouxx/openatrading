import type { DragonTigerDetailItem } from "@/hooks/query/useDragonTiger"
import type { PlateLeaderStocks } from "@/hooks/query/usePlateRanking"
import type { RightPanelView } from "@/stores/rightPanelStore"
import { MARKET_VIEWS, marketViewLabel } from "@/lib/marketViews"

/** 工作区布局的纯数据类型与常量；面板渲染与图标见 `lib/paneRegistry.tsx`。 */

/** 每个行情视图都是独立面板类型。 */
export type MarketPaneKind = RightPanelView

/** 顺序沿用右栏 tab 的顺序。 */
export const MARKET_PANE_KINDS: readonly MarketPaneKind[] = MARKET_VIEWS.map((view) => view.id)

export type GeneralPaneKind =
  | "chat"
  | "detail"
  | "market-tabs"
  | "watchlist"
  | "roles"
  | "orderbook"
  | "trade"
  | "metrics"
  | "sectors"

export type PaneKind = GeneralPaneKind | MarketPaneKind

export function isMarketPaneKind(kind: PaneKind): kind is MarketPaneKind {
  return (MARKET_PANE_KINDS as readonly string[]).includes(kind)
}

/** 面板选择器中的展示顺序。 */
export const PANE_KINDS: readonly PaneKind[] = [
  "chat",
  "detail",
  "market-tabs",
  ...MARKET_PANE_KINDS,
  "watchlist",
  "roles",
  "orderbook",
  "trade",
  "metrics",
  "sectors",
]

/** 可新建的通用面板；`market-tabs` 只兼容旧布局，不再提供新建入口。 */
export const GENERAL_PANE_KINDS: readonly GeneralPaneKind[] = [
  "chat",
  "detail",
  "watchlist",
  "roles",
  "orderbook",
  "trade",
  "metrics",
  "sectors",
]

export const PANE_KIND_LABELS: Record<string, string> = {
  chat: "对话",
  detail: "个股详情",
  "market-tabs": "行情面板",
  watchlist: "自选",
  roles: "模拟盘",
  orderbook: "五档行情",
  trade: "下单",
  metrics: "关键指标",
  sectors: "所属板块",
  ...Object.fromEntries(MARKET_PANE_KINDS.map((kind) => [kind, marketViewLabel(kind)])),
}

/** 显示「跟随 / 解绑」开关的看盘格：正文跟随工作区当前标的，可解绑固定。 */
export const FOLLOW_PANE_KINDS: ReadonlySet<PaneKind> = new Set<PaneKind>([
  "detail",
  "orderbook",
  "trade",
  "metrics",
  "sectors",
])

export function isFollowPaneKind(kind: PaneKind): boolean {
  return FOLLOW_PANE_KINDS.has(kind)
}

/** `market-tabs` 折叠态是竖条，只允许左右分割。 */
export const PANE_HORIZONTAL_ONLY: ReadonlySet<PaneKind> = new Set<PaneKind>(["market-tabs"])

export interface PaneSizing {
  minSize: number
  defaultSize: number
}

const GENERIC_SIZING: Record<GeneralPaneKind, PaneSizing> = {
  chat: { minSize: 320, defaultSize: 420 },
  detail: { minSize: 320, defaultSize: 480 },
  "market-tabs": { minSize: 300, defaultSize: 400 },
  watchlist: { minSize: 280, defaultSize: 340 },
  roles: { minSize: 380, defaultSize: 560 },
  orderbook: { minSize: 220, defaultSize: 300 },
  trade: { minSize: 300, defaultSize: 360 },
  metrics: { minSize: 200, defaultSize: 280 },
  sectors: { minSize: 240, defaultSize: 320 },
}

export function paneSizing(kind: PaneKind): PaneSizing {
  return isMarketPaneKind(kind) ? { minSize: 240, defaultSize: 420 } : GENERIC_SIZING[kind]
}

/** 面板内打开的子页面（板块详情 / 龙虎榜个股详情）。 */
export interface PlateDetailTarget {
  plate_code: string
  plate_name: string
  pcp: number
  /** 列表里已拿到的领涨股，详情页直接复用。 */
  top_n_stocks?: PlateLeaderStocks
}

export type DragonDetailTarget = DragonTigerDetailItem

export type PaneDetail =
  | { type: "plate"; plate: PlateDetailTarget }
  | { type: "dragon"; item: DragonDetailTarget }

export type SplitOrientation = "horizontal" | "vertical"

export interface PaneLeaf {
  id: string
  type: "pane"
  kind: PaneKind
  /** 解绑后固定的股票代码；为空时跟随工作区当前标的。 */
  symbol?: string
  /** 股票名，用于标题与自选。 */
  symbolName?: string
}

export interface SplitNode {
  id: string
  type: "split"

  orientation: SplitOrientation
  children: LayoutNode[]
}

export type LayoutNode = PaneLeaf | SplitNode

export interface WorkspaceLayout {
  id: string
  name: string
  /** 内置布局结构只读，只能更换格内内容；修改结构需先克隆。 */
  builtin: boolean
  /** 面板尺寸的本机存储 key；内置布局沿用旧 key。 */
  storageId: string
  root: LayoutNode
}

export function countLeaves(node: LayoutNode): number {
  return node.type === "pane"
    ? 1
    : node.children.reduce((sum, child) => sum + countLeaves(child), 0)
}

export function findLeaf(node: LayoutNode, id: string): PaneLeaf | null {
  if (node.type === "pane") return node.id === id ? node : null
  for (const child of node.children) {
    const found = findLeaf(child, id)
    if (found) return found
  }
  return null
}

export function eachLeaf(node: LayoutNode, visit: (leaf: PaneLeaf) => void) {
  if (node.type === "pane") {
    visit(node)
    return
  }
  node.children.forEach((child) => eachLeaf(child, visit))
}

/** 当前布局里出现过的面板类型，用于隐藏侧栏里重复的入口。 */
export function paneKinds(node: LayoutNode): Set<PaneKind> {
  const kinds = new Set<PaneKind>()
  eachLeaf(node, (leaf) => kinds.add(leaf.kind))
  return kinds
}

/** 解析格子最终展示的类型：内置布局优先读 presetKinds 覆盖。 */
export function resolvePaneKind(
  layout: WorkspaceLayout,
  leaf: PaneLeaf,
  presetKinds: Record<string, Record<string, PaneKind>>
): PaneKind {
  if (!layout.builtin) return leaf.kind
  return presetKinds[layout.id]?.[leaf.id] ?? leaf.kind
}
