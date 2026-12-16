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

// Shanghai/Shenzhen morning+afternoon sessions (minutes since midnight).
// 区间含 11:30 / 15:00 收盘 bar：选股宝把午盘收盘标在 11:30、全天收盘标在 15:00。
const TRADING_SESSIONS = [
  [570, 690], // 9:30 - 11:30
  [780, 900], // 13:00 - 15:00
]

// ---- 同花顺分时图复刻参数 ----
// 价格轴网格：昨收居中，向上/向下各 `PRICE_GRID_HALF_SEGMENTS` 格，
// 默认 2 格 → 全场 5 条横线（跌停、-半程、昨收、+半程、涨停）。
// 对应同花顺手机端“分时坐标格数 5 格”；改成 3 即为 7 格（8 条线）。
const PRICE_GRID_HALF_SEGMENTS = 2
// 分时主图字号（layout.fontSize 与 y 轴留白共用，单一来源）
const INTRADAY_FONT_SIZE = 12
// 分时 y 轴上下留白（CSS 像素；DPR 无关 —— LWC 内部按 devicePixelRatio 位图缩放坐标）。
// 几何下限 = 轴标签盒高的一半：盒高 = fontSize×17/12（fontSize + 上下各 2.5/12×fontSize
// 的 padding，见官方 price-axis-renderer-options-provider），12px 字号 → 盒高 17px、半高 8.5px。
// ceil(8.5)+1 = 10px：任何 pane 高度 / DPR 下标签盒都不顶、不裁画布边缘，且留白压到最小。
// 用像素而不用 scaleMargins 百分比：留白恒定，不随 pane 高度漂移（同花顺式）。
const INTRADAY_AXIS_MARGIN_PX = Math.ceil((INTRADAY_FONT_SIZE * 17) / 24) + 1
// 网格/昨收线的具体颜色取品牌 token（动态读取，见数据填充 effect），
// 样式固定为同花顺式虚线：普通网格浅色虚线、昨收黄色系虚线。
// 时间轴只标注三个时间（同花顺分时图横轴样式）：09:30 / 11:30 / 15:00。
// 全场分为四格，中间格界（10:30、14:00）只画刻度短线不标文字。
// 注意不能用 11:30 与 13:00 两个独立标签：两格在 242 根网格中相邻
// （120/121），标签会完全重叠 —— 故交界处合并为位置居中的单一标签。
const INTRADAY_TICK_LABELS = ["09:30", "11:30", "15:00"]
// 上述标签在 242 根会话网格中的 index（0/120.5/241）：
// 9:30=0、午休交界=120.5（11:30=120 与 13:00=121 的中点）、15:00=241。
// 全场分为四格：上午 09:30→10:30→11:30、下午 13:00→14:00→15:00；
// 中间格界（10:30=60、14:00=181）只画刻度短线、不标文字
// （INTRADAY_TICK_MARK_INDEX，见渲染层）。
// 标签由 HTML 在固定格点绘制（不依赖 LWC tick 选择），保证像素级对齐。
const INTRADAY_TICK_INDEX = [0, 120.5, 241]
const INTRADAY_TICK_MARK_INDEX = [60, 181]
// 分时图的横轴标签由 HTML 接管，底部留出这么高的条带给它们（与 pb-4 对应）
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

/**
 * K 线（日/周/月）时间轴刻度标签 —— 同花顺复刻：
 * 日K/周K 在月初 bar 显示 `yy/mm`（如 25/01），月K 显示年份。
 * 相邻同月/同年只显示一次（`klineTickKeyRef` 过滤），
 * 十字光标浮窗仍走 `formatTime`（完整日期）。
 */
function formatKlineTick(ts: number, period: string): string {
  const d = new Date(ts * 1000)
  const pad = (n: number) => String(n).padStart(2, "0")
  if (period === "month") return `${d.getFullYear()}`
  return `${String(d.getFullYear() % 100).padStart(2, "0")}/${pad(d.getMonth() + 1)}`
}

/**
 * Format an intraday timestamp for the time axis / crosshair label.
 * 分时图只画一个交易日，时刻本身已经足够定位，不需要再带日期；
 * 复用给 `tickMarkFormatter` 与 `localization.timeFormatter`，保证两处一致。
 */
function formatIntradayLabel(ts: number): string {
  // Gap / whitespace point — only render if within trading hours
  const d = new Date(ts * 1000)
  const mins = d.getHours() * 60 + d.getMinutes()
  if (!TRADING_SESSIONS.some(([s, e]) => mins >= s && mins <= e)) return ""
  const pad = (n: number) => String(n).padStart(2, "0")
  return `${pad(d.getHours())}:${pad(d.getMinutes())}`
}

/**
 * 成交量副图的价格格式。
 * 负值（及非有限值）一律回 "0"：LWC 计算右轴宽度时会把越界的光标标签也格式化一遍
 * （副图底部的估计值是负数），落回 `v.toFixed(0)` 会得到 "-34000000" 这种长串，
 * 把整条右轴撑宽 30px+，主图右侧就多出一块空白。
 */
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

/**
 * Build the full intraday time grid for the local trading day containing
 * `refTime`: every trading minute 9:30–11:30 and 13:00–15:00 (242 points).
 *
 * The grid is pre-populated as whitespace on the chart so the time axis is
 * drawn once for the whole session; stream data then fills values in place
 * instead of re-creating the chart / re-fitting the axis on every tick.
 *
 * Minute convention matches `isTradingTime` — the session is inclusive of the
 * 11:30 / 15:00 close bars, since the upstream feed stamps the last bar of
 * each session at those times (not at 11:29 / 14:59).
 */
function buildSessionGrid(refTime: number): number[] {
  const d = new Date(refTime * 1000)
  const y = d.getFullYear()
  const mo = d.getMonth()
  const da = d.getDate()
  // [startH, startM, endH, endM] — end inclusive, matching isTradingTime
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
  // 去掉后缀 (.SZ/.sh/.BJ 等，大小写都要匹配)
  let code = raw.replace(/\.[A-Za-z]+$/, "")
  // 去掉前缀 (sz/sh/bj，大小写都要匹配)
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
  // Mirrors of props read inside the long-lived crosshair handler / data fill,
  // kept in refs so chart creation does not depend on `data`/`preclose`.
  const dataRef = useRef<KlineCandle[]>(data)
  const precloseRef = useRef<number | undefined>(preclose)
  // Intraday full-session grid + bookkeeping for the pre-drawn axis.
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
        // Crosshair vertical-line label on the time axis uses timeFormatter,
        // not tickMarkFormatter — keep them consistent for the custom time axis.
        timeFormatter: (time: Time) => formatIntradayLabel(time as number),
        // 隐藏 LWC 自动价格刻度（位置由 nice-tick 决定，不保证落在网格线上）：
        // 网格线位置的价格/百分比标签由 priceLine 的 axisLabel 提供。
        tickmarksPriceFormatter: (prices: readonly number[]) => prices.map(() => " "),
        tickmarksPercentageFormatter: (prices: readonly number[]) => prices.map(() => " "),
      },
      rightPriceScale: {
        borderVisible: false,
        // 像素 margins 只在 autoScale 重算路径生效，量程由 series 的 autoscaleInfoProvider
        // 钉死（见 pctAnchor series 创建处），必须 autoScale: true（handleScale 已禁，拖不坏）
        autoScale: true,
        // 百分比 scaleMargins 归零：留白全部交给 autoscaleInfoProvider 的像素 margins，
        // 恒定不随 pane 高度漂移（旧 0.08/0.05 → 300px pane = 24px/15px 且随高度变化；
        // 更早的 0.03 = 9px 时标签被官方钳位推到贴死画布边，视觉上像被裁）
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
        // 成交量自身的 last value / price line 会画一条与最新量柱同色的
        // 虚线和色块（在副图里看起来像一条错误提示），量值改由光标信息栏读取。
        lastValueVisible: false,
        priceLineVisible: false,
        priceFormat: VOLUME_PRICE_FORMAT,
      },
      1
    )

    // 同花顺分时主图 : 成交量副图 ≈ 2.5 : 1。用 stretchFactor 按比例分，
    // 不再写死像素高：面板拉高/压缩时两个 pane 等比缩放。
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

    // Moving averages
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
        // 成交量自身的 last value / price line 会画一条与最新量柱同色的
        // 虚线和色块（在副图里看起来像一条错误提示），量值改由光标信息栏读取。
        lastValueVisible: false,
        priceLineVisible: false,
        priceFormat: VOLUME_PRICE_FORMAT,
      },
      1
    )

    // 同花顺 K 线主图 : VOL 副图 ≈ 3.2 : 1（按比例分，图表高度自适应时两个 pane 等比缩放）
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
    // 分时量程钉死值属于上一只股票/上一张图；切换标的后必须清掉，
    // 否则新标的会沿用旧标的的涨跌停区间。
    intradayRangeRef.current = null
    klineTickKeyRef.current = ""
    lastPriceLineRef.current = null
    maLegendShownRef.current = null
    maLegendByTimeRef.current = new Map()
    latestMaLegendRef.current = null
    maLegendTimeRef.current = null
    setMaLegend(null)
    setGridLen(0)
    // 上一张图的轴宽/主图高度不能带到新图上（分时切 K 线时左轴宽差一大截）
    setChartLayout(null)

    if (period === "minute") {
      initIntradayChart()
    } else {
      initKlineChart()
    }

    const chart = chartRef.current
    // 轴宽变化（价格位数变化 / 容器宽度变化）会改变绘图区宽，从而触发 sizeChange：
    // 分时是固定整段会话网格，重新 fitContent 才能始终铺满（否则变宽后右边空一截）；
    // K 线不重设视区，保留用户的缩放/平移。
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

      // 分时量柱配色（同花顺/东方财富口径）：与上一分钟收盘价比较，
      // 上涨红、下跌绿、持平中性灰。首根量柱没有上一分钟，用昨收兜底。
      // 不能整场都对比昨收，否则单边下跌日所有量柱都是绿色，丢失分钟级多空变化。
      // 未来分钟保持 whitespace。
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

      // pct anchor: two endpoints spanning the full grid (±涨跌停 / 指数自适应量程).
      // 有昨收时用取整后的真实边界幅度（如 +10.03%），与价格轴严格对齐。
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

      // Pin the time axis to the full session once per grid build so later
      // stream ticks (which keep the same grid) don't shift it.
      if (!axisPinnedRef.current) {
        chart.timeScale().fitContent()
        axisPinnedRef.current = true
      }

      // 同花顺复刻网格：以昨收为中线、涨跌停自动对称等分（默认上下各 2 格 → 5 条横线）。
      // 顶部/底部线锚在取整后的真实边界（个股 = 涨跌停价 16.68 = +10.03%，封板时
      // 现价线恰好落在顶线上；指数 = 当日振幅自适应的一档整百分比）。
      // 每格位置同时画两条 priceLine：左轴（价格 series）显示价格标签，
      // 右轴（百分比 series）显示百分比标签；昨收（0%）用品牌 warning 色虚线。
      // 网格线 priceLine 挂在 series 上，宽度贯穿整个主图 pane，
      // 而 LWC 自动刻度文本已被 `tickmarksPriceFormatter` 隐藏。
      // 指数量程会随当日振幅变大而跳档，所以「决定性参数」是（昨收, 半程幅度）
      // 二元组，两者任一变化都要重画。
      const halfPct = intradayHalfPct(symbol, dayCandles, preclose)
      const applied = precloseAppliedRef.current
      const stale = applied === null || applied.preclose !== preclose || applied.halfPct !== halfPct
      if (preclose && preclose > 0 && stale) {
        clearPriceLines()
        const lim = bandPrices(preclose, halfPct, hasPriceLimit)
        const { upPct, downPct } = lim
        // 品牌配色：网格线 = tertiary 淡化，昨收线 = warning（与均价线同色系）
        const gridColor = withAlpha(chartColors.tertiary(), 0.35)
        const preCloseColor = chartColors.warning()
        const n = PRICE_GRID_HALF_SEGMENTS * 2 // 全场格数（默认 4 → 5 条线）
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
        // 量程钉死改走 series 的 autoscaleInfoProvider（见 series 创建处）：
        // - 像素 margins 只在 autoScale 重算路径生效，setVisibleRange 的 custom range
        //   会绕过该路径（price-scale.ts: isCustomPriceRange && !isAutoScale → return），故弃用
        // - 同一次 effect 里上方的 setData 已让 LWC 排队重算，provider 下一帧即读到本 ref
        intradayRangeRef.current = {
          left: { minValue: lim.down, maxValue: lim.up },
          right: { minValue: downPct, maxValue: upPct },
        }
        precloseAppliedRef.current = { preclose, halfPct }
      }
    } else {
      // ---- Kline (day/week/month): full snapshot each tick ----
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

      // Moving averages (MA5, MA10, MA20, MA30) —— 滚动和 O(n)，同时留一份
      // 每根 bar 的均线值，十字光标悬停时 MA 图例跟着切到那根 bar。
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

      // MA 图例：每根 bar 一条（颜色/标签固定，只换数值；均线未成型的前几根显示 "-"）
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
      // 光标悬停中就别抢图例：等光标挪动/离开时自然回到最新值
      const hoveredTs = maLegendTimeRef.current
      showMaLegend(
        (hoveredTs != null ? maLegendByTimeRef.current.get(hoveredTs) : undefined) ??
          latestMaLegendRef.current
      )

      // 同花顺最新价虚线：右轴黄色虚线 + 价格标签，跟随最新 bar 更新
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
      // 默认可见密度：按绘图区宽度定，保持每根 bar ≈ 5~7px 的可读密度（同花顺式密度），
      // 面板拉宽就多看几根（上限：日/周K 120、月K 60）。
      // 只在首次填充时设置可视区间：3 秒一次的流式刷新不能把用户手动
      // 缩放/平移后的视角拽回最新 N 根。
      if (!axisPinnedRef.current) {
        const chartW = containerRef.current?.clientWidth ?? 0
        // 首次填充时 LWC 还没绘过，轴宽可能读到 0；用常见轴宽兜底
        const axisW = chart.priceScale("right", 0).width() || 56
        const plotW = Math.max(120, chartW - axisW)
        const spacing = period === "month" ? 7 : 5
        const maxVisible = period === "month" ? 60 : 120
        const visible = Math.min(Math.max(Math.round(plotW / spacing), 24), maxVisible)
        const to = deduped.length - 1
        // 左侧留 4 根空白：时间轴首个 yy/mm 标签居中于第一根 bar，
        // 不留空白时标签左半会被画布边缘裁掉（显示成 "5/10"）。
        // 新股 bar 数不够时不要让 from 跑到太靠左的空白里。
        const from = Math.max(to - visible + 1 - 4, -4)
        chart.timeScale().setVisibleLogicalRange({ from, to })
        axisPinnedRef.current = true
      }
    }
  }, [data, period, symbol, preclose, theme, clearPriceLines, showMaLegend])

  // Expose crosshair ref + listener for KlineDrawer (in effect to avoid modifying during render)
  useEffect(() => {
    const statics = getKlineChartStatics()
    statics.__crosshairRef = onCrosshairRef
    statics.setCrosshairListener = setCrosshairListener
    statics.chartRef = chartRef
  }, [onCrosshairRef, setCrosshairListener, chartRef])

  // Auto-restore external crosshair listener on mount (handles HMR remount)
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
            // bar 中心 x：fitContent 后 242 根等宽铺满绘图区，
            // 第 idx 根中心 = ((idx + 0.5) / gridLen) * plotW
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
