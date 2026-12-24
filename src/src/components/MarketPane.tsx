import MarketView from "@/components/MarketView"
import { PaneNavProvider } from "@/components/PaneNav"
import { MARKET_VIEW_ICONS } from "@/lib/marketViews"
import { PANE_KIND_LABELS } from "@/stores/layoutStore"
import type { MarketPaneKind } from "@/stores/layoutStore"

/** 行情格：表头只显示当前榜名，切换面板统一走右上角 PaneKindSwitcher。 */
export default function MarketPane({ leafId, kind }: { leafId: string; kind: MarketPaneKind }) {
  const Icon = MARKET_VIEW_ICONS[kind] ?? MARKET_VIEW_ICONS["strong-stocks"]
  const title = PANE_KIND_LABELS[kind] ?? kind

  return (
    <PaneNavProvider leafId={leafId}>
      <div className="bg-surface @container flex h-full min-w-0 flex-col overflow-hidden">
        <header className="border-hairline flex h-9 shrink-0 items-center gap-1 border-b px-1.5">
          {/* 这一格看哪个榜：只做**展示**。换内容统一走右上角那颗（14 种面板同一套
              控件、同一个位置），表头这里不再放第二个下拉——否则行情格有两个入口，
              别的格子又只能去角落，位置不一致。 */}
          <span className="flex min-w-0 items-center gap-1.5 px-1">
            <Icon className="text-tertiary size-3.5 shrink-0" />
            <span className="text-caption text-primary truncate font-medium">{title}</span>
          </span>
        </header>

        <div className="relative min-h-0 flex-1 overflow-y-auto">
          <MarketView view={kind} boundary="MarketPane" />
        </div>
      </div>
    </PaneNavProvider>
  )
}
