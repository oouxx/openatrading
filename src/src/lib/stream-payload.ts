/**
 * 行情流 payload 取数：后端推的是"批量形状" `{ "600519.SS": <数据>, ... }`。
 *
 * 为什么需要这层：payload 是**全站订阅的并集**（见 `crates/web/src/market_stream.rs`），
 * 里面可能有很多只票，所以绝不能"取不到就退回第一条"——第一条可能是别人的股票。
 *
 * 特别注意：**单条 payload 也不能兜底**。生产者会给新订阅者回放最近一帧，
 * 那一帧可能是上一批订阅者留下的、只含另一只票的 payload；把它当成"这次请求的
 * 那条"会让自选/榜单/盘口把别人的价格显示成自己的。
 */
const SUFFIX = /\.(SS|SZ|BJ|HK|TW)$/i

function bare(code: string): string {
  return code.replace(/^[a-z]+/i, "").replace(SUFFIX, "")
}

/** 交易所后缀：`600519.SS` / `sh600519` 都算 SS；没有后缀返回 null。 */
function exchangeOf(code: string): string | null {
  const dotted = /\.(SS|SZ|BJ|HK|TW)$/i.exec(code.trim())
  if (dotted) return dotted[1].toUpperCase()
  const prefixed = /^(SH|SZ|BJ)/i.exec(code.trim())
  if (prefixed) return prefixed[1].toUpperCase() === "SH" ? "SS" : prefixed[1].toUpperCase()
  return null
}

/** 同一只票：代码相同，且两边都带后缀时后缀必须一致（000001.SS 是上证指数，
 * 000001.SZ 是平安银行，不能靠裸代码混在一起）。 */
function sameSymbol(key: string, wanted: string): boolean {
  const a = bare(key)
  if (!a || a !== bare(wanted)) return false
  const exA = exchangeOf(key)
  const exW = exchangeOf(wanted)
  return !exA || !exW || exA === exW
}

export function pickSymbolPayload(
  payload: Record<string, unknown>,
  symbol: string
): unknown | undefined {
  if (symbol in payload) return payload[symbol]

  for (const [key, value] of Object.entries(payload)) {
    if (sameSymbol(key, symbol)) return value
  }

  // 旧的单发形状：payload 本身就是行情对象（`{ symbol, last_px, ... }`），
  // 只有当它明确标着同一只票时才认。
  const declared = typeof payload.symbol === "string" ? payload.symbol : ""
  if (declared && sameSymbol(declared, symbol) && !("error" in payload)) return payload
  return undefined
}
