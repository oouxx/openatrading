import { cn } from "@/lib/utils"
import { formatCompactNumber } from "@/lib/format"
import type { FundFlowDay } from "@/hooks/query/useFundFlow"

/**
 * 近 N 日主力净额柱状图。
 *
 * 用 div 而不是图表库：这里的语义只有"正负 + 相对大小"，一条零轴、两种颜色
 * 就够了，上 lightweight-charts 反而要多养一份主题配置。
 */
export default function FundFlowBars({
  days,
  height = 96,
  className,
}: {
  days: FundFlowDay[]
  height?: number
  className?: string
}) {
  if (days.length === 0) {
    return <div className="text-caption text-tertiary py-6 text-center">暂无资金流数据</div>
  }
  const values = days.map((day) => day.main_net ?? 0)
  const maxAbs = Math.max(...values.map(Math.abs), 1)
  const half = height / 2

  return (
    <div className={cn("space-y-1.5", className)}>
      <div className="relative flex items-stretch gap-0.5" style={{ height }}>
        <div className="bg-hairline absolute inset-x-0 top-1/2 h-px" />
        {days.map((day) => {
          const value = day.main_net ?? 0
          const barHeight = Math.max((Math.abs(value) / maxAbs) * (half - 2), 1)
          return (
            <div key={day.date} className="relative flex-1">
              <div
                title={`${day.date} 主力 ${formatCompactNumber(value)}`}
                className={cn(
                  "absolute inset-x-0 rounded-sm",
                  value >= 0 ? "bg-up/70" : "bg-down/70"
                )}
                style={
                  value >= 0
                    ? { bottom: "50%", height: barHeight }
                    : { top: "50%", height: barHeight }
                }
              />
            </div>
          )
        })}
      </div>
      <div className="text-caption text-tertiary font-number flex justify-between">
        <span>{days[0]?.date.slice(5)}</span>
        <span>峰值 {formatCompactNumber(maxAbs)}</span>
        <span>{days[days.length - 1]?.date.slice(5)}</span>
      </div>
    </div>
  )
}
