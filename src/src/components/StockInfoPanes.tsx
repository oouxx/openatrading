import { useEffect, useMemo, useState } from "react"
import { ActiveStockHeader } from "@/components/ActiveStockHeader"
import { DataError } from "@/components/data-state"
import { subscribeRealtime, type RealtimeQuote } from "@/hooks/useRealtimeStream"
import { usePlatesByStock, type PlateByStockItem } from "@/hooks/query/usePlatesByStock"
import { usePaneStock } from "@/hooks/usePaneStock"
import { formatCompactNumber, formatPct, pctClass } from "@/lib/format"
import { classifySymbol, toUpstreamSymbol } from "@/lib/stock-utils"
import type { ActiveStock } from "@/stores/activeStockStore"

/**
 * 「关键指标」「所属板块」两个网格格子。
 *
 * 它们以前是 K 线详情底部的两段内容：K 线一格塞了三件事（图 + 12 个指标 + 板块
 * 卡片），想看指标就得先有 K 线格，窄格里还会挤成一坨。拆出来之后各自是一格，
 * 跟「五档行情」「下单」一样跟随工作区当前标的，摆在哪、给多大由布局决定。
 */

/**
 * 行情流只在有数据时推帧，上游失败不会给客户端任何事件。没有超时的话
 * 这一格会永远停在骨架屏（与 `useOrderBook` 的 8 秒超时同一口径）。
 */
const QUOTE_TIMEOUT_MS = 8_000

/** 交易时段内的快照。切换标的时先清空，避免短暂显示上一只票的数字。 */
function useQuote(stock: ActiveStock | null): {
  quote: RealtimeQuote | null
  upstream: string
  kind: SymbolKindName
  hasStock: boolean
  error: string | null
  retry: () => void
} {
  const upstream = stock ? toUpstreamSymbol(stock.code) : ""
  const kind = stock ? classifySymbol(upstream) : "stock"
  const [quote, setQuote] = useState<RealtimeQuote | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    // eslint-disable-next-line react-hooks/set-state-in-effect -- 换标的先清掉上一只的报价
    setQuote(null)
    setError(null)
    if (!upstream) return

    let timer: ReturnType<typeof setTimeout> | null = setTimeout(() => {
      timer = null
      setError("行情加载超时（可能接口不可用或尚未开市）")
    }, QUOTE_TIMEOUT_MS)

    const unsubscribe = subscribeRealtime<RealtimeQuote>(
      upstream,
      (quote) => {
        if (timer) {
          clearTimeout(timer)
          timer = null
        }
        setError(null)
        setQuote(quote)
      },
      (err) => console.warn("[realtime-stream]", err)
    )
    return () => {
      if (timer) clearTimeout(timer)
      unsubscribe()
    }
  }, [upstream, attempt])

  return {
    quote,
    upstream,
    kind,
    hasStock: !!stock,
    error,
    retry: () => setAttempt((n) => n + 1),
  }
}

type SymbolKindName = ReturnType<typeof classifySymbol>

/** 个股与指数的指标集不同：指数量价齐全，但 PE / 市净率 / 市值上游恒 0。 */
const TRADEABLE_LABELS = new Set([
  "今开",
  "昨收",
  "最高",
  "最低",
  "振幅",
  "换手率",
  "量比",
  "成交量",
])

function metricsOf(quote: RealtimeQuote, isStock: boolean) {
  const rows = [
    { label: "今开", value: quote.open_px?.toFixed(2) || "-" },
    { label: "昨收", value: quote.preclose_px?.toFixed(2) || "-" },
    { label: "最高", value: quote.high_px?.toFixed(2) || "-" },
    { label: "最低", value: quote.low_px?.toFixed(2) || "-" },
    { label: "振幅", value: quote.amplitude != null ? quote.amplitude.toFixed(2) + "%" : "-" },
    { label: "换手率", value: quote.turnover_ratio ? quote.turnover_ratio.toFixed(2) + "%" : "-" },
    { label: "动态PE", value: quote.dyn_pe ? quote.dyn_pe.toFixed(1) : "-" },
    { label: "市净率", value: quote.dyn_pb_rate ? quote.dyn_pb_rate.toFixed(2) : "-" },
    { label: "总市值", value: formatCompactNumber(quote.market_value) },
    { label: "流通市值", value: formatCompactNumber(quote.circulation_value) },
    { label: "量比", value: quote.volume_ratio?.toFixed(2) || "-" },
    {
      label: "成交量",
      value:
        quote.turnover_volume != null ? `${formatCompactNumber(quote.turnover_volume)}股` : "-",
    },
  ]
  // 非个股留着 PE / 市净率 / 市值只会是几格 "0" / "-"，去掉后剩 8 格正好四行
  return isStock ? rows : rows.filter((row) => TRADEABLE_LABELS.has(row.label))
}

export function QuoteMetricsPane({
  layoutId,
  leafId,
  symbol,
  symbolName,
}: {
  layoutId: string
  leafId: string
  symbol?: string
  symbolName?: string
}) {
  const { stock, select } = usePaneStock({ layoutId, leafId, symbol, symbolName })
  const { quote, kind, hasStock, error, retry } = useQuote(stock)

  return (
    <div className="bg-surface @container flex h-full min-w-0 flex-col overflow-hidden">
      <ActiveStockHeader stock={stock} onPick={select} />
      <div className="min-h-0 flex-1 overflow-y-auto p-2">
        {!hasStock ? (
          // 没有标的时不能一直挂骨架屏：那读起来像"正在加载"
          <p className="text-tertiary text-caption px-1 py-2">在自选/榜单里点一只股票。</p>
        ) : !quote && error ? (
          <DataError size="compact" title="行情加载失败" description={error} onRetry={retry} />
        ) : !quote ? (
          <div className="flex flex-col gap-1.5">
            {Array.from({ length: 4 }).map((_, i) => (
              <div key={i} className="bg-hover/60 h-8 rounded" />
            ))}
          </div>
        ) : (
          <div className="text-caption grid grid-cols-2 gap-1 @min-[280px]:grid-cols-3 @min-[420px]:grid-cols-4 @min-[620px]:grid-cols-6">
            {metricsOf(quote, kind === "stock").map((m) => (
              <div
                key={m.label}
                className="bg-canvas border-hairline rounded-md border px-1.5 py-1.5"
              >
                <p className="text-tertiary text-micro mb-0.5 leading-none">{m.label}</p>
                <p
                  className="font-number text-caption text-primary truncate leading-tight"
                  title={m.value}
                >
                  {m.value}
                </p>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  )
}

export function SectorsPane({
  layoutId,
  leafId,
  symbol,
  symbolName,
}: {
  layoutId: string
  leafId: string
  symbol?: string
  symbolName?: string
}) {
  const { stock, select } = usePaneStock({ layoutId, leafId, symbol, symbolName })
  const upstream = stock ? toUpstreamSymbol(stock.code) : ""
  const isStock = stock != null && classifySymbol(upstream) === "stock"
  // 指数 / 基金没有所属板块：不请求，直接说明
  const { data, isLoading, error, refetch } = usePlatesByStock(isStock ? upstream : "")
  const plates = useMemo<PlateByStockItem[]>(() => (Array.isArray(data) ? data : []), [data])

  const empty = !stock
    ? "在自选/榜单里点一只股票。"
    : !isStock
      ? "指数 / 基金没有所属板块。"
      : isLoading && plates.length === 0
        ? null
        : plates.length === 0
          ? "没有找到这只股票的所属板块。"
          : null

  return (
    <div className="bg-surface @container flex h-full min-w-0 flex-col overflow-hidden">
      <ActiveStockHeader stock={stock} onPick={select} />
      <div className="min-h-0 flex-1 overflow-y-auto p-2">
        {error && plates.length === 0 && isStock ? (
          <DataError
            size="compact"
            title="所属板块获取失败"
            description={error.message}
            onRetry={() => void refetch()}
          />
        ) : empty ? (
          <p className="text-tertiary text-caption px-1 py-2">{empty}</p>
        ) : isLoading && plates.length === 0 ? (
          <div className="flex flex-col gap-1.5">
            {Array.from({ length: 3 }).map((_, i) => (
              <div key={i} className="bg-hover/60 h-14 rounded" />
            ))}
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-1 @min-[280px]:grid-cols-2">
            {plates.map((p) => (
              <div
                key={p.code}
                className="bg-canvas border-hairline w-full rounded-md border px-2 py-1.5"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="text-caption text-primary truncate font-medium">{p.name}</span>
                  <span
                    className={`font-number text-caption shrink-0 ${p.change_percent == null ? "text-tertiary" : pctClass(p.change_percent)}`}
                  >
                    {p.change_percent != null && Number.isFinite(p.change_percent)
                      ? formatPct(p.change_percent)
                      : "—"}
                  </span>
                </div>
                {p.leading_stock && (
                  <p className="text-micro text-tertiary mt-0.5 truncate">
                    领涨 {p.leading_stock}
                    {p.leading_stock_pct != null && Number.isFinite(p.leading_stock_pct) && (
                      <span className={`font-number ml-1 ${pctClass(p.leading_stock_pct)}`}>
                        {formatPct(p.leading_stock_pct)}
                      </span>
                    )}
                  </p>
                )}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  )
}
