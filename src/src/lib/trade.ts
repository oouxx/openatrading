/** 模拟盘下单纯计算：整手、股数上限、快捷仓位。 */

/** A 股整手股数。买入必须是它的整数倍（与后端 `Shares::require_board_lot` 一致）。 */
export const BOARD_LOT = 100

/** 只接受裸 6 位代码或带 sh/sz/ss 前后缀的 6 位代码，避免后端误解析短代码。 */
const SYMBOL_CODE_RE = /^(?:(?:sh|sz|ss)[.\-_]?(\d{6})|(\d{6})(?:\.(?:ss|sz))?)$/i

export function extractStockCode(raw: string): string | null {
  const match = SYMBOL_CODE_RE.exec(raw.trim())
  return match ? (match[1] ?? match[2] ?? null) : null
}

/** 按可用资金与价格折算可买股数（整手）；不可用时返回 0。 */
export function maxBuyableShares(cash: number | null, price: number): number {
  if (cash === null || !Number.isFinite(price) || price <= 0 || cash <= 0) return 0
  return Math.floor(cash / price / BOARD_LOT) * BOARD_LOT
}

/** 买/卖共用的快捷仓位比例表。 */
const POSITION_RATIOS: { label: string; ratio: number }[] = [
  { label: "1/4 仓", ratio: 1 / 4 },
  { label: "1/3 仓", ratio: 1 / 3 },
  { label: "半仓", ratio: 1 / 2 },
  { label: "全仓", ratio: 1 },
]

/** 买入快捷仓位（轻仓到满仓）。 */
export function buyShareOptions(maxShares: number): { label: string; shares: number }[] {
  const options: { label: string; shares: number }[] = []
  for (const { label, ratio } of POSITION_RATIOS) {
    const shares = ratio >= 1 ? maxShares : Math.floor((maxShares * ratio) / BOARD_LOT) * BOARD_LOT
    // 去掉落到相同整手数的重复档位。
    if (shares >= BOARD_LOT && !options.some((o) => o.shares === shares)) {
      options.push({ label, shares })
    }
  }
  return options
}

/** 卖出快捷仓位（大仓到小仓）。 */
export function sellShareOptions(sellable: number): { label: string; shares: number }[] {
  const options = [{ label: "全部", shares: sellable }]
  for (const { label, ratio } of [...POSITION_RATIOS].reverse()) {
    // 全仓即全部，避免重复。
    if (ratio >= 1) continue
    const shares = Math.floor((sellable * ratio) / BOARD_LOT) * BOARD_LOT
    // 去掉落到相同整手数的重复档位。
    if (shares >= BOARD_LOT && !options.some((o) => o.shares === shares)) {
      options.push({ label, shares })
    }
  }
  return options
}
