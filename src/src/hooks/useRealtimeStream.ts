import { getApiBaseUrl } from "@/stores/data"

import { isTauri } from "@/lib/env"
import { toYahooSymbol } from "@/lib/stock-utils"
import { pickSymbolPayload } from "@/lib/stream-payload"

/** 归一化失败时回退原始输入，保持与后端容错行为一致。 */
function normalizeSymbolSafe(raw: string): string {
  try {
    return toYahooSymbol(raw)
  } catch {
    return raw
  }
}

function safeParse(raw: string, context: string): Record<string, unknown> | null {
  try {
    return JSON.parse(raw)
  } catch (e) {
    console.warn(`[${context}] failed to parse SSE payload:`, raw, e)
    return null
  }
}

// Desktop polls the one-shot IPC stream command on the same cadence the
// backend used to push (3s). Keeps no long-lived invoke/channel alive.
const TAURI_STREAM_POLL_MS = 3000

/**
 * 桌面端轮询骨架：四个 subscribe* 共用。
 *
 * - **单飞**：上一轮 invoke 还没回来就跳过本轮。上游变慢时旧实现会让请求
 *   叠加（每个 tick 都新发一次），排队回来的响应会把主线程连着刷成一片卡顿。
 * - **后台不轮询**：窗口收进托盘 / 最小化时没必要继续拉行情，恢复可见时
 *   立刻补一次。
 *
 * 返回清理函数。
 */
function startTauriPoll(
  command: string,
  args: Record<string, unknown>,
  onMessage: (text: string) => void,
  onError?: (err: string) => void
): () => void {
  let active = true
  let inFlight = false
  let timer: ReturnType<typeof setInterval> | null = null

  // 非浏览器环境（测试 / 服务端导入）直接什么都不做。
  if (typeof document === "undefined") return () => {}

  const hidden = () => typeof document !== "undefined" && document.hidden

  const poll = async () => {
    if (!active || inFlight || hidden()) return
    inFlight = true
    try {
      const { invoke, Channel } = await import("@tauri-apps/api/core")
      const channel = new Channel<string>()
      channel.onmessage = (text) => {
        if (active) onMessage(text)
      }
      await invoke(command, { ...args, channel })
    } catch (e: unknown) {
      // 网络抖动不该打断轮询：报错交给调用方，下一轮照常重试。
      if (active) onError?.(String(e))
    } finally {
      inFlight = false
    }
  }

  const onVisibility = () => {
    if (!document.hidden) void poll()
  }

  void poll()
  timer = setInterval(() => void poll(), TAURI_STREAM_POLL_MS)
  document.addEventListener("visibilitychange", onVisibility)
  return () => {
    active = false
    if (timer) clearInterval(timer)
    document.removeEventListener("visibilitychange", onVisibility)
  }
}

/** 实时行情（后端 RealtimeQuote）。 */
export interface RealtimeQuote {
  last_px?: number
  preclose_px?: number
  open_px?: number
  high_px?: number
  low_px?: number
  px_change_rate?: number
  amplitude?: number
  turnover_ratio?: number
  dyn_pe?: number
  dyn_pb_rate?: number
  market_value?: number
  circulation_value?: number
  volume_ratio?: number
  turnover_volume?: number
}

/**
 * Subscribe to realtime quotes, updated every 3 seconds.
 *
 * - Web: uses EventSource (SSE) via /api/realtime/stream?symbols=...
 * - Tauri: uses Channel via api_realtime_stream
 *
 * Returns a cleanup function — call it to unsubscribe.
 */
export function subscribeRealtime<T = unknown>(
  symbol: string,
  onData: (data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (!symbol) return () => {}
  const normalized = normalizeSymbolSafe(symbol)

  if (isTauri) {
    return startTauriPoll(
      "api_realtime_stream",
      { symbol: normalized },
      (text) => {
        const parsed = safeParse(text, "realtime")
        if (!parsed) return
        if (parsed.error) {
          onError?.(String(parsed.error))
          return
        }
        // Backend returns { "symbol": {...}, ... } — extract the one we asked for
        const found = pickSymbolPayload(parsed, normalized)
        if (found) onData(found as T)
      },
      onError
    )
  }

  // Web: EventSource
  const es = new EventSource(
    `${getApiBaseUrl()}/api/realtime/stream?symbols=${encodeURIComponent(normalized)}`
  )
  es.onmessage = (e) => {
    const parsed = safeParse(e.data, "realtime")
    if (!parsed) return
    if (parsed.error) {
      onError?.(String(parsed.error))
    } else {
      // Backend returns { "symbol": {...}, ... } — extract the one we asked for
      const found = pickSymbolPayload(parsed, normalized)
      if (found) onData(found as T)
    }
  }
  es.onerror = () => {
    onError?.("connection error")
    if (es.readyState === EventSource.CLOSED) {
      es.close()
    }
  }
  return () => es.close()
}

/**
 * Subscribe to realtime quotes for MULTIPLE symbols via a single SSE connection.
 *
 * The response is a map `{ yahooSymbol: RealtimeQuote, ... }`.
 * `onData` is called with a `{ code, data }` pair for each symbol in `symbols`
 * (where `code` is the original raw symbol passed in).
 *
 * Returns a cleanup function.
 */
export function subscribeRealtimeBatch<T = unknown>(
  symbols: string[],
  onData: (code: string, data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (symbols.length === 0) return () => {}

  // 一条连接带全部代码会把 URL 推过代理的长度上限（自选一多就是 414），
  // 按批次拆成多条连接：每条约 1KB，几秒钟一轮也不会互相拖慢。
  const unique = [...new Set(symbols)]
  if (unique.length <= REALTIME_BATCH_SIZE) {
    return subscribeRealtimeBatchChunk(unique, onData, onError)
  }
  const cleanups: (() => void)[] = []
  for (let i = 0; i < unique.length; i += REALTIME_BATCH_SIZE) {
    cleanups.push(
      subscribeRealtimeBatchChunk(unique.slice(i, i + REALTIME_BATCH_SIZE), onData, onError)
    )
  }
  return () => {
    for (const cleanup of cleanups) cleanup()
  }
}

/** 一条连接承载的代码数上限（与服务端上游分片一致，别超过 60 太多）。 */
const REALTIME_BATCH_SIZE = 60

function subscribeRealtimeBatchChunk<T = unknown>(
  symbols: string[],
  onData: (code: string, data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (symbols.length === 0) return () => {}

  const normalizedSymbols = symbols.map(normalizeSymbolSafe)
  const code = normalizedSymbols.join(",")

  if (isTauri) {
    // Backend `api_realtime_stream` is one-shot, so we must re-invoke on the
    // same cadence as the single-symbol `subscribeRealtime` to keep the batch
    // (watchlist) quotes live on desktop.
    return startTauriPoll(
      "api_realtime_stream",
      { symbol: code },
      (text) => {
        const parsed = safeParse(text, "realtime-batch")
        if (!parsed) return
        if (parsed.error) {
          onError?.(String(parsed.error))
          return
        }
        for (let i = 0; i < symbols.length; i++) {
          const found = pickSymbolPayload(parsed, normalizedSymbols[i])
          if (found) onData(symbols[i], found as T)
        }
      },
      onError
    )
  }

  // Web: EventSource
  const es = new EventSource(
    `${getApiBaseUrl()}/api/realtime/stream?symbols=${encodeURIComponent(code)}`
  )
  es.onmessage = (e) => {
    const parsed = safeParse(e.data, "realtime-batch")
    if (!parsed) return
    if (parsed.error) {
      onError?.(String(parsed.error))
    } else {
      for (let i = 0; i < symbols.length; i++) {
        const found = pickSymbolPayload(parsed, normalizedSymbols[i])
        if (found) onData(symbols[i], found as T)
      }
    }
  }
  es.onerror = () => {
    onError?.("connection error")
    if (es.readyState === EventSource.CLOSED) {
      es.close()
    }
  }
  return () => es.close()
}

function sseStream(
  urlPath: string,
  onData: (data: unknown) => void,
  onError?: (err: string) => void
): () => void {
  const es = new EventSource(`${getApiBaseUrl()}${urlPath}`)

  es.onmessage = (e) => {
    const data = safeParse(e.data, urlPath)
    if (!data) return
    if (data.error) {
      onError?.(String(data.error))
    } else {
      onData(data)
    }
  }
  es.onerror = () => {
    onError?.("connection error")
    if (es.readyState === EventSource.CLOSED) {
      es.close()
    }
  }
  return () => es.close()
}

/**
 * 订阅盘口五档，与 K 线用同一条通道（交易时段每 3 秒一帧）。
 * - Web: EventSource at `/api/order-book/stream?symbols=X`
 * - Tauri: `api_order_book_stream` 的 Channel，按同一节奏重新 invoke
 *
 * 返回清理函数。
 */
export function subscribeOrderBook<T = unknown>(
  symbol: string,
  onData: (data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (!symbol) return () => {}

  if (isTauri) {
    return startTauriPoll(
      "api_order_book_stream",
      { symbol },
      (text) => {
        const parsed = safeParse(text, "order-book")
        if (!parsed) return
        if (parsed.error) {
          onError?.(String(parsed.error))
          return
        }
        // 批量形状 { "000001": OrderBook }；payload 是全站订阅的并集，
        // 匹配不到自己那只时**不能**退回第一条（那会是别人的盘口）
        const found = pickSymbolPayload(parsed, symbol)
        if (found) onData(found as T)
      },
      onError
    )
  }

  return sseStream(
    `/api/order-book/stream?symbols=${encodeURIComponent(symbol)}`,
    (data) => {
      const map = data as Record<string, unknown>
      // 并集 payload：只认自己这只，匹配不到就等下一帧（绝不退回第一条）
      const found = pickSymbolPayload(map, symbol)
      if (found) onData(found as T)
    },
    onError
  )
}

/**
 * Subscribe to kline data via SSE, updated every 3 seconds.
 * - Web: EventSource at /api/kline/stream?symbols=X&period=X&count=256
 * - Tauri: Channel via api_kline_stream
 *
 * Returns a cleanup function.
 */
export function subscribeKline<T = unknown>(
  symbol: string,
  period: string,
  count: number,
  onData: (data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (!symbol) return () => {}

  if (isTauri) {
    let warned = false
    return startTauriPoll(
      "api_kline_stream",
      { symbol, period, count },
      (text) => {
        const parsed = safeParse(text, "kline")
        if (!parsed) return
        if (parsed.error) {
          onError?.(String(parsed.error))
          return
        }
        // 与 Web 端一致：接口返回 { "600519.SS": <kline> }，按 symbol 取出来
        const found = pickSymbolPayload(parsed, symbol)
        if (found) onData(found as T)
        else if (!warned) {
          warned = true
          console.warn("[kline] payload 里没有这只票", symbol, Object.keys(parsed))
        }
      },
      onError
    )
  }

  // Web: sseStream passes raw JSON — unwrap batch map to extract single symbol data
  let warned = false
  const wrappedOnData = (data: unknown) => {
    const map = data as Record<string, unknown>
    const found = pickSymbolPayload(map, symbol)
    if (found) onData(found as T)
    else if (!warned) {
      warned = true
      console.warn("[kline] payload 里没有这只票", symbol, Object.keys(map))
    }
  }

  return sseStream(
    `/api/kline/stream?symbols=${encodeURIComponent(symbol)}&period=${period}&count=${count}`,
    wrappedOnData,
    onError
  )
}
