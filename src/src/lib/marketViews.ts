import {
  Banknote,
  BarChart3,
  CirclePlay,
  Clock,
  Gauge,
  Landmark,
  Layers,
  ListOrdered,
  Rss,
  TrendingUp,
  Trophy,
} from "lucide-react"
import type { RightPanelView } from "@/stores/rightPanelStore"

/** 行情视图的标签与图标，供右侧面板与行情格选择器共用。 */
export interface MarketViewMeta {
  id: RightPanelView
  label: string
  icon: typeof TrendingUp
}

export const MARKET_VIEWS: MarketViewMeta[] = [
  { id: "strong-stocks", label: "强势股", icon: TrendingUp },
  { id: "promotion", label: "晋级分析", icon: Layers },
  { id: "plate-ranking", label: "板块排行", icon: ListOrdered },
  { id: "board-fund-flow", label: "板块资金", icon: Landmark },
  { id: "stock-ranking", label: "个股排行", icon: BarChart3 },
  { id: "stock-fund-flow", label: "个股资金", icon: Banknote },
  { id: "dragon-tiger", label: "龙虎榜", icon: Trophy },
  { id: "timeline", label: "时间线", icon: Clock },
  { id: "sentiment-chip", label: "情绪筹码", icon: Gauge },
  { id: "news", label: "资讯", icon: Rss },
  { id: "replay", label: "行情回放", icon: CirclePlay },
]

/** 按 id 直接查图标，避免在渲染期动态创建组件。 */
export const MARKET_VIEW_ICONS: Record<string, typeof TrendingUp> = Object.fromEntries(
  MARKET_VIEWS.map((item) => [item.id, item.icon])
)

export function marketViewLabel(view: RightPanelView): string {
  return MARKET_VIEWS.find((item) => item.id === view)?.label ?? view
}
