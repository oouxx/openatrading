import { getApiBaseUrl } from "@/stores/data"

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

/** 订阅单只股票的实时行情（SSE），返回取消订阅函数。 */
export function subscribeRealtime<T = unknown>(
  symbol: string,
  onData: (data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (!symbol) return () => {}
  const normalized = normalizeSymbolSafe(symbol)

  const es = new EventSource(
    `${getApiBaseUrl()}/api/realtime/stream?symbols=${encodeURIComponent(normalized)}`
  )
  es.onmessage = (e) => {
    const parsed = safeParse(e.data, "realtime")
    if (!parsed) return
    if (parsed.error) {
      onError?.(String(parsed.error))
    } else {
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

  const normalizedSymbols = symbols.map(normalizeSymbolSafe)
  const code = normalizedSymbols.join(",")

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

/** 订阅盘口五档（SSE），返回清理函数。 */
export function subscribeOrderBook<T = unknown>(
  symbol: string,
  onData: (data: T) => void,
  onError?: (err: string) => void
): () => void {
  if (!symbol) return () => {}

  return sseStream(
    `/api/order-book/stream?symbols=${encodeURIComponent(symbol)}`,
    (data) => {
      const map = data as Record<string, unknown>

      const found = pickSymbolPayload(map, symbol)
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

  const wrappedOnData = (data: unknown) => {
    const map = data as Record<string, unknown>
    const found = pickSymbolPayload(map, symbol)
    if (found) onData(found as T)
  }

  return sseStream(
    `/api/kline/stream?symbols=${encodeURIComponent(symbol)}&period=${period}&count=${count}`,
    wrappedOnData,
    onError
  )
}
