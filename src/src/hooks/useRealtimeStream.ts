import { getApiBaseUrl } from "@/stores/data"

import { toUpstreamSymbol } from "@/lib/stock-utils"
import { pickSymbolPayload } from "@/lib/stream-payload"

function safeParse(raw: string, context: string): Record<string, unknown> | null {
  try {
    return JSON.parse(raw)
  } catch (e) {
    console.warn(`[${context}] failed to parse SSE payload:`, raw, e)
    return null
  }
}

export type { RealtimeQuote } from "@/stores/data"

/** 打开一条行情 SSE 连接，把解析后的事件交给 `onPayload`（`error` 事件走 `onError`）。 */
function openStream(
  path: string,
  query: string,
  context: string,
  onPayload: (data: Record<string, unknown>) => void,
  onError?: (err: string) => void
): () => void {
  const es = new EventSource(`${getApiBaseUrl()}${path}?${query}`)
  es.onmessage = (e) => {
    const parsed = safeParse(e.data, context)
    if (!parsed) return
    if (parsed.error) {
      onError?.(String(parsed.error))
    } else {
      onPayload(parsed)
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

/** 订阅单只股票的实时行情（SSE），返回取消订阅函数。 */
export function subscribeRealtime<T = unknown>(
  symbol: string,
  onData: (data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (!symbol) return () => {}
  const normalized = toUpstreamSymbol(symbol)

  return openStream(
    "/api/realtime/stream",
    `symbols=${encodeURIComponent(normalized)}`,
    "realtime",
    (parsed) => {
      const found = pickSymbolPayload(parsed, normalized)
      if (found) onData(found as T)
    },
    onError
  )
}

/** 批量订阅实时行情（按连接分片），按原始代码回调 `{ code, data }`。 */
export function subscribeRealtimeBatch<T = unknown>(
  symbols: string[],
  onData: (code: string, data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (symbols.length === 0) return () => {}

  // 按批次拆分 SSE 连接，避免 URL 过长触发 414。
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

/** 单条连接承载的代码数上限。 */
const REALTIME_BATCH_SIZE = 60

function subscribeRealtimeBatchChunk<T = unknown>(
  symbols: string[],
  onData: (code: string, data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (symbols.length === 0) return () => {}

  const normalizedSymbols = symbols.map(toUpstreamSymbol)

  return openStream(
    "/api/realtime/stream",
    `symbols=${encodeURIComponent(normalizedSymbols.join(","))}`,
    "realtime-batch",
    (parsed) => {
      for (let i = 0; i < symbols.length; i++) {
        const found = pickSymbolPayload(parsed, normalizedSymbols[i])
        if (found) onData(symbols[i], found as T)
      }
    },
    onError
  )
}

/** 订阅盘口五档（SSE），返回清理函数。 */
export function subscribeOrderBook<T = unknown>(
  symbol: string,
  onData: (data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (!symbol) return () => {}

  return openStream(
    "/api/order-book/stream",
    `symbols=${encodeURIComponent(symbol)}`,
    "order-book",
    (data) => {
      const found = pickSymbolPayload(data, symbol)
      if (found) onData(found as T)
    },
    onError
  )
}

/** 订阅 K 线数据（SSE），返回清理函数。 */
export function subscribeKline<T = unknown>(
  symbol: string,
  period: string,
  count: number,
  onData: (data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (!symbol) return () => {}

  return openStream(
    "/api/kline/stream",
    `symbols=${encodeURIComponent(symbol)}&period=${period}&count=${count}`,
    "kline",
    (data) => {
      const found = pickSymbolPayload(data, symbol)
      if (found) onData(found as T)
    },
    onError
  )
}
