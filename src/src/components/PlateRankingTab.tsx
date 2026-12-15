import { useState } from "react"
import {
  ArrowDownRight,
  ArrowUpRight,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  RefreshCw,
} from "lucide-react"

import { Button } from "@/components/ui/button"
import { DataEmpty, DataError, DataLoading } from "@/components/data-state"
import {
  usePlateDetail,
  usePlateRankings,
  type PlateRankType,
  type PlateStock,
  type PlateRankingItem,
} from "@/hooks/query/usePlateRanking"
import { formatCompactNumber, formatPct, formatRatioPct, pctClass } from "@/lib/format"
import { cn } from "@/lib/utils"
import { usePaneNav } from "@/components/paneNavContext"

const RANK_TYPES: { id: PlateRankType; label: string }[] = [
  { id: 0, label: "全部" },
  { id: 2, label: "行业" },
  { id: 1, label: "概念" },
  { id: 3, label: "风格" },
]

function updatedAt(timestamp: number): string {
  if (!Number.isFinite(timestamp) || timestamp <= 0) return ""
  return new Date(timestamp * 1000).toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
  })
}

function priceText(value: number | null | undefined): string {
  return value != null && Number.isFinite(value) ? value.toFixed(2) : "—"
}

function percentText(value: number | null | undefined): string {
  return value != null && Number.isFinite(value) ? `${value.toFixed(2)}%` : "—"
}

function ratioText(value: number | null | undefined): string {
  return value != null && Number.isFinite(value) ? formatRatioPct(value) : "—"
}

function compactText(value: number | null | undefined): string {
  return value != null && Number.isFinite(value) ? formatCompactNumber(value) : "—"
}

function quoteTimeText(timestamp: number | null | undefined): string {
  if (timestamp == null || !Number.isFinite(timestamp) || timestamp <= 0) return "—"
  return new Date(timestamp * 1000).toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  })
}

function latestLimitUpText(timestamp: number | null | undefined): string {
  if (timestamp == null || !Number.isFinite(timestamp) || timestamp <= 0) return "—"
  return new Date(timestamp * 1000).toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  })
}

function limitUpDaysText(days: number | null | undefined): string {
  if (days == null || !Number.isFinite(days) || days <= 0) return "—"
  return days === 1 ? "首板" : `${days}连板`
}

function sortStocksByChangeRate(stocks: PlateStock[]): PlateStock[] {
  return [...stocks].sort((left, right) => {
    const leftRate = left.px_change_rate
    const rightRate = right.px_change_rate
    const leftValid = leftRate != null && Number.isFinite(leftRate)
    const rightValid = rightRate != null && Number.isFinite(rightRate)
    if (leftValid && rightValid) return rightRate - leftRate
    if (leftValid) return -1
    if (rightValid) return 1
    return 0
  })
}

function tradeStatusText(status: string | null | undefined): string {
  if (!status) return "—"
  if (status === "TRADE") return "交易"
  if (status === "SUSP") return "停牌"
  return status
}

function labelClass(effect: number): string {
  if (effect > 0) return "bg-up/10 text-up"
  if (effect < 0) return "bg-down/10 text-down"
  return "bg-hover text-secondary"
}

export default function PlateRankingTab() {
  const { plateDetail, openPlate, closePlate } = usePaneNav()
  const [rankType, setRankType] = useState<PlateRankType>(0)
  const rankings = usePlateRankings(rankType)

  // 子页面状态挂在格子 id 上（见 paneNavContext），不是组件的 useState：
  // 这样放大/还原后还停在详情里，换榜时又会被统一清掉。
  if (plateDetail) {
    return <PlateDetailView plate={plateDetail as PlateRankingItem} onBack={closePlate} />
  }

  if (rankings.isPending) {
    return (
      <div className="p-4">
        <DataLoading label="加载板块排行…" size="table" rows={6} />
      </div>
    )
  }

  if (rankings.error) {
    return (
      <DataError
        title="板块排行获取失败"
        description={rankings.error.message}
        onRetry={() => void rankings.refetch()}
      />
    )
  }

  const data = rankings.data ?? { generated_at: 0, gainers: [], losers: [] }

  return (
    <div className="@container space-y-3 p-4 @2xl:p-6">
      <div className="flex items-center justify-between gap-3">
        <div className="bg-hover border-hairline inline-flex rounded-md border p-0.5">
          {RANK_TYPES.map((type) => {
            const active = rankType === type.id
            return (
              <button
                key={type.id}
                type="button"
                aria-pressed={active}
                onClick={() => setRankType(type.id)}
                className={cn(
                  "text-caption focus-visible:ring-brand/40 flex h-7 items-center rounded-sm px-2.5 transition-colors outline-none focus-visible:ring-2",
                  active
                    ? "bg-surface text-primary shadow-card"
                    : "text-tertiary hover:text-secondary"
                )}
              >
                {type.label}
              </button>
            )
          })}
        </div>
        <div className="flex items-center gap-1.5">
          <span className="text-caption text-tertiary">
            {data.generated_at ? `${updatedAt(data.generated_at)} 更新` : "当日板块"}
          </span>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="刷新板块排行"
            title="刷新"
            disabled={rankings.isFetching}
            onClick={() => void rankings.refetch()}
          >
            <RefreshCw className={cn("size-3.5", rankings.isFetching && "animate-spin")} />
          </Button>
        </div>
      </div>

      <RankingSection title="涨幅前 10" items={data.gainers} direction="up" onSelect={openPlate} />
      <RankingSection title="跌幅前 10" items={data.losers} direction="down" onSelect={openPlate} />
    </div>
  )
}

function RankingSection({
  title,
  items,
  direction,
  onSelect,
}: {
  title: string
  items: PlateRankingItem[]
  direction: "up" | "down"
  onSelect: (item: PlateRankingItem) => void
}) {
  const Icon = direction === "up" ? ArrowUpRight : ArrowDownRight

  return (
    <section className="bg-surface border-hairline overflow-hidden rounded-lg border">
      <div className="border-hairline flex items-center justify-between border-b px-4 py-3">
        <div className="flex items-center gap-2">
          <Icon className={cn("size-4", direction === "up" ? "text-up" : "text-down")} />
          <h2 className="text-caption text-primary font-medium">{title}</h2>
        </div>
        <span className="text-caption font-number text-tertiary">{items.length}</span>
      </div>
      {items.length === 0 ? (
        <DataEmpty size="table" title="暂无板块" description="当前排名类型下没有数据" />
      ) : (
        <div className="divide-hairline divide-y">
          {items.map((item, index) => (
            <button
              key={item.plate_id}
              type="button"
              onClick={() => onSelect(item)}
              className="hover:bg-hover group block w-full px-4 py-3 text-left transition-colors"
            >
              <div className="flex items-center gap-3">
                <span className="text-caption font-number text-tertiary w-4 tabular-nums">
                  {index + 1}
                </span>
                <span className="text-body text-primary min-w-0 flex-1 truncate">
                  {item.plate_name}
                </span>
                <span className={cn("text-caption font-number font-semibold", pctClass(item.pcp))}>
                  {formatRatioPct(item.pcp)}
                </span>
                <ChevronRight className="text-tertiary size-3.5 transition-transform group-hover:translate-x-0.5" />
              </div>

              <div className="text-caption text-tertiary font-number mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 pl-7">
                <span>
                  资金流 <span className="text-secondary">{compactText(item.fund_flow)}</span>
                </span>
                <span>
                  涨跌{" "}
                  <span className="text-secondary">
                    {item.rise_count}/{item.fall_count}/{item.stay_count}
                  </span>
                </span>
              </div>

              <LeaderStocksLine label="领涨" stocks={item.top_n_stocks?.items ?? []} />
              <LeaderStocksLine label="领跌" stocks={item.bottom_n_stocks?.items ?? []} />
            </button>
          ))}
        </div>
      )}
    </section>
  )
}

function LeaderStocksLine({
  label,
  stocks,
}: {
  label: string
  stocks: PlateRankingItem["top_n_stocks"]["items"]
}) {
  if (stocks.length === 0) return null
  return (
    <div className="text-caption mt-1 flex items-start gap-2 pl-7">
      <span className="text-tertiary shrink-0">{label}</span>
      <span className="flex min-w-0 flex-wrap gap-x-2 gap-y-1">
        {stocks.map((stock) => (
          <span key={stock.symbol || stock.stock_chi_name} className="text-secondary">
            {stock.stock_chi_name || stock.symbol}
            {stock.change_percent != null && (
              <span className={cn("font-number ml-1", pctClass(stock.change_percent))}>
                {formatRatioPct(stock.change_percent)}
              </span>
            )}
          </span>
        ))}
      </span>
    </div>
  )
}

function PlateDetailView({ plate, onBack }: { plate: PlateRankingItem; onBack: () => void }) {
  const detail = usePlateDetail(plate.plate_id)
  const data = detail.data
  const stocks = data ? sortStocksByChangeRate(data.stocks) : []
  const leading = plate.top_n_stocks?.items?.[0]

  return (
    <div className="@container space-y-4 p-4 @2xl:p-6">
      <div className="flex items-start gap-2">
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label="返回板块排行"
          title="返回"
          onClick={onBack}
        >
          <ChevronLeft className="size-4" />
        </Button>
        <div className="min-w-0 flex-1">
          <div className="flex items-baseline gap-2">
            <h2 className="text-body text-primary truncate font-semibold">{plate.plate_name}</h2>
            <span className={cn("text-caption font-number", pctClass(plate.pcp))}>
              {formatRatioPct(plate.pcp)}
            </span>
          </div>
        </div>
      </div>

      {detail.isPending ? (
        <DataLoading size="table" rows={5} label="加载板块成分股…" />
      ) : detail.error ? (
        <DataError
          title="板块成分股加载失败"
          description={detail.error.message}
          onRetry={() => void detail.refetch()}
        />
      ) : data ? (
        <>
          <section className="bg-surface border-hairline rounded-lg border p-3">
            <div className="grid grid-cols-2 gap-x-4 gap-y-3">
              <DetailMetric label="平均涨幅" value={ratioText(plate.pcp)} />
              <DetailMetric label="主力净流入" value={compactText(plate.fund_flow)} />
              <DetailMetric
                label="领涨股"
                value={leading ? leading.stock_chi_name || leading.symbol : "—"}
                tone={leading?.change_percent}
              />
              <DetailMetric label="成分股" value={String(data.stocks.length)} />
            </div>
            <div className="border-hairline mt-3 grid grid-cols-3 gap-2 border-t pt-3">
              <CountItem label="上涨" value={plate.rise_count ?? 0} tone="up" compact />
              <CountItem label="下跌" value={plate.fall_count ?? 0} tone="down" compact />
              <CountItem label="平盘" value={plate.stay_count ?? 0} compact />
            </div>
          </section>

          <section className="bg-surface border-hairline overflow-hidden rounded-lg border">
            <div className="border-hairline flex items-center justify-between border-b px-4 py-3">
              <h3 className="text-caption text-primary font-medium">成分股</h3>
              <span className="text-caption font-number text-tertiary">{data.stocks.length}</span>
            </div>
            {data.stocks.length === 0 ? (
              <DataEmpty size="table" title="暂无成分股" />
            ) : (
              <div className="divide-hairline divide-y">
                {stocks.map((stock) => (
                  <ComponentStockRow key={stock.symbol} stock={stock} />
                ))}
              </div>
            )}
          </section>
        </>
      ) : null}
    </div>
  )
}

function ComponentStockRow({ stock }: { stock: PlateStock }) {
  const [expanded, setExpanded] = useState(false)
  const { openStock: openKline } = usePaneNav()
  const change = stock.px_change_rate
  const name = stock.name || stock.symbol
  const labels = stock.labels ?? []

  return (
    <div className="hover:bg-hover/40 transition-colors">
      <div className="flex items-center gap-2 px-4 py-2.5">
        <button
          type="button"
          onClick={() => openKline(stock.symbol, name)}
          className="flex min-w-0 flex-1 items-center gap-3 text-left"
        >
          <span className="text-caption font-number text-secondary w-20 shrink-0">
            {stock.symbol.replace(/\.[A-Z]+$/, "")}
          </span>
          <span className="text-body text-primary min-w-0 flex-1 truncate">{name}</span>
          <span className="text-caption font-number text-primary">{priceText(stock.last_px)}</span>
          <span className={cn("text-caption font-number font-semibold", pctClass(change))}>
            {change != null ? formatPct(change) : "—"}
          </span>
        </button>
        {stock.is_new && (
          <span className="bg-warning/15 text-warning text-caption shrink-0 rounded-sm px-1.5 py-0.5">
            新
          </span>
        )}
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label={expanded ? `收起 ${name}` : `展开 ${name}`}
          title={expanded ? "收起字段" : "展开全部字段"}
          onClick={() => setExpanded((value) => !value)}
        >
          <ChevronDown className={cn("size-3.5 transition-transform", expanded && "rotate-180")} />
        </Button>
      </div>

      <div className="text-caption font-number text-secondary flex flex-wrap gap-x-4 gap-y-1 px-4 pb-2.5 pl-[6.5rem]">
        <span>换手 {percentText(stock.turnover_ratio)}</span>
        <span>流通市值 {compactText(stock.circulation_value)}</span>
        <span>总市值 {compactText(stock.market_value)}</span>
        <span className={pctClass(stock.limit_up_days)}>
          连板 {limitUpDaysText(stock.limit_up_days)}
        </span>
        <span>涨停 {latestLimitUpText(stock.last_limit_up)}</span>
      </div>

      {stock.desc && (
        <p className="text-caption text-tertiary px-4 pb-2.5 pl-[6.5rem] leading-relaxed break-words whitespace-pre-wrap">
          {stock.desc}
        </p>
      )}

      {labels.length > 0 && (
        <div className="flex flex-wrap gap-1.5 px-4 pb-2.5 pl-[6.5rem]">
          {labels.slice(0, 3).map((label, index) => (
            <span
              key={`${label.label_type}-${label.label_name}-${index}`}
              title={label.description}
              className={cn("text-caption rounded-sm px-1.5 py-0.5", labelClass(label.effect))}
            >
              {label.label_name}
            </span>
          ))}
          {labels.length > 3 && (
            <span className="text-caption text-tertiary px-1 py-0.5">+{labels.length - 3}</span>
          )}
        </div>
      )}

      {expanded && (
        <div className="border-hairline bg-canvas/50 mx-4 mb-3 grid grid-cols-2 gap-x-4 gap-y-3 rounded-lg border p-3">
          <DetailMetric label="涨跌额" value={priceText(stock.px_change)} tone={stock.px_change} />
          <DetailMetric label="今开" value={priceText(stock.open_px)} />
          <DetailMetric label="昨收" value={priceText(stock.preclose_px)} />
          <DetailMetric label="最高" value={priceText(stock.high_px)} />
          <DetailMetric label="最低" value={priceText(stock.low_px)} />
          <DetailMetric label="振幅" value={percentText(stock.amplitude)} />
          <DetailMetric label="成交量" value={compactText(stock.turnover_volume)} />
          <DetailMetric label="流通市值" value={compactText(stock.circulation_value)} />
          <DetailMetric label="市盈率" value={priceText(stock.pe_rate)} />
          <DetailMetric label="动态 PE" value={priceText(stock.dyn_pe)} />
          <DetailMetric label="市净率" value={priceText(stock.dyn_pb_rate)} />
          <DetailMetric label="总股本" value={compactText(stock.total_shares)} />
          <DetailMetric label="流通股本" value={compactText(stock.circulation_shares)} />
          <DetailMetric label="交易状态" value={tradeStatusText(stock.trade_status)} />
          <DetailMetric label="更新时间" value={quoteTimeText(stock.update_time)} />
          <DetailMetric label="产业链" value={stock.industrial_chain_name || "—"} />
          <DetailMetric label="付费内容" value={stock.need_pay ? "是" : "否"} />
          <DetailMetric label="核心标记（上游）" value={(stock.core_flag ?? 0) > 0 ? "是" : "—"} />
          <div className="border-hairline col-span-2 border-t pt-3">
            <div className="text-caption text-tertiary mb-2">股票标签</div>
            {labels.length === 0 ? (
              <div className="text-caption text-tertiary">暂无标签</div>
            ) : (
              <div className="space-y-2">
                {labels.map((label, index) => (
                  <div
                    key={`${label.label_type}-${label.label_name}-${index}`}
                    className="flex items-start gap-2"
                  >
                    <span
                      className={cn(
                        "text-caption shrink-0 rounded-sm px-1.5 py-0.5",
                        labelClass(label.effect)
                      )}
                    >
                      {label.label_name}
                    </span>
                    <span className="text-caption text-secondary leading-relaxed">
                      {label.description || label.label_type}
                    </span>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  )
}

function DetailMetric({
  label,
  value,
  tone,
}: {
  label: string
  value: string
  tone?: number | null
}) {
  return (
    <div>
      <div className="text-caption text-tertiary">{label}</div>
      <div className={cn("text-caption font-number text-primary mt-0.5", pctClass(tone))}>
        {value}
      </div>
    </div>
  )
}

function CountItem({
  label,
  value,
  tone,
  compact = false,
}: {
  label: string
  value: number
  tone?: "up" | "down"
  compact?: boolean
}) {
  return (
    <div
      className={cn(
        compact ? "text-center" : "bg-surface border-hairline rounded-lg border px-3 py-2.5"
      )}
    >
      <div className="text-caption text-tertiary">{label}</div>
      <div
        className={cn(
          compact
            ? "text-caption font-number mt-0.5 font-semibold"
            : "text-body font-number mt-0.5 font-semibold",
          tone === "up" ? "text-up" : tone === "down" ? "text-down" : "text-primary"
        )}
      >
        {value}
      </div>
    </div>
  )
}
