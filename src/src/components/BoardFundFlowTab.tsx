import { useState } from "react"
import { ArrowDownRight, ArrowUpRight, ChevronLeft, RefreshCw } from "lucide-react"

import { Button } from "@/components/ui/button"
import { DataEmpty, DataError, DataLoading, DataStale } from "@/components/data-state"
import FundFlowBars from "@/components/FundFlowBars"
import {
  useBoardFundFlow,
  useBoardFundFlowDetail,
  type BoardFundFlowRow,
  type FundFlowBoardKind,
  type FundFlowOrder,
} from "@/hooks/query/useFundFlow"
import { formatCompactNumber, formatPct, pctClass } from "@/lib/format"
import { cn } from "@/lib/utils"
import { usePaneNav } from "@/components/paneNavContext"

const KINDS: { id: FundFlowBoardKind; label: string }[] = [
  { id: "industry", label: "行业" },
  { id: "concept", label: "概念" },
]

const ORDERS: { id: FundFlowOrder; label: string }[] = [
  { id: "inflow", label: "净流入" },
  { id: "outflow", label: "净流出" },
]

const LIST_LIMIT = 30
const STOCK_LIMIT = 20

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

/** 板块资金流：行业/概念主力净流入流出榜 + 板块近 20 日资金流与成分股资金流。 */
export default function BoardFundFlowTab() {
  const [kind, setKind] = useState<FundFlowBoardKind>("industry")
  const [order, setOrder] = useState<FundFlowOrder>("inflow")
  const [selected, setSelected] = useState<BoardFundFlowRow | null>(null)
  const query = useBoardFundFlow(kind, order, LIST_LIMIT)

  if (selected) {
    return <BoardFundFlowDetail row={selected} onBack={() => setSelected(null)} />
  }

  const rows = query.data?.items ?? []

  return (
    <div className="@container space-y-3 p-4 @2xl:p-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2">
          <div className="bg-hover border-hairline inline-flex rounded-md border p-0.5">
            {KINDS.map((item) => {
              const active = kind === item.id
              return (
                <button
                  key={item.id}
                  type="button"
                  aria-pressed={active}
                  onClick={() => setKind(item.id)}
                  className={cn(
                    "text-caption focus-visible:ring-brand/40 flex h-7 items-center rounded-sm px-2.5 transition-colors outline-none focus-visible:ring-2",
                    active
                      ? "bg-surface text-primary shadow-card"
                      : "text-tertiary hover:text-secondary"
                  )}
                >
                  {item.label}
                </button>
              )
            })}
          </div>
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
                  <Icon
                    className={cn("size-3.5", item.id === "inflow" ? "text-up" : "text-down")}
                  />
                  {item.label}
                </button>
              )
            })}
          </div>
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
            aria-label="刷新板块资金流"
            title="刷新"
            disabled={query.isFetching}
            onClick={() => void query.refetch()}
          >
            <RefreshCw className={cn("size-3.5", query.isFetching && "animate-spin")} />
          </Button>
        </div>
      </div>

      {query.isPending && rows.length === 0 ? (
        <DataLoading label="加载板块资金流…" size="table" rows={6} />
      ) : query.error ? (
        <DataError
          title="板块资金流获取失败"
          description={query.error.message}
          onRetry={() => void query.refetch()}
        />
      ) : rows.length === 0 ? (
        <DataEmpty size="table" title="暂无板块" description="当前分类下没有可展示的板块" />
      ) : (
        <div className="bg-surface border-hairline overflow-hidden rounded-lg border">
          <div className="overflow-x-auto">
            <table className="data-table">
              <thead>
                <tr>
                  <th>#</th>
                  <th>板块</th>
                  <th className="num">涨跌幅</th>
                  <th className="num">主力净额</th>
                  <th className="num">净占比</th>
                  <th className="num hidden @xl:table-cell">涨跌家数</th>
                  <th className="hidden @2xl:table-cell">领涨股</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((row, index) => (
                  <tr
                    key={row.code}
                    className="cursor-pointer"
                    onClick={() => setSelected(row)}
                  >
                    <td className="text-tertiary font-number w-8">{index + 1}</td>
                    <td className="text-primary max-w-36 truncate">{row.name}</td>
                    <td className={cn("num font-medium", pctClass(row.change_percent))}>
                      {row.change_percent != null ? formatPct(row.change_percent) : "—"}
                    </td>
                    <td className={cn("num font-medium", pctClass(row.main_net))}>
                      {netText(row.main_net)}
                    </td>
                    <td className={cn("num", pctClass(row.main_net_ratio))}>
                      {ratioText(row.main_net_ratio)}
                    </td>
                    <td className="num text-caption hidden @xl:table-cell">
                      <span className="text-up">{row.rise_count}</span>
                      <span className="text-tertiary">/</span>
                      <span className="text-down">{row.fall_count}</span>
                      <span className="text-tertiary">/{row.stay_count}</span>
                    </td>
                    <td className="text-caption hidden max-w-36 truncate @2xl:table-cell">
                      {row.leading_stock ? (
                        <>
                          <span className="text-secondary">{row.leading_stock}</span>
                          <span className={cn("font-number ml-1", pctClass(row.leading_stock_pct))}>
                            {row.leading_stock_pct != null ? formatPct(row.leading_stock_pct) : ""}
                          </span>
                        </>
                      ) : (
                        <span className="text-tertiary">—</span>
                      )}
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

function BoardFundFlowDetail({ row, onBack }: { row: BoardFundFlowRow; onBack: () => void }) {
  const [order, setOrder] = useState<FundFlowOrder>("inflow")
  const detail = useBoardFundFlowDetail(row.code, order, STOCK_LIMIT)
  const { openStock: openKline } = usePaneNav()
  const days = detail.data?.days ?? []
  const stocks = detail.data?.stocks ?? []

  return (
    <div className="@container space-y-4 p-4 @2xl:p-6">
      <div className="flex items-start gap-2">
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label="返回板块资金流"
          title="返回"
          onClick={onBack}
        >
          <ChevronLeft className="size-4" />
        </Button>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
            <h2 className="text-body text-primary max-w-full truncate font-semibold">{row.name}</h2>
            <span className="text-caption text-tertiary font-number">{row.code}</span>
            <span className={cn("text-caption font-number", pctClass(row.change_percent))}>
              {row.change_percent != null ? formatPct(row.change_percent) : "—"}
            </span>
          </div>
          <div className="text-caption text-tertiary font-number mt-1 flex flex-wrap items-center gap-x-3">
            <span>
              主力 <span className={pctClass(row.main_net)}>{netText(row.main_net)}</span>
            </span>
            <span>
              净占比 <span className={pctClass(row.main_net_ratio)}>{ratioText(row.main_net_ratio)}</span>
            </span>
            <span>
              涨跌{" "}
              <span className="text-up">{row.rise_count}</span>/
              <span className="text-down">{row.fall_count}</span>/{row.stay_count}
            </span>
            {detail.data?.stale && <DataStale />}
          </div>
        </div>
      </div>

      {detail.isPending ? (
        <DataLoading size="table" rows={5} label="加载板块资金流…" />
      ) : detail.error ? (
        <DataError
          title="板块资金流获取失败"
          description={detail.error.message}
          onRetry={() => void detail.refetch()}
        />
      ) : (
        <>
          <section className="bg-surface border-hairline rounded-lg border p-4">
            <div className="mb-3 flex items-center justify-between">
              <h3 className="text-caption text-primary font-medium">近 {days.length} 日主力净额</h3>
              {days.length > 0 && (
                <span className={cn("text-caption font-number", pctClass(days[days.length - 1].main_net))}>
                  {days[days.length - 1].date} {netText(days[days.length - 1].main_net)}
                </span>
              )}
            </div>
            <FundFlowBars days={days} />
          </section>

          <section className="bg-surface border-hairline overflow-hidden rounded-lg border">
            <div className="border-hairline flex items-center justify-between border-b px-4 py-2.5">
              <h3 className="text-caption text-primary font-medium">成分股资金流</h3>
              <div className="bg-hover border-hairline inline-flex rounded-md border p-0.5">
                {ORDERS.map((item) => {
                  const active = order === item.id
                  return (
                    <button
                      key={item.id}
                      type="button"
                      aria-pressed={active}
                      onClick={() => setOrder(item.id)}
                      className={cn(
                        "text-caption flex h-6 items-center rounded-sm px-2 transition-colors",
                        active
                          ? "bg-surface text-primary shadow-card"
                          : "text-tertiary hover:text-secondary"
                      )}
                    >
                      {item.label}
                    </button>
                  )
                })}
              </div>
            </div>
            {stocks.length === 0 ? (
              <DataEmpty size="table" title="暂无成分股" />
            ) : (
              <div className="overflow-x-auto">
                <table className="data-table">
                  <thead>
                    <tr>
                      <th>代码</th>
                      <th>名称</th>
                      <th className="num">涨跌幅</th>
                      <th className="num">主力净额</th>
                      <th className="num">净占比</th>
                    </tr>
                  </thead>
                  <tbody>
                    {stocks.map((stock) => (
                      <tr
                        key={stock.symbol}
                        className="cursor-pointer"
                        onClick={() => openKline(stock.symbol, stock.name)}
                      >
                        <td className="text-secondary font-number">{stock.code}</td>
                        <td className="text-primary max-w-32 truncate">{stock.name}</td>
                        <td className={cn("num font-medium", pctClass(stock.change_percent))}>
                          {stock.change_percent != null ? formatPct(stock.change_percent) : "—"}
                        </td>
                        <td className={cn("num font-medium", pctClass(stock.main_net))}>
                          {netText(stock.main_net)}
                        </td>
                        <td className={cn("num", pctClass(stock.main_net_ratio))}>
                          {ratioText(stock.main_net_ratio)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </section>
        </>
      )}
    </div>
  )
}
