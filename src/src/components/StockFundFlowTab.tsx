import { useState } from "react"
import { ArrowDownRight, ArrowUpRight, ChevronLeft, RefreshCw } from "lucide-react"

import { Button } from "@/components/ui/button"
import { DataEmpty, DataError, DataLoading, DataStale } from "@/components/data-state"
import FundFlowBars from "@/components/FundFlowBars"
import {
  useStockFundFlow,
  useStockFundFlowDetail,
  type FundFlowDay,
  type FundFlowOrder,
  type StockFundFlowRow,
} from "@/hooks/query/useFundFlow"
import { formatCompactNumber, formatPct, pctClass } from "@/lib/format"
import { cn } from "@/lib/utils"
import { usePaneNav } from "@/components/paneNavContext"

const ORDERS: { id: FundFlowOrder; label: string }[] = [
  { id: "inflow", label: "净流入" },
  { id: "outflow", label: "净流出" },
]

const LIST_LIMIT = 30

function updatedText(timestamp: number | undefined): string {
  if (!timestamp) return ""
  return new Date(timestamp * 1000).toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  })
}

function netText(value: number | null | undefined): string {
  return value == null || !Number.isFinite(value) ? "—" : formatCompactNumber(value)
}

function ratioText(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return "—"
  return `${value >= 0 ? "+" : ""}${value.toFixed(2)}%`
}

/** 个股资金流：全市场主力净流入/流出榜 + 单票近 20 日四档拆解。 */
export default function StockFundFlowTab() {
  const [order, setOrder] = useState<FundFlowOrder>("inflow")
  const [selected, setSelected] = useState<StockFundFlowRow | null>(null)
  const query = useStockFundFlow(order, LIST_LIMIT)

  if (selected) {
    return <StockFundFlowDetail row={selected} onBack={() => setSelected(null)} />
  }

  const rows = query.data?.items ?? []

  return (
    <div className="@container space-y-3 p-4 @2xl:p-6">
      <div className="flex items-center justify-between gap-3">
        <div className="bg-hover border-hairline inline-flex rounded-md border p-0.5">
          {ORDERS.map((item) => {
            const active = order === item.id
            const Icon = item.id === "inflow" ? ArrowUpRight : ArrowDownRight
            return (
              <button
                key={item.id}
                type="button"
                aria-pressed={active}
                onClick={() => setOrder(item.id)}
                className={cn(
                  "text-caption focus-visible:ring-brand/40 flex h-7 items-center gap-1 rounded-sm px-2.5 transition-colors outline-none focus-visible:ring-2",
                  active
                    ? "bg-surface text-primary shadow-card"
                    : "text-tertiary hover:text-secondary"
                )}
              >
                <Icon className={cn("size-3.5", item.id === "inflow" ? "text-up" : "text-down")} />
                {item.label}
              </button>
            )
          })}
        </div>
        <div className="flex items-center gap-1.5">
          {query.data?.stale && <DataStale />}
          <span className="text-caption text-tertiary font-number">
            {query.data?.generated_at ? `${updatedText(query.data.generated_at)} 更新` : ""}
          </span>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="刷新个股资金流"
            title="刷新"
            disabled={query.isFetching}
            onClick={() => void query.refetch()}
          >
            <RefreshCw className={cn("size-3.5", query.isFetching && "animate-spin")} />
          </Button>
        </div>
      </div>

      {query.isPending && rows.length === 0 ? (
        <DataLoading label="加载个股资金流…" size="table" rows={6} />
      ) : query.error ? (
        <DataError
          title="个股资金流获取失败"
          description={query.error.message}
          onRetry={() => void query.refetch()}
        />
      ) : rows.length === 0 ? (
        <DataEmpty size="table" title="暂无数据" description="当前方向下没有可展示的个股" />
      ) : (
        <div className="bg-surface border-hairline overflow-hidden rounded-lg border">
          <div className="overflow-x-auto">
            <table className="data-table">
              <thead>
                <tr>
                  <th>#</th>
                  <th>代码</th>
                  <th>名称</th>
                  <th className="num">涨跌幅</th>
                  <th className="num">主力净额</th>
                  <th className="num">净占比</th>
                  <th className="num hidden @xl:table-cell">超大单</th>
                  <th className="num hidden @xl:table-cell">大单</th>
                  <th className="num hidden @2xl:table-cell">中单</th>
                  <th className="num hidden @2xl:table-cell">小单</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((row, index) => (
                  <tr
                    key={row.symbol}
                    className="cursor-pointer"
                    onClick={() => setSelected(row)}
                  >
                    <td className="text-tertiary font-number w-8">{index + 1}</td>
                    <td className="text-secondary font-number">{row.code}</td>
                    <td className="text-primary max-w-28 truncate">{row.name}</td>
                    <td className={cn("num font-medium", pctClass(row.change_percent))}>
                      {row.change_percent != null ? formatPct(row.change_percent) : "—"}
                    </td>
                    <td className={cn("num font-medium", pctClass(row.main_net))}>
                      {netText(row.main_net)}
                    </td>
                    <td className={cn("num", pctClass(row.main_net_ratio))}>
                      {ratioText(row.main_net_ratio)}
                    </td>
                    <td className={cn("num hidden @xl:table-cell", pctClass(row.super_large_net))}>
                      {netText(row.super_large_net)}
                    </td>
                    <td className={cn("num hidden @xl:table-cell", pctClass(row.large_net))}>
                      {netText(row.large_net)}
                    </td>
                    <td className={cn("num hidden @2xl:table-cell", pctClass(row.medium_net))}>
                      {netText(row.medium_net)}
                    </td>
                    <td className={cn("num hidden @2xl:table-cell", pctClass(row.small_net))}>
                      {netText(row.small_net)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </div>
  )
}

function StockFundFlowDetail({ row, onBack }: { row: StockFundFlowRow; onBack: () => void }) {
  const detail = useStockFundFlowDetail(row.symbol)
  const { openStock: openKline } = usePaneNav()
  const days: FundFlowDay[] = detail.data?.daily ?? []
  const latest = days[days.length - 1]

  return (
    <div className="@container space-y-4 p-4 @2xl:p-6">
      <div className="flex items-start gap-2">
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label="返回个股资金流"
          title="返回"
          onClick={onBack}
        >
          <ChevronLeft className="size-4" />
        </Button>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
            <button
              type="button"
              onClick={() => openKline(row.symbol, row.name)}
              className="text-body text-primary max-w-full truncate font-semibold hover:underline"
            >
              {row.name}
            </button>
            <span className="text-caption text-tertiary font-number">{row.code}</span>
            <span className={cn("text-caption font-number", pctClass(row.change_percent))}>
              {row.change_percent != null ? formatPct(row.change_percent) : "—"}
            </span>
          </div>
          <div className="text-caption text-tertiary font-number mt-1 flex flex-wrap gap-x-3">
            <span>
              主力 <span className={pctClass(row.main_net)}>{netText(row.main_net)}</span>
            </span>
            <span>
              净占比 <span className={pctClass(row.main_net_ratio)}>{ratioText(row.main_net_ratio)}</span>
            </span>
            {detail.data?.stale && <DataStale />}
          </div>
        </div>
      </div>

      {detail.isPending ? (
        <DataLoading size="table" rows={4} label="加载资金流历史…" />
      ) : detail.error ? (
        <DataError
          title="资金流历史获取失败"
          description={detail.error.message}
          onRetry={() => void detail.refetch()}
        />
      ) : (
        <>
          <section className="bg-surface border-hairline rounded-lg border p-4">
            <div className="mb-3 flex items-center justify-between">
              <h3 className="text-caption text-primary font-medium">近 {days.length} 日主力净额</h3>
              {latest && (
                <span className={cn("text-caption font-number", pctClass(latest.main_net))}>
                  {latest.date} {netText(latest.main_net)}
                </span>
              )}
            </div>
            <FundFlowBars days={days} />
          </section>

          <section className="bg-surface border-hairline overflow-hidden rounded-lg border">
            <div className="border-hairline flex items-center justify-between border-b px-4 py-3">
              <h3 className="text-caption text-primary font-medium">逐日拆解</h3>
              <span className="text-caption text-tertiary font-number">{days.length} 日</span>
            </div>
            <div className="overflow-x-auto">
              <table className="data-table">
                <thead>
                  <tr>
                    <th>日期</th>
                    <th className="num">收盘</th>
                    <th className="num">涨跌幅</th>
                    <th className="num">主力</th>
                    <th className="num hidden @xl:table-cell">超大单</th>
                    <th className="num hidden @xl:table-cell">大单</th>
                    <th className="num hidden @2xl:table-cell">中单</th>
                    <th className="num hidden @2xl:table-cell">小单</th>
                  </tr>
                </thead>
                <tbody>
                  {[...days].reverse().map((day) => (
                    <tr key={day.date}>
                      <td className="text-secondary font-number whitespace-nowrap">{day.date.slice(5)}</td>
                      <td className="num">{day.close != null ? day.close.toFixed(2) : "—"}</td>
                      <td className={cn("num", pctClass(day.change_percent))}>
                        {day.change_percent != null ? formatPct(day.change_percent) : "—"}
                      </td>
                      <td className={cn("num font-medium", pctClass(day.main_net))}>
                        {netText(day.main_net)}
                      </td>
                      <td
                        className={cn(
                          "num hidden @xl:table-cell",
                          pctClass(day.super_large_net)
                        )}
                      >
                        {netText(day.super_large_net)}
                      </td>
                      <td className={cn("num hidden @xl:table-cell", pctClass(day.large_net))}>
                        {netText(day.large_net)}
                      </td>
                      <td className={cn("num hidden @2xl:table-cell", pctClass(day.medium_net))}>
                        {netText(day.medium_net)}
                      </td>
                      <td className={cn("num hidden @2xl:table-cell", pctClass(day.small_net))}>
                        {netText(day.small_net)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </section>
        </>
      )}
    </div>
  )
}
