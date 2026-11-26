import { useState } from "react"
import { Search } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover"
import { StockSearchBox } from "@/components/StockSearchBox"
import type { ActiveStock } from "@/stores/activeStockStore"

/**
 * 看盘格的表头：这一格正在看的标的（名称 + 代码）+ 右侧换票入口。
 *
 * 「五档行情」「下单」「关键指标」「所属板块」共用这一份。标的由各自的
 * `usePaneStock` 给（跟随中的格子读工作区标的，解绑的格子读自己的固定值），
 * 表头只负责显示和换票。
 *
 * 换票是一枚图标 + Popover，不是常驻搜索框：这些格子经常只有 300px 宽，
 * 一个 144px 的输入框会把股票名和代码挤成省略号，而换票是低频动作。
 *
 * 图标跟在代码后面而不是靠最右：格子右上角是跟随着换内容/放大三颗浮动按钮的地盘
 * （见 `PaneCornerActions`），表头右端留白才是那里唯一正确的用法。
 */
export function ActiveStockHeader({
  stock,
  onPick,
}: {
  stock: ActiveStock | null
  onPick: (code: string, name: string) => void
}) {
  const [picking, setPicking] = useState(false)

  return (
    <header className="border-hairline flex h-9 shrink-0 items-center gap-2 border-b px-2">
      {stock ? (
        <span className="flex min-w-0 items-baseline gap-1.5">
          <span className="text-primary text-caption truncate font-medium">{stock.name}</span>
          <span className="text-tertiary font-number text-caption truncate">
            {stock.code.replace(/^[a-z]+/i, "")}
          </span>
        </span>
      ) : (
        <span className="text-tertiary text-caption">未选股票</span>
      )}
      <Popover open={picking} onOpenChange={setPicking}>
        <PopoverTrigger asChild>
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label="换股票"
            title="换股票"
            className="text-tertiary hover:text-primary shrink-0"
          >
            <Search />
          </Button>
        </PopoverTrigger>
        {/* 外框透明：输入框自带底色和描边，弹层只负责挂住它和下面的候选列表 */}
        <PopoverContent
          align="start"
          sideOffset={6}
          className="w-64 border-0 bg-transparent p-0 shadow-none ring-0"
        >
          <StockSearchBox
            autoFocus
            className="w-full"
            placeholder="换股票…"
            ariaLabel="搜索要查看的股票"
            excludeIndexes
            onPick={(code, name) => {
              onPick(code, name)
              setPicking(false)
            }}
          />
        </PopoverContent>
      </Popover>
    </header>
  )
}
