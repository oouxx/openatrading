import { useState, useEffect, useMemo, useRef, useCallback } from "react"
import { subscribeKline, subscribeRealtime, type RealtimeQuote } from "@/hooks/useRealtimeStream"
import KlineChart, { type KlineCandle } from "./KlineChart"
import { getKlineChartStatics, type CrosshairInfo } from "@/lib/klineChartStatics"
import { formatCompactNumber, pctClass } from "@/lib/format"
import { useWatchlist, useAddWatchlist, useDeleteWatchlist } from "@/hooks/query/useWatchlist"
import { toUpstreamSymbol } from "@/lib/stock-utils"
import { Star, X } from "lucide-react"
import { Button } from "@/components/ui/button"
import { DataEmpty, DataError, DataLoading } from "@/components/data-state"

interface KlineDrawerProps {
  symbol: string
  name: string
  onClose: () => void
  /** 嵌进网格格子时没有"关闭"这回事：隐藏关闭按钮，也不再响应 Esc。 */
  showClose?: boolean
}

const periods = [
  { label: "分时", value: "minute" },
  { label: "日K", value: "day" },
  { label: "周K", value: "week" },
  { label: "月K", value: "month" },
]

export default function KlineDrawer({ symbol, name, onClose, showClose = true }: KlineDrawerProps) {
  const [period, setPeriod] = useState("minute")
  const xgSymbol = toUpstreamSymbol(symbol)
  const [quote, setQuote] = useState<RealtimeQuote | null>(null)

  // Watchlist
  const { data: watchlist = [] } = useWatchlist()
  const addWatchlist = useAddWatchlist()
  const deleteWatchlist = useDeleteWatchlist()
  // 自选股统一以 Yahoo 格式存储，比较/增删前先归一化，避免同一股票重复
  const watchSymbol = xgSymbol
  const inWatchlist = watchlist.some((w) => w.code === watchSymbol)

  // Kline data from SSE
  const [klineData, setKlineData] = useState<KlineCandle[]>([])
  const [klineLoading, setKlineLoading] = useState(true)
  const [klineError, setKlineError] = useState<string | null>(null)
  const [streamNonce, setStreamNonce] = useState(0)
  const [crosshair, setCrosshair] = useState<CrosshairInfo | null>(null)
  const crosshairRef = useRef<CrosshairInfo | null>(null)

  const setChartCrosshair = useCallback((info: CrosshairInfo | null) => {
    crosshairRef.current = info
    setCrosshair(info)
  }, [])

  // Wire crosshair listener from KlineChart (re-wire on klineData change since chart is recreated)
  useEffect(() => {
    // Set pending crosshair listener so KlineChart can pick it up on remount
    const statics = getKlineChartStatics()
    statics.__pendingCrosshairListener = setChartCrosshair
    statics.setCrosshairListener?.(setChartCrosshair)
  }, [setChartCrosshair, klineData])

  useEffect(() => {
    // 切换标的时先清掉上一只股票的报价，避免头部短暂显示旧价格。
    // eslint-disable-next-line react-hooks/set-state-in-effect -- 切换标的后重置可见状态
    setQuote(null)
    return subscribeRealtime<RealtimeQuote>(xgSymbol, setQuote, (err) =>
      console.warn("[realtime-stream]", err)
    )
  }, [xgSymbol])

  // Subscribe to kline SSE stream
  useEffect(() => {
    // eslint-disable-next-line react-hooks/set-state-in-effect -- 切换股票/周期时先清空上一份数据
    setKlineData([])
    setKlineLoading(true)
    setKlineError(null)
    crosshairRef.current = null
    setCrosshair(null)
    // 行情流上游失败不会推错误帧：没有超时就会永远停在「加载 K 线…」。
    let timer: ReturnType<typeof setTimeout> | null = setTimeout(() => {
      timer = null
      setKlineLoading(false)
      setKlineError("K 线加载超时（可能行情接口不可用）")
    }, 8_000)
    const unsubscribe = subscribeKline<{ candles?: KlineCandle[] }>(
      xgSymbol,
      period,
      256,
      (data) => {
        if (data.candles) {
          if (timer) {
            clearTimeout(timer)
            timer = null
          }
          setKlineData(data.candles)
          setKlineLoading(false)
          setKlineError(null)
        }
      },
      (err) => {
        if (timer) {
          clearTimeout(timer)
          timer = null
        }
        setKlineLoading(false)
        setKlineError(err)
      }
    )
    return () => {
      if (timer) clearTimeout(timer)
      unsubscribe()
    }
  }, [xgSymbol, period, streamNonce])
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (!showClose) return
      if (e.key === "Escape") onClose()
    }
    document.addEventListener("keydown", handler)
    return () => document.removeEventListener("keydown", handler)
  }, [onClose, showClose])

  // Default crosshair from last candle
  const defaultCrosshair = useMemo((): CrosshairInfo | null => {
    if (klineData.length === 0) return null
    const c = klineData[klineData.length - 1]
    const pre = quote?.preclose_px
    // 分时涨跌幅按昨收算（实时报价的昨收最准）；K 线直接用上游自带的涨跌幅，
    // 与图上十字光标看到的一致（周末/休市时 quote 的昨收不是最后一根 bar 的）。
    const chg = period === "minute" && pre ? ((c.close - pre) / pre) * 100 : (c.change_rate ?? 0)
    const d = new Date(c.time * 1000)
    const pad = (n: number) => String(n).padStart(2, "0")
    // 分时图只画一个交易日，时间只需要 HH:mm（与树上时间轴/十字光标同一口径）
    const ts =
      period === "minute"
        ? `${pad(d.getHours())}:${pad(d.getMinutes())}`
        : `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
    return {
      time: ts,
      open: c.open?.toFixed(2) || "-",
      high: c.high?.toFixed(2) || "-",
      low: c.low?.toFixed(2) || "-",
      close: c.close?.toFixed(2) || "-",
      volume: formatCompactNumber(c.volume || 0),
      change: chg >= 0 ? `+${chg.toFixed(2)}%` : `${chg.toFixed(2)}%`,
      changeNum: chg,
    }
  }, [klineData, quote, period])

  const currCrosshair = crosshair ?? defaultCrosshair

  // 图例始终渲染（数据未到时是占位符），高度才不会在加载前后跳一下。
  const legend: CrosshairInfo = currCrosshair ?? {
    time: "—",
    open: "—",
    high: "—",
    low: "—",
    close: "—",
    volume: "—",
    change: "—",
    changeNum: 0,
  }

  const up = quote != null && (quote.px_change_rate ?? -1) >= 0

  return (
    <div className="bg-canvas @container flex h-full min-h-0 flex-col overflow-y-auto">
      {/* Header */}
      <div className="bg-surface border-hairline flex shrink-0 items-center gap-1.5 border-b px-3 py-2 @md:gap-2 @md:px-4 @md:py-2.5">
        {showClose && (
          <Button
            variant="ghost"
            size="icon-xs"
            className="text-secondary hover:text-primary -ml-1"
            onClick={onClose}
            title="关闭"
            aria-label="关闭行情详情"
          >
            <X className="size-4" />
          </Button>
        )}
        <span className="text-h1 text-primary min-w-0 truncate font-semibold tracking-[-0.01em]">
          {name}
        </span>
        <span className="text-secondary font-number text-caption hidden shrink-0 @md:inline">
          {symbol}
        </span>
        <Button
          variant="ghost"
          size="icon-sm"
          className="shrink-0 rounded-full"
          onClick={(e) => {
            e.stopPropagation()
            if (inWatchlist) {
              deleteWatchlist.mutate(watchSymbol)
            } else {
              addWatchlist.mutate({ code: watchSymbol, name })
            }
          }}
          title={inWatchlist ? "取消自选" : "添加自选"}
          aria-label={inWatchlist ? "取消自选" : "添加自选"}
        >
          <Star className={`size-4 ${inWatchlist ? "fill-brand text-brand" : "text-secondary"}`} />
        </Button>
        {quote && (
          <div className="ml-auto flex shrink-0 items-center gap-2">
            <span className="font-number text-h1 font-semibold">{quote.last_px?.toFixed(2)}</span>
            <span
              className={`font-number text-caption rounded-md px-2 py-0.5 font-semibold ${up ? "bg-up/20 text-up" : "bg-down/20 text-down"}`}
            >
              {up ? "+" : ""}
              {quote.px_change_rate?.toFixed(2)}%
            </span>
          </div>
        )}
      </div>

      {/* 周期切换 + 光标时间/涨跌幅
       *
       * 原来周期选择器、图例条各占一行（共 90px 固定高度），窄格里把图挤得很矮。
       * 合成一行：周期在左、光标时间与涨跌幅在右；窄格隐藏日期（涨跌幅保留）。 */}
      <div className="bg-surface border-hairline flex shrink-0 items-center justify-between gap-2 border-b px-3 py-1.5 @md:px-4">
        <div
          role="group"
          aria-label="K 线周期"
          className="bg-hover border-hairline inline-flex shrink-0 rounded-md border p-0.5"
        >
          {periods.map((p) => {
            const active = period === p.value
            return (
              <button
                key={p.value}
                type="button"
                aria-pressed={active}
                onClick={() => setPeriod(p.value)}
                className={`text-caption focus-visible:ring-brand/40 h-6 rounded-sm px-2.5 transition-colors outline-none focus-visible:ring-2 ${
                  active
                    ? "bg-surface text-primary shadow-card"
                    : "text-tertiary hover:text-secondary"
                }`}
              >
                {p.label}
              </button>
            )
          })}
        </div>
        <div className="font-number text-caption flex min-w-0 items-baseline gap-2 whitespace-nowrap">
          {/* 分时的时间只有 HH:mm，不需要收；K 线日期较长，容器极窄时先隐日期、保留涨跌幅 */}
          <span
            className={`text-primary truncate ${period === "minute" ? "" : "@max-[335px]:hidden"}`}
          >
            {legend.time}
          </span>
          <span className={`shrink-0 ${pctClass(legend.changeNum)}`}>{legend.change}</span>
        </div>
      </div>

      {/* Crosshair 图例（OHLCV）
       *
       * 高度不随光标内容变（避开图表跳动）：
       * - 容器窄于 400px 时排两行三列（四位价也不被裁），宽了合并回一行；
       * - 值用等宽数字，换 bar 不会抖动。 */}
      <div className="bg-surface border-hairline font-number text-caption text-tertiary shrink-0 border-b px-3 py-1 @md:px-4">
        <div className="grid grid-cols-3 gap-x-2 gap-y-0.5 whitespace-nowrap @min-[400px]:flex @min-[400px]:items-center">
          <span>
            开 <span className="text-primary">{legend.open}</span>
          </span>
          <span>
            高 <span className="text-primary">{legend.high}</span>
          </span>
          <span>
            低 <span className="text-primary">{legend.low}</span>
          </span>
          <span>
            收 <span className="text-primary">{legend.close}</span>
          </span>
          <span>
            量 <span className="text-primary">{legend.volume}</span>
          </span>
        </div>
      </div>

      {/* Chart：占满剩余高度，尺寸交给 LWC autoSize 跟着容器跑。
          常规尺寸下不需要滚动条；面板被压到比保留高度还矮时才退回纵向滚动，
          不把时间轴裁掉。 */}
      <div className="relative min-h-[112px] flex-1 px-3 pb-1 @md:px-4">
        <KlineChart
          data={klineData}
          period={period}
          preclose={quote?.preclose_px}
          symbol={xgSymbol}
        />
        {klineData.length === 0 && (
          <div className="bg-canvas absolute inset-0 z-10 flex items-center justify-center px-6">
            {klineLoading ? (
              <DataLoading size="compact" label="加载 K 线…" />
            ) : klineError ? (
              <DataError
                size="compact"
                title="K 线加载失败"
                description={
                  klineError === "connection error" ? "行情连接中断，请稍后重试" : klineError
                }
                onRetry={() => setStreamNonce((n) => n + 1)}
              />
            ) : (
              <DataEmpty
                size="compact"
                title="暂无 K 线数据"
                action={
                  <Button
                    type="button"
                    variant="outline"
                    size="xs"
                    onClick={() => setStreamNonce((n) => n + 1)}
                  >
                    重试
                  </Button>
                }
              />
            )}
          </div>
        )}
      </div>
    </div>
  )
}
