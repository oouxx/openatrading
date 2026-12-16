import { useState, type ReactNode } from "react"
import { Button } from "@/components/ui/button"
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover"
import { StockSearchBox } from "@/components/StockSearchBox"
import { cn } from "@/lib/utils"
import type { ActiveStock } from "@/stores/activeStockStore"

/**
 * 看盘格的表头：这一格正在看的标的，点名称换票。
 *
 * 「五档行情」「下单」「关键指标」「所属板块」共用这一份。标的由各自的
 * `usePaneStock` 给（跟随中的格子读工作区标的，解绑的格子读自己的固定值），
 * 表头只负责显示和换票。
 *
 * 表头里只留名称：代码和换票按钮都是多余的一行像素——格子经常只有 300px 宽，
 * 而右上角已经浮着跟随/换内容/放大三颗按钮，再塞一颗搜索图标必然和它们叠在一起。
 * 名称本身就是换票入口（`Popover` 触发器），hover 有底色，是这里唯一不占额外宽度的做法。
 */
export function ActiveStockHeader({
  stock,
  onPick,
  trailing,
}: {
  stock: ActiveStock | null
  onPick: (code: string, name: string) => void
  /** 右边跟在同一行里的格子级控件（如下单格的买/卖切换、角色选择） */
  trailing?: ReactNode
}) {
  const [picking, setPicking] = useState(false)

  return (
    <header className="border-hairline flex h-9 min-w-0 shrink-0 items-center gap-2 border-b px-2">
      <Popover open={picking} onOpenChange={setPicking}>
        <PopoverTrigger asChild>
          <Button
            variant="ghost"
            size="xs"
            title="换股票"
            aria-label={stock ? `换股票，当前 ${stock.name}` : "选一只股票"}
            className={cn(
              "text-caption hover:bg-hover min-w-0 shrink justify-start px-1 font-medium",
              stock ? "text-primary" : "text-tertiary"
            )}
          >
            <span className="min-w-0 truncate">{stock ? stock.name : "未选股票"}</span>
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
      {trailing && <div className="ml-auto flex shrink-0 items-center gap-1.5">{trailing}</div>}
    </header>
  )
}
