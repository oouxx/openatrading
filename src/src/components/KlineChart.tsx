import { chartColors, withAlpha } from "@/lib/chartColors"
import { formatCompactNumber } from "@/lib/format"
import { getKlineChartStatics, type CrosshairInfo } from "@/lib/klineChartStatics"
import { classifySymbol } from "@/lib/stock-utils"
import { useUiStore } from "@/stores/ui"

import { useRef, useEffect, useCallback, useState } from "react"
import {
  createChart,
  CandlestickSeries,
  HistogramSeries,
  LineSeries,
  LineStyle,
  CrosshairMode,
  ColorType,
  type IChartApi,
  type ISeriesApi,
  type Time,
  type IPriceLine,
} from "lightweight-charts"

interface KlineChartProps {
  data: KlineCandle[]
  period: string
  preclose?: number
  symbol: string
}

export interface KlineCandle {
  time: number
  open?: number | null
  close: number
  high?: number | null
  low?: number | null
  volume?: number | null
  change_rate?: number | null
}

// 交易时段（分钟数，含 11:30 / 15:00 收盘 bar）。
const TRADING_SESSIONS = [
  [570, 690],
  [780, 900],
]

// 分时图参数：价格轴以昨收居中，上下各 PRICE_GRID_HALF_SEGMENTS 格。
const PRICE_GRID_HALF_SEGMENTS = 2
// 分时主图字号（layout 与 y 轴留白共用）。
const INTRADAY_FONT_SIZE = 12
// y 轴上下留白 = 标签盒半高向上取整，保证任何高度下标签不被裁切。
const INTRADAY_AXIS_MARGIN_PX = Math.ceil((INTRADAY_FONT_SIZE * 17) / 24) + 1
// 横轴只标 09:30 / 11:30 / 15:00；11:30 与 13:00 相邻，交界处合并为居中标签。
const INTRADAY_TICK_LABELS = ["09:30", "11:30", "15:00"]
// 标签与中间刻度在 242 根会话网格中的 index（HTML 固定格点绘制）。
const INTRADAY_TICK_INDEX = [0, 120.5, 241]
const INTRADAY_TICK_MARK_INDEX = [60, 181]
const INTRADAY_TICK_STRIP_PX = 16

function isTradingTime(ts: number): boolean {
  const d = new Date(ts * 1000)
  const mins = d.getHours() * 60 + d.getMinutes()
  return TRADING_SESSIONS.some(([s, e]) => mins >= s && mins <= e)
}

function formatTime(ts: number, period: string): string {
  const d = new Date(ts * 1000)
  const pad = (n: number) => String(n).padStart(2, "0")
  const ymd = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
  if (period === "minute") return `${ymd} ${pad(d.getHours())}:${pad(d.getMinutes())}`
  return ymd
}

/** K 线时间轴刻度：日/周 K 显示 yy/mm，月 K 显示年份；相同刻度只显示一次。 */
function formatKlineTick(ts: number, period: string): string {
  const d = new Date(ts * 1000)
  const pad = (n: number) => String(n).padStart(2, "0")
  if (period === "month") return `${d.getFullYear()}`
  return `${String(d.getFullYear() % 100).padStart(2, "0")}/${pad(d.getMonth() + 1)}`
}

/** 分时图时间标签（HH:mm），供时间轴刻度与十字光标共用。 */
function formatIntradayLabel(ts: number): string {
  const d = new Date(ts * 1000)
  const mins = d.getHours() * 60 + d.getMinutes()
  if (!TRADING_SESSIONS.some(([s, e]) => mins >= s && mins <= e)) return ""
  const pad = (n: number) => String(n).padStart(2, "0")
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`
}

/** 成交量价格格式：非正数回 "0"，避免负值把副图右轴撑宽。 */
const VOLUME_PRICE_FORMAT = {
  type: "custom" as const,
  formatter: (v: number) => {
    if (!Number.isFinite(v) || v <= 0) return "0"
    if (v >= 1e8) return (v / 1e8).toFixed(1) + "亿"
    if (v >= 1e4) return (v / 1e4).toFixed(0) + "万"
    return v.toFixed(0)
  },
  minMove: 1,
}

type MaLegendItem = { label: string; color: string; value: string }
type MaLegend = MaLegendItem[]

/** 生成交易日完整分时网格（9:30–11:30、13:00–15:00，含收盘 bar）。 */
function buildSessionGrid(refTime: number): number[] {
  const d = new Date(refTime * 1000)
  const y = d.getFullYear()
  const mo = d.getMonth()
  const da = d.getDate()
  const sessions: [number, number, number, number][] = [
    [9, 30, 11, 30],
    [13, 0, 15, 0],
  ]
  const grid: number[] = []
  for (const [sh, sm, eh, em] of sessions) {
    const end = Math.floor(new Date(y, mo, da, eh, em, 0).getTime() / 1000)
    let t = Math.floor(new Date(y, mo, da, sh, sm, 0).getTime() / 1000)
    while (t <= end) {
      grid.push(t)
      t += 60
    }
  }
  return grid
}

function getLimitPct(symbol: string): number {
  const raw = symbol.trim()
  let code = raw.replace(/\.[A-Za-z]+$/, "")
  code = code.replace(/^(sz|sh|bj)/i, "")

  if (!/^\d{6}$/.test(code)) {
    // 兜底：格式不对时不应该静默返回10%
    return 10
  }

  if (/^(83|87|88|92)\d{4}$/.test(code)) return 30
  if (/^68\d{4}$/.test(code)) return 20
  if (/^30\d{4}$/.test(code)) return 20
  if (/^[46]0\d{4}$/.test(code)) return 10
  if (/^00\d{4}$/.test(code)) return 10
  return 10
}

/** Round to the exchange price tick (A 股 0.01 元，四舍五入）。 */
const roundTick = (p: number) => Math.round(p * 100) / 100

/**
 * 分时量程的上下界。
 *
 * `limitSnapped` = 个股：锚在取整后的**真实涨跌停价**上（交易所把 ±限幅取整到
 * 0.01，例如昨收 15.16 → 涨停 16.68 = +10.03%），封板时现价线才贴得住顶线。
 *
 * 指数/基金/债券没有涨跌停语义，直接按半程百分比算：它们的报价精度也不都是
 * 0.01（ETF 是 0.001），硬按 0.01 取整会让上下界不对称、昨收线偏离 0%——
 * 实测 510300 会画成 +1.91% / -2.06%，中线落在 -0.07%。
 */
function bandPrices(
  preclose: number,
  halfPct: number,
  limitSnapped: boolean
): { up: number; down: number; upPct: number; downPct: number } {
  const rawUp = preclose * (1 + halfPct / 100)
  const rawDown = preclose * (1 - halfPct / 100)
  const up = limitSnapped ? roundTick(rawUp) : rawUp
  const down = limitSnapped ? roundTick(rawDown) : rawDown
  return {
    up,
    down,
    upPct: (up / preclose - 1) * 100,
    downPct: (down / preclose - 1) * 100,
  }
}

/** 指数分时的量程档位（半程百分比）：按当日最大振幅挑最小够用的一档。 */
const INDEX_RANGE_STEPS = [1, 2, 3, 4, 5, 8, 10] as const
/** 曲线与网格线之间留点余量，避免最高/最低点正好压在网格线上。 */
const INDEX_RANGE_HEADROOM = 1.15

/** 只留最后一个交易日的分钟线（分时量程只看当天）。 */
function lastDayCandles(candles: KlineCandle[]): KlineCandle[] {
  const last = candles[candles.length - 1]
  if (!last) return []
  const day = Math.floor(last.time / 86400)
  return candles.filter((c) => Math.floor(c.time / 86400) === day)
}

/**
 * 分时量程（半程百分比）。
 *
 * 只有个股有固定涨跌停（`getLimitPct`）。指数/ETF/可转债的幅度既不是 10% 也不
 * 能从代码推（ETF 有 10% 也有 20%），套一个固定值不是把曲线压成窄带就是被裁，
 * 所以按当日最大振幅挑一档整百分比。
 *
 * 没有昨收（实时行情首帧 / 停牌）时以当日开盘价为基准；连价格都没有则返回最小档。
 */
function intradayHalfPct(
  symbol: string,
  candles: KlineCandle[],
  preclose: number | undefined
): number {
  if (classifySymbol(symbol) === "stock") return getLimitPct(symbol)
  const day = lastDayCandles(candles)
  const base = preclose && preclose > 0 ? preclose : day[0]?.close
  const min = INDEX_RANGE_STEPS[0]
  if (!base || base <= 0) return min
  let maxAbs = 0
  for (const c of day) {
    for (const v of [c.close, c.high, c.low]) {
      if (v == null || v <= 0) continue
      maxAbs = Math.max(maxAbs, Math.abs((v / base - 1) * 100))
    }
  }
  const need = Math.max(maxAbs * INDEX_RANGE_HEADROOM, min)
  return (
    INDEX_RANGE_STEPS.find((step) => step >= need) ??
    INDEX_RANGE_STEPS[INDEX_RANGE_STEPS.length - 1]
  )
}

export default function KlineChart({ data, period, preclose, symbol }: KlineChartProps) {
  // Canvas colors are resolved from CSS variables at creation/draw time, so the
  // chart must be rebuilt when the theme changes; otherwise it keeps the
  // previous theme's palette until period/symbol changes.
  const theme = useUiStore((state) => state.theme)
  const containerRef = useRef<HTMLDivElement>(null)
  const chartRef = useRef<IChartApi | null>(null)
  const candleSeriesRef = useRef<ISeriesApi<"Candlestick"> | null>(null)
  const priceSeriesRef = useRef<ISeriesApi<"Line"> | null>(null)
  const avgPriceSeriesRef = useRef<ISeriesApi<"Line"> | null>(null)
  const pctAnchorSeriesRef = useRef<ISeriesApi<"Line"> | null>(null)
  const volumeSeriesRef = useRef<ISeriesApi<"Histogram"> | null>(null)
  const ma5SeriesRef = useRef<ISeriesApi<"Line"> | null>(null)
  const ma10SeriesRef = useRef<ISeriesApi<"Line"> | null>(null)
  const ma20SeriesRef = useRef<ISeriesApi<"Line"> | null>(null)
  const ma30SeriesRef = useRef<ISeriesApi<"Line"> | null>(null)
  const seriesRefs = useRef<ISeriesApi<"Line">[]>([])
  const priceLinesRef = useRef<IPriceLine[]>([])
  // 光标监听：离开图表时传 null，让外层图例退回最新一根
  const onCrosshairRef = useRef<((info: CrosshairInfo | null) => void) | null>(null)
  // K 线时间轴刻度：记录上一个已显示的月份/年份，避免重复标签
  const klineTickKeyRef = useRef("")
  // K 线最新价虚线（同花顺右轴黄色虚线 + 价格标签）
  const lastPriceLineRef = useRef<IPriceLine | null>(null)
  // K 线主图左上角 MA 图例（同花顺 MA5/MA10/MA20/MA30）
  const [maLegend, setMaLegend] = useState<MaLegend | null>(null)
  // 已上屏的图例 / 每根 bar 的 MA 值（光标移到历史 bar 时图例跟着变）
  const maLegendShownRef = useRef<MaLegend | null>(null)
  const maLegendByTimeRef = useRef<Map<number, MaLegend>>(new Map())
  const latestMaLegendRef = useRef<MaLegend | null>(null)
  const maLegendTimeRef = useRef<number | null>(null)
  // 图表内部布局（HTML 叠层定位用）：左/右价格轴宽、画布宽、主图高。
  // 由 LWC 的尺寸事件 + 容器 ResizeObserver 汇总；值不变时不产生新对象。
  const [chartLayout, setChartLayout] = useState<{
    leftW: number
    rightW: number
    width: number
    mainPaneH: number
  } | null>(null)
  // 会话网格长度（渲染期读取 ref 被 React 19 禁止，故镜像为 state）
  const [gridLen, setGridLen] = useState(0)
  // 供长生命周期的十字光标处理器 / 数据填充读取最新 props。
  const dataRef = useRef<KlineCandle[]>(data)
  const precloseRef = useRef<number | undefined>(preclose)
  const gridRef = useRef<number[]>([])
  const gridDayRef = useRef<number>(-1)
  const axisPinnedRef = useRef(false)
  const precloseAppliedRef = useRef<{ preclose: number; halfPct: number } | null>(null)
  // 分时量程锚点（数据填充 effect 写入，series 的 autoscaleInfoProvider 读取）：
  // 左轴 = 取整后的边界价（个股涨跌停 / 指数自适应档位），右轴 = 对应百分比。
  // 量程钉死 + 像素留白。
  const intradayRangeRef = useRef<{
    left: { minValue: number; maxValue: number }
    right: { minValue: number; maxValue: number }
  } | null>(null)

  const clearPriceLines = useCallback(() => {
    for (const pl of priceLinesRef.current) {
      try {
        candleSeriesRef.current?.removePriceLine(pl)
        priceSeriesRef.current?.removePriceLine(pl)
        pctAnchorSeriesRef.current?.removePriceLine(pl)
      } catch {
        /* ignore */
      }
    }
    priceLinesRef.current = []
  }, [])

  // Expose crosshair listener via imperative handle
  const setCrosshairListener = useCallback((fn: (info: CrosshairInfo | null) => void) => {
    onCrosshairRef.current = fn
  }, [])

  // MA 图例只在值真的变了才重渲染（光标在图上移动时每帧都会算）
  const showMaLegend = useCallback((next: MaLegend | null) => {
    if (!next) return
    const prev = maLegendShownRef.current
    if (prev && prev.length === next.length && prev.every((m, i) => m.value === next[i].value)) {
      return
    }
    maLegendShownRef.current = next
    setMaLegend(next)
  }, [])

  const initIntradayChart = useCallback(() => {
    if (!containerRef.current) return
    const el = containerRef.current

    const chart = createChart(el, {
      // 尺寸由容器决定：autoSize 内部自己挂 ResizeObserver，宽/高变化即重排，
      // 图表面板拖拽、最大化 / 还原都不用外部再手动 applyOptions({ width })。
      autoSize: true,
      // 首帧高度扣掉底部 16px：分时横轴标签由 HTML 接管（容器 pb-4），
      // 不扣的话首帧会多画 16px 再被 ResizeObserver 纠正，看着跳一下。
      width: el.clientWidth,
      height: Math.max(0, el.clientHeight - INTRADAY_TICK_STRIP_PX),
      layout: {
        attributionLogo: false,
        background: { type: ColorType.Solid, color: "transparent" },
        textColor: chartColors.tertiary(),
        fontSize: INTRADAY_FONT_SIZE,
        panes: {
          enableResize: false,
          separatorColor: withAlpha(chartColors.tertiary(), 0.16),
          separatorHoverColor: withAlpha(chartColors.tertiary(), 0.16),
        },
      },
      grid: {
        // 品牌配色：竖网格线用 tertiary 淡化（同花顺样式）
        vertLines: { color: withAlpha(chartColors.tertiary(), 0.16) },
        // 横向网格线关掉：同花顺分时横线固定在 -涨停/-半程/昨收/+半程/+涨停
        // 位置，由 5 条 priceLine 自绘（见数据填充 effect），LWC 自动刻度不保证对齐。
        horzLines: { color: "transparent" },
      },
      crosshair: { mode: CrosshairMode.Magnet },
      // 同花顺分时横轴固定整段交易时段，不支持拖动/缩放（K 线模式不受影响）
      handleScroll: false,
      handleScale: false,
      timeScale: {
        // 分时横轴完全由 HTML 标签接管（见渲染层 INTRADAY_TICK_INDEX），
        // 隐藏 LWC 时间轴，避免自动 tick 位置/刻度短线与同花顺不一致。
        visible: false,
        timeVisible: true,
        secondsVisible: false,
        borderColor: withAlpha(chartColors.tertiary(), 0.16),
        // 边缘 tick 标签内移对齐：9:30（最左）左对齐、15:00（最右）右对齐，
        // 避免标签被 canvas 边缘裁掉（如 15:00 只显示 “15:”）。
        fixLeftEdge: true,
        fixRightEdge: true,
      },
      localization: {
        timeFormatter: (time: Time) => formatIntradayLabel(time as number),
        // 隐藏 LWC 自动价格刻度（位置由 nice-tick 决定，不保证落在网格线上）：
        // 网格线位置的价格/百分比标签由 priceLine 的 axisLabel 提供。
        tickmarksPriceFormatter: (prices: readonly number[]) => prices.map(() => " "),
        tickmarksPercentageFormatter: (prices: readonly number[]) => prices.map(() => " "),
      },
      rightPriceScale: {
        borderVisible: false,
        // 量程由 series 的 autoscaleInfoProvider 钉死，保持 autoScale。
        autoScale: true,
        // 留白交给 autoscaleInfoProvider 的像素 margins，保持恒定。
        scaleMargins: { top: 0, bottom: 0 },
      },
      leftPriceScale: {
        visible: true,
        borderVisible: false,
        autoScale: true,
        scaleMargins: { top: 0, bottom: 0 },
      },
    })

    // 同花顺复刻：现价白线（1px），十字光标无圆点 marker（同花顺分时是纯十字线）
    priceSeriesRef.current = chart.addSeries(LineSeries, {
      color: chartColors.primary(),
      lineWidth: 1,
      priceScaleId: "left",
      crosshairMarkerVisible: false,
      lastValueVisible: false,
      priceLineVisible: false,
      priceFormat: { type: "price", precision: 2, minMove: 0.01 },
    })

    // 同花顺复刻：均价线黄色实线（VWAP）。指数没有均价概念（点位按成交量加权
    // 没有意义），不建这条线，数据填充阶段会跳过；ETF/可转债是可交易的，照画。
    if (classifySymbol(symbol) !== "index") {
      avgPriceSeriesRef.current = chart.addSeries(LineSeries, {
        color: chartColors.warning(),
        lineWidth: 1,
        priceScaleId: "left",
        crosshairMarkerVisible: false,
        lastValueVisible: false,
        priceLineVisible: false,
        priceFormat: { type: "price", precision: 2, minMove: 0.01 },
      })
    }

    pctAnchorSeriesRef.current = chart.addSeries(LineSeries, {
      color: "transparent",
      priceScaleId: "right",
      crosshairMarkerVisible: false,
      lastValueVisible: false,
      priceLineVisible: false,
      priceFormat: {
        type: "custom",
        // 同花顺百分比轴：正数带 “+”，0 不带（同花顺昨收处显示 0.00%）
        formatter: (v: number) => `${v > 0 ? "+" : ""}${v.toFixed(2)}%`,
        minMove: 0.01,
      },
    })

    // 分时量程 + 像素留白：价格轴（左）/百分比轴（右）量程由 intradayRangeRef 钉死为
    // 取整后的 [跌停, 涨停]，上下各留 INTRADAY_AXIS_MARGIN_PX —— 恰好容纳一个轴标签盒，
    // 恒定不随 pane 高度/分辨率漂移（scaleMargins 百分比做不到）。官方机制：
    // autoscaleInfoProvider 返回的 margins 单位是像素，叠加在 scaleMargins 之上
    // （见 price-scale.ts 的 _topMarginPx = scaleMargins.top×height + marginAbove）。
    const INTRADAY_AUTOSCALE_MARGINS = {
      above: INTRADAY_AXIS_MARGIN_PX,
      below: INTRADAY_AXIS_MARGIN_PX,
    }
    priceSeriesRef.current.applyOptions({
      autoscaleInfoProvider: () => {
        const r = intradayRangeRef.current?.left
        if (r) return { priceRange: r, margins: INTRADAY_AUTOSCALE_MARGINS }
        // 昨收还没到（实时行情首帧 / 停牌）时不能返回 null：null 会让该 series
        // 完全不参与 autoscale，左轴只剩均价的窄区间，现价线会被裁成竖刺。
        const closes = dataRef.current
          .map((c) => c.close)
          .filter((v): v is number => Number.isFinite(v))
        if (closes.length === 0) return null
        const min = Math.min(...closes)
        const max = Math.max(...closes)
        const pad = Math.max((max - min) * 0.08, max * 0.002)
        return {
          priceRange: { minValue: min - pad, maxValue: max + pad },
          margins: INTRADAY_AUTOSCALE_MARGINS,
        }
      },
    })
    pctAnchorSeriesRef.current.applyOptions({
      autoscaleInfoProvider: () => {
        const r = intradayRangeRef.current?.right
        if (r) return { priceRange: r, margins: INTRADAY_AUTOSCALE_MARGINS }
        // 没有昨收时仍按量程撑开百分比轴，避免退化成 ±0.5% 的默认量程。
        const halfPct = intradayHalfPct(symbol, dataRef.current, precloseRef.current)
        return {
          priceRange: { minValue: -halfPct, maxValue: halfPct },
          margins: INTRADAY_AUTOSCALE_MARGINS,
        }
      },
    })

    chart.addPane(true)

    volumeSeriesRef.current = chart.addSeries(
      HistogramSeries,
      {
        priceScaleId: "right",
        lastValueVisible: false,
        priceLineVisible: false,
        priceFormat: VOLUME_PRICE_FORMAT,
      },
      1
    )

    // 分时主图 : 成交量副图 ≈ 2.5 : 1，按比例缩放。
    chart.panes()[0].setStretchFactor(300)
    chart.panes()[1].setStretchFactor(120)

    chart.priceScale("right", 1).applyOptions({
      borderVisible: false,
      autoScale: true,
      // bottom 归 0：量柱坐到底线上，同时避开官方轴宽估算把负值估成超长标签
      // （否则右轴被撑宽，主图右侧凭空少一截）。
      scaleMargins: { top: 0.12, bottom: 0 },
    })

    // 成交量副图基线（0 线），同花顺副图底部淡线（品牌 tertiary 淡化）
    volumeSeriesRef.current.createPriceLine({
      price: 0,
      color: withAlpha(chartColors.tertiary(), 0.35),
      lineStyle: LineStyle.Dashed,
      lineWidth: 1,
      axisLabelVisible: false,
    })

    chart.subscribeCrosshairMove((param) => {
      const cb = onCrosshairRef.current
      if (!param.point || param.time === undefined || param.seriesData.size === 0) {
        // 光标离开图表：图例退回最新一根
        cb?.(null)
        return
      }
      const ts = param.time as number
      const c = dataRef.current.find((d) => d.time === ts)
      if (!c) return
      const pc = precloseRef.current
      const chgRate = pc ? ((c.close - pc) / pc) * 100 : (c.change_rate ?? 0)
      cb?.({
        time: formatIntradayLabel(ts),
        open: c.open?.toFixed(2) || "-",
        high: c.high?.toFixed(2) || "-",
        low: c.low?.toFixed(2) || "-",
        close: c.close?.toFixed(2) || "-",
        volume: formatCompactNumber(c.volume || 0),
        change: chgRate >= 0 ? `+${chgRate.toFixed(2)}%` : `${chgRate.toFixed(2)}%`,
        changeNum: chgRate,
      })
    })

    chartRef.current = chart
  }, [symbol])

  const initKlineChart = useCallback(() => {
    if (!containerRef.current) return
    const el = containerRef.current

    const chart = createChart(el, {
      autoSize: true,
      width: el.clientWidth,
      height: el.clientHeight,
      layout: {
        attributionLogo: false,
        background: { type: ColorType.Solid, color: "transparent" },
        textColor: chartColors.tertiary(),
        fontSize: 12,
        panes: {
          enableResize: false,
          separatorColor: withAlpha(chartColors.tertiary(), 0.16),
          separatorHoverColor: withAlpha(chartColors.tertiary(), 0.16),
        },
      },
      grid: {
        // 品牌配色：网格/边框用 tertiary 淡化（同花顺样式）
        vertLines: { color: withAlpha(chartColors.tertiary(), 0.12) },
        horzLines: { color: withAlpha(chartColors.tertiary(), 0.12) },
      },
      crosshair: { mode: CrosshairMode.Magnet },
      timeScale: {
        timeVisible: period === "minute",
        secondsVisible: false,
        borderColor: withAlpha(chartColors.tertiary(), 0.16),
        // 同花顺复刻：日K/周K 标 yy/mm，月K 标年份，同月只显示一次
        tickMarkFormatter: (time: Time) => {
          const key = formatKlineTick(time as number, period)
          if (key === klineTickKeyRef.current) return " "
          klineTickKeyRef.current = key
          return key
        },
      },
      localization: {
        // Crosshair vertical-line label on the time axis uses timeFormatter,
        // not tickMarkFormatter — keep them consistent with the custom axis.
        timeFormatter: (time: Time) => formatTime(time as number, period),
      },
      rightPriceScale: {
        borderColor: withAlpha(chartColors.tertiary(), 0.16),
        autoScale: true,
        // 顶部给 MA 图例留一行余量（面板再矮图例也不压 K 线）
        scaleMargins: {
          top: 0.1,
          bottom: 0.08,
        },
      },
      leftPriceScale: {
        visible: false,
      },
    })

    candleSeriesRef.current = chart.addSeries(CandlestickSeries, {
      upColor: chartColors.up(),
      downColor: chartColors.down(),
      borderUpColor: chartColors.up(),
      borderDownColor: chartColors.down(),
      wickUpColor: chartColors.up(),
      wickDownColor: chartColors.down(),
      priceScaleId: "right",
      priceFormat: { type: "price", precision: 2, minMove: 0.01 },
      // 最新价虚线/标签由下方 createPriceLine 统一绘制（同花顺式，
      // priceLineVisible 默认 true 会多画一条同价位的绿色标签）。
      lastValueVisible: false,
      priceLineVisible: false,
    })

    const maConfig = [
      { ref: ma5SeriesRef, color: chartColors.ma5(), label: "MA5" },
      { ref: ma10SeriesRef, color: chartColors.ma10(), label: "MA10" },
      { ref: ma20SeriesRef, color: chartColors.ma20(), label: "MA20" },
      { ref: ma30SeriesRef, color: chartColors.ma30(), label: "MA30" },
    ] as const
    seriesRefs.current = maConfig.map(({ ref, color }) => {
      const series = chart.addSeries(LineSeries, {
        color,
        lineWidth: 1,
        priceScaleId: "right",
        crosshairMarkerVisible: false,
        lastValueVisible: false,
        priceLineVisible: false,
        priceFormat: { type: "price", precision: 2, minMove: 0.01 },
      })
      ref.current = series
      return series
    })

    chart.addPane(true)

    volumeSeriesRef.current = chart.addSeries(
      HistogramSeries,
      {
        priceScaleId: "right",
        lastValueVisible: false,
        priceLineVisible: false,
        priceFormat: VOLUME_PRICE_FORMAT,
      },
      1
    )

    // K 线主图 : 成交量副图 ≈ 3.2 : 1。
    chart.panes()[0].setStretchFactor(320)
    chart.panes()[1].setStretchFactor(100)

    chart.priceScale("right", 1).applyOptions({
      borderVisible: false,
      autoScale: true,
      // bottom 归 0：一是量柱坐到底线，二是避开 LWC 轴宽估算把越界负值格式成长串，
      // 否则副图把整条右轴撑到 ~88px，主图右边白掉一大块。
      scaleMargins: {
        top: 0.12,
        bottom: 0,
      },
    })

    chart.subscribeCrosshairMove((param) => {
      const cb = onCrosshairRef.current
      if (!param.point || param.time === undefined || param.seriesData.size === 0) {
        // 光标离开图表：MA 图例与图例条都退回最新一根
        maLegendTimeRef.current = null
        showMaLegend(latestMaLegendRef.current)
        cb?.(null)
        return
      }
      const ts = param.time as number
      const c = dataRef.current.find((d) => d.time === ts)
      if (!c) return
      // MA 图例跟随光标：悬停历史 bar 时显示该日的均线值（同花顺行为）
      maLegendTimeRef.current = ts
      showMaLegend(maLegendByTimeRef.current.get(ts) ?? latestMaLegendRef.current)
      const chgRate = c.change_rate ?? 0
      cb?.({
        time: formatTime(ts, period),
        open: c.open?.toFixed(2) || "-",
        high: c.high?.toFixed(2) || "-",
        low: c.low?.toFixed(2) || "-",
        close: c.close?.toFixed(2) || "-",
        volume: formatCompactNumber(c.volume || 0),
        change: chgRate >= 0 ? `+${chgRate.toFixed(2)}%` : `${chgRate.toFixed(2)}%`,
        changeNum: chgRate,
      })
    })

    chartRef.current = chart
  }, [period, showMaLegend])

  // 汇总图表内部布局（轴宽 / 主图高度）给 HTML 叠层定位用。
  // 值没变就不产生新对象：拖动分隔条时这个回调每帧都跑，一次多余的
  // setState 就是整张图表叠层重渲染一次。
  const syncLayout = useCallback(() => {
    const chart = chartRef.current
    const el = containerRef.current
    if (!chart || !el) return
    const next = {
      leftW: chart.priceScale("left", 0).width(),
      rightW: chart.priceScale("right", 0).width(),
      width: el.clientWidth,
      mainPaneH: chart.panes()[0]?.getHeight() ?? 0,
    }
    setChartLayout((prev) =>
      prev &&
      prev.leftW === next.leftW &&
      prev.rightW === next.rightW &&
      prev.width === next.width &&
      prev.mainPaneH === next.mainPaneH
        ? prev
        : next
    )
  }, [])

  // Chart lifecycle: create the chart + series once per (period, symbol).
  // Deliberately independent of `data` so streaming ticks don't re-create the
  // chart or re-fit the axis — the intraday time axis is pre-drawn and stream
  // data fills values in place (see the data-fill effect below).
  useEffect(() => {
    if (!containerRef.current) return

    // Reset per-(period, symbol) state for a fresh chart.
    clearPriceLines()
    chartRef.current?.remove()
    chartRef.current = null
    candleSeriesRef.current = null
    priceSeriesRef.current = null
    avgPriceSeriesRef.current = null
    pctAnchorSeriesRef.current = null
    volumeSeriesRef.current = null
    ma5SeriesRef.current = null
    ma10SeriesRef.current = null
    ma20SeriesRef.current = null
    ma30SeriesRef.current = null
    seriesRefs.current = []
    gridRef.current = []
    gridDayRef.current = -1
    axisPinnedRef.current = false
    precloseAppliedRef.current = null
    // 清掉旧标的的分时量程，避免沿用上一只股票的涨跌停区间。
    intradayRangeRef.current = null
    klineTickKeyRef.current = ""
    lastPriceLineRef.current = null
    maLegendShownRef.current = null
    maLegendByTimeRef.current = new Map()
    latestMaLegendRef.current = null
    maLegendTimeRef.current = null
    setMaLegend(null)
    setGridLen(0)
    // 清掉上一张图的布局尺寸。
    setChartLayout(null)

    if (period === "minute") {
      initIntradayChart()
    } else {
      initKlineChart()
    }

    const chart = chartRef.current
    // 分时图随尺寸变化重新铺满；K 线保留用户缩放/平移。
    const handleSizeChange = () => {
      if (period === "minute") chart?.timeScale().fitContent()
      syncLayout()
    }
    chart?.timeScale().subscribeSizeChange(handleSizeChange)
    syncLayout()

    return () => {
      chart?.timeScale().unsubscribeSizeChange(handleSizeChange)
      clearPriceLines()
      chartRef.current?.remove()
      chartRef.current = null
      candleSeriesRef.current = null
      priceSeriesRef.current = null
      avgPriceSeriesRef.current = null
      pctAnchorSeriesRef.current = null
      volumeSeriesRef.current = null
      ma5SeriesRef.current = null
      ma10SeriesRef.current = null
      ma20SeriesRef.current = null
      ma30SeriesRef.current = null
      seriesRefs.current = []
    }
  }, [period, symbol, theme, initIntradayChart, initKlineChart, clearPriceLines, syncLayout])

  // Keep prop mirrors in sync for the long-lived crosshair handler (the chart
  // is created once and must not depend on `data`/`preclose`).
  useEffect(() => {
    dataRef.current = data
    precloseRef.current = preclose
  }, [data, preclose])

  // 图表尺寸由 LWC 的 autoSize 自己跟；这里只负责重算叠层布局（轴宽、主图高度）。
  // 高度变化不会触发 timeScale 的 sizeChange，所以仍需一个容器 ResizeObserver，
  // 用 rAF 合帧：连续拖分隔条时一帧只算一次。
  useEffect(() => {
    const el = containerRef.current
    if (!el) return
    let rafId: number | null = null
    const ro = new ResizeObserver(() => {
      if (rafId !== null) return
      rafId = requestAnimationFrame(() => {
        rafId = null
        syncLayout()
      })
    })
    ro.observe(el)
    return () => {
      ro.disconnect()
      if (rafId !== null) cancelAnimationFrame(rafId)
    }
  }, [period, symbol, theme, syncLayout])

  // Data fill: intraday pre-draws the full-session grid and fills values as the
  // stream arrives; kline applies a full snapshot each tick. Never re-creates
  // the chart, so the time axis stays stable across stream ticks.
  useEffect(() => {
    const chart = chartRef.current
    if (!chart) return
    if (data.length === 0) return

    // Deduplicate by time — lightweight-charts requires strictly ascending timestamps
    const deduped = (() => {
      const seen = new Map<number, KlineCandle>()
      for (const c of data) seen.set(c.time, c)
      return [...seen.values()].sort((a, b) => a.time - b.time)
    })()
    if (deduped.length === 0) return

    if (period === "minute") {
      // ---- Intraday: pre-drawn full-session axis, fill on stream ----
      const price = priceSeriesRef.current
      const avgPrice = avgPriceSeriesRef.current
      const volume = volumeSeriesRef.current
      const pctAnchor = pctAnchorSeriesRef.current
      if (!price || !volume || !pctAnchor) return

      // 个股的涨跌停边界要取整，其他标的直接按百分比算（见 bandPrices）
      const hasPriceLimit = classifySymbol(symbol) === "stock"

      // Only trading-hour candles, single day = the last candle's day.
      const trading = deduped.filter((c) => isTradingTime(c.time))
      if (trading.length === 0) return
      const lastDay = Math.floor(trading[trading.length - 1].time / 86400)
      const dayCandles = trading.filter((c) => Math.floor(c.time / 86400) === lastDay)
      const candleMap = new Map<number, KlineCandle>(dayCandles.map((c) => [c.time, c]))

      // (Re)build the full-session grid when the trading day changes / first time.
      if (gridDayRef.current !== lastDay) {
        gridRef.current = buildSessionGrid(dayCandles[dayCandles.length - 1].time)
        gridDayRef.current = lastDay
        setGridLen(gridRef.current.length)
        axisPinnedRef.current = false
        precloseAppliedRef.current = null
      }
      const grid = gridRef.current
      if (grid.length === 0) return

      // Price line over the full grid — whitespace where no candle has arrived.
      price.setData(
        grid.map((t) => {
          const c = candleMap.get(t)
          return { time: t as Time, value: c ? c.close : (undefined as unknown as number) }
        })
      )

      // VWAP (cumulative), reset at day boundaries; whitespace for future minutes.
      // 指数没有均价线（点位乘成交量加权没有意义），avgPrice 为 null 时整段跳过。
      let cumValue = 0
      let cumVolume = 0
      let prevDay = -1
      avgPrice?.setData(
        grid.map((t) => {
          const c = candleMap.get(t)
          if (!c) return { time: t as Time, value: undefined as unknown as number }
          const currDay = Math.floor(c.time / 86400)
          if (currDay !== prevDay) {
            cumValue = 0
            cumVolume = 0
            prevDay = currDay
          }
          cumValue += c.close * (c.volume || 0)
          cumVolume += c.volume || 0
          return {
            time: t as Time,
            value: cumVolume > 0 ? cumValue / cumVolume : c.close,
          }
        })
      )

      // 分时量柱按相邻分钟涨跌着色，首根用昨收兜底；未来分钟留空。
      let prevMinuteClose: number | undefined
      volume.setData(
        grid.map((t) => {
          const c = candleMap.get(t)
          if (!c) return { time: t as Time, value: undefined as unknown as number }
          const baseline = prevMinuteClose ?? precloseRef.current ?? c.close
          prevMinuteClose = c.close
          const color =
            c.close > baseline
              ? withAlpha(chartColors.up(), 0.55)
              : c.close < baseline
                ? withAlpha(chartColors.down(), 0.55)
                : withAlpha(chartColors.tertiary(), 0.35)
          return { time: t as Time, value: c.volume || 0, color }
        })
      )

      // 百分比轴锚点覆盖全网格边界，与价格轴对齐。
      {
        const halfPct = intradayHalfPct(symbol, dayCandles, precloseRef.current)
        const pc = precloseRef.current
        const lim = pc && pc > 0 ? bandPrices(pc, halfPct, hasPriceLimit) : null
        const upPct = lim ? lim.upPct : halfPct
        const downPct = lim ? lim.downPct : -halfPct
        pctAnchor.setData([
          { time: grid[0] as Time, value: downPct },
          { time: grid[grid.length - 1] as Time, value: upPct },
        ])
      }

      if (!axisPinnedRef.current) {
        chart.timeScale().fitContent()
        axisPinnedRef.current = true
      }

      // 以昨收居中、上下对称等分涨跌停网格；昨收线用 warning 色虚线。
      // 量程取决于（昨收, 半程幅度），任一变化时重画网格线。
      const halfPct = intradayHalfPct(symbol, dayCandles, preclose)
      const applied = precloseAppliedRef.current
      const stale = applied === null || applied.preclose !== preclose || applied.halfPct !== halfPct
      if (preclose && preclose > 0 && stale) {
        clearPriceLines()
        const lim = bandPrices(preclose, halfPct, hasPriceLimit)
        const { upPct, downPct } = lim
        const gridColor = withAlpha(chartColors.tertiary(), 0.35)
        const preCloseColor = chartColors.warning()
        const n = PRICE_GRID_HALF_SEGMENTS * 2
        for (let i = 0; i <= n; i++) {
          const pct = downPct + ((upPct - downPct) * i) / n
          const isPreClose = i === n / 2
          const color = isPreClose ? preCloseColor : gridColor
          priceLinesRef.current.push(
            price.createPriceLine({
              price: preclose + (pct / 100) * preclose,
              color,
              lineStyle: LineStyle.Dashed,
              lineWidth: 1,
              axisLabelVisible: true,
            })
          )
          priceLinesRef.current.push(
            pctAnchor.createPriceLine({
              price: pct,
              color,
              lineStyle: LineStyle.Dashed,
              lineWidth: 1,
              axisLabelVisible: true,
            })
          )
        }
        // 自定义量程由 series 的 autoscaleInfoProvider 读取该 ref。
        intradayRangeRef.current = {
          left: { minValue: lim.down, maxValue: lim.up },
          right: { minValue: downPct, maxValue: upPct },
        }
        precloseAppliedRef.current = { preclose, halfPct }
      }
    } else {
      // K 线（日/周/月）使用完整快照填充。
      const candle = candleSeriesRef.current
      const volume = volumeSeriesRef.current
      if (!candle || !volume) return

      candle.setData(
        deduped.map((c) => ({
          time: c.time as Time,
          open: c.open ?? c.close,
          high: c.high ?? c.close,
          low: c.low ?? c.close,
          close: c.close,
        }))
      )
      volume.setData(
        deduped.map((c) => ({
          time: c.time as Time,
          value: c.volume || 0,
          color:
            c.close >= (c.open ?? c.close)
              ? withAlpha(chartColors.up(), 0.3)
              : withAlpha(chartColors.down(), 0.3),
        }))
      )

      // 均线（MA5/10/20/30），同时记录每根 bar 的均线值供图例使用。
      const closes = deduped.map((c) => c.close)
      const maPeriods = [5, 10, 20, 30] as const
      const legendColors = [
        chartColors.ma5(),
        chartColors.ma10(),
        chartColors.ma20(),
        chartColors.ma30(),
      ]
      const maValuesByTime = new Map<number, (number | null)[]>()
      const rollingSums = [0, 0, 0, 0]
      maPeriods.forEach((p, idx) => {
        const series = seriesRefs.current[idx]
        const points: { time: Time; value: number }[] = []
        for (let i = 0; i < closes.length; i++) {
          rollingSums[idx] += closes[i]
          if (i >= p) rollingSums[idx] -= closes[i - p]
          if (i < p - 1) continue
          const v = rollingSums[idx] / p
          points.push({ time: deduped[i].time as Time, value: v })
          const row = maValuesByTime.get(deduped[i].time) ?? [null, null, null, null]
          row[idx] = v
          maValuesByTime.set(deduped[i].time, row)
        }
        if (series) series.setData(points)
      })

      // MA 图例：均线未成型的前几根显示 "-"。
      const nextMaLegendByTime = new Map<number, MaLegend>()
      for (const c of deduped) {
        const row = maValuesByTime.get(c.time) ?? [null, null, null, null]
        nextMaLegendByTime.set(
          c.time,
          maPeriods.map((p, idx) => ({
            label: `MA${p}`,
            color: legendColors[idx],
            value: row[idx] != null ? (row[idx] as number).toFixed(2) : "-",
          }))
        )
      }
      maLegendByTimeRef.current = nextMaLegendByTime
      latestMaLegendRef.current = nextMaLegendByTime.get(deduped[deduped.length - 1].time) ?? null
      // 光标悬停时保持历史 bar 的图例。
      const hoveredTs = maLegendTimeRef.current
      showMaLegend(
        (hoveredTs != null ? maLegendByTimeRef.current.get(hoveredTs) : undefined) ??
          latestMaLegendRef.current
      )

      // 最新价虚线跟随最新 bar 更新。
      const lastCandle = deduped[deduped.length - 1]
      if (lastCandle) {
        if (!lastPriceLineRef.current) {
          lastPriceLineRef.current = candle.createPriceLine({
            price: lastCandle.close,
            color: chartColors.warning(),
            lineStyle: LineStyle.Dashed,
            lineWidth: 1,
            axisLabelVisible: true,
          })
        } else {
          lastPriceLineRef.current.applyOptions({ price: lastCandle.close })
        }
      }

      clearPriceLines()
      // 首次填充时按绘图区宽度设置可见区间；后续流式刷新不重置用户视角。
      if (!axisPinnedRef.current) {
        const chartW = containerRef.current?.clientWidth ?? 0
        // 轴宽可能尚未测量，用常见宽度兜底。
        const axisW = chart.priceScale("right", 0).width() || 56
        const plotW = Math.max(120, chartW - axisW)
        const spacing = period === "month" ? 7 : 5
        const maxVisible = period === "month" ? 60 : 120
        const visible = Math.min(Math.max(Math.round(plotW / spacing), 24), maxVisible)
        const to = deduped.length - 1
        // 左侧留 4 根空白避免首个时间标签被裁切。
        const from = Math.max(to - visible + 1 - 4, -4)
        chart.timeScale().setVisibleLogicalRange({ from, to })
        axisPinnedRef.current = true
      }
    }
  }, [data, period, symbol, preclose, theme, clearPriceLines, showMaLegend])

  // 向 KlineDrawer 暴露十字光标 ref 与监听器。
  useEffect(() => {
    const statics = getKlineChartStatics()
    statics.__crosshairRef = onCrosshairRef
    statics.setCrosshairListener = setCrosshairListener
    statics.chartRef = chartRef
  }, [onCrosshairRef, setCrosshairListener, chartRef])

  // 挂载时恢复外部十字光标监听器。
  useEffect(() => {
    const pending = getKlineChartStatics().__pendingCrosshairListener
    if (pending) {
      onCrosshairRef.current = pending
    }
  }, [])

  return (
    <div
      className="relative h-full w-full"
      role="img"
      aria-label={`${symbol} ${period === "minute" ? "分时" : "K 线"}图`}
    >
      {/* K 线主图左上角 MA 图例（同花顺样式：整行与均线同色；分时图不显示）。
          右侧让出价格轴宽，窄面板时自动折行，不会压到轴标签；
          pointer-events-none 避免挡住图表顶部的十字光标。 */}
      {period !== "minute" && maLegend && (
        <div
          className="font-number text-caption pointer-events-none absolute top-1.5 left-2 z-10 flex flex-wrap items-center gap-x-3 gap-y-0.5"
          style={{ right: (chartLayout?.rightW ?? 0) + 4 }}
        >
          {maLegend.map((m) => (
            <span key={m.label} className="flex items-center gap-1" style={{ color: m.color }}>
              {m.label}: <span className="font-semibold">{m.value}</span>
            </span>
          ))}
        </div>
      )}
      {/* K 线 VOL 副图左上角标注（同花顺样式）：主图高度随面板变，位置不能写死 */}
      {period !== "minute" && chartLayout && chartLayout.mainPaneH > 0 && (
        <span
          className="font-number text-secondary text-caption pointer-events-none absolute left-1 z-10"
          style={{ top: chartLayout.mainPaneH + 1 }}
        >
          VOL
        </span>
      )}
      {/* 分时横轴：同花顺四格刻度 + 3 个整点标签，按 242 根网格固定格点
          像素级定位（标签 index 0/120.5/241 → 9:30/11:30/15:00；
          四格中间格界 60/181 → 10:30/14:00 只画刻度短线）。
          首尾贴边（左对齐/右对齐），中间居中；LWC 时间轴已隐藏。 */}
      {period === "minute" && chartLayout && gridLen > 1 && (
        <div className="pointer-events-none absolute bottom-0 left-0 z-10 h-4 w-full">
          {/* 四格中间格界的刻度短线（10:30 / 14:00，无文字） */}
          {INTRADAY_TICK_MARK_INDEX.map((idx) => {
            const plotW = Math.max(1, chartLayout.width - chartLayout.leftW - chartLayout.rightW)
            const x = chartLayout.leftW + ((idx + 0.5) / gridLen) * plotW
            return (
              <span
                key={`mark-${idx}`}
                className="bg-tertiary/50 absolute bottom-0 h-1.5 w-px"
                style={{ left: x }}
              />
            )
          })}
          {INTRADAY_TICK_INDEX.map((idx, k) => {
            // bar 中心横坐标。
            const plotW = Math.max(1, chartLayout.width - chartLayout.leftW - chartLayout.rightW)
            const x = chartLayout.leftW + ((idx + 0.5) / gridLen) * plotW
            return (
              <span
                key={idx}
                className="font-number text-secondary text-caption absolute top-0"
                style={{
                  left: x,
                  transform:
                    k === 0
                      ? "none"
                      : k === INTRADAY_TICK_INDEX.length - 1
                        ? "translateX(-100%)"
                        : "translateX(-50%)",
                }}
              >
                {INTRADAY_TICK_LABELS[k]}
              </span>
            )
          })}
        </div>
      )}
      {/* 分时图的横轴标签由 HTML 接管，底部留 16px 给它们；K 线图占满整个容器 */}
      <div ref={containerRef} className={`h-full w-full${period === "minute" ? "pb-4" : ""}`} />
    </div>
  )
}
