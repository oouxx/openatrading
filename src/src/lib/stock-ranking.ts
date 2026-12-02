export interface SymbolKeyed {
  symbol: string
}

/** Merge ranked pages without duplicating a stock that moved between page
 *  boundaries while the user was scrolling. The first occurrence keeps its
 *  original rank position. */
export function mergeStockRankingPages<T extends SymbolKeyed>(
  pages: readonly { items: T[] }[]
): T[] {
  const seen = new Set<string>()
  const merged: T[] = []
  for (const page of pages) {
    for (const stock of page.items) {
      if (seen.has(stock.symbol)) continue
      seen.add(stock.symbol)
      merged.push(stock)
    }
  }
  return merged
}

/**
 * 按快照涨跌幅重排一次（涨幅榜降序 / 跌幅榜升序，缺值垫底）。
 *
 * 服务端每页是各自排好序的，但前端是分页拼接的：首屏 30 行与滚动加载的后续
 * 页面来自不同时刻的快照（上游还按 100 行一页取数），行情一动，拼接处就会
 * 出现"后面一行比前面一行涨得多"。这里按快照值再排一次，顺序只跟快照走，
 * 不会因为滚动加载的时机而乱。
 *
 * 注意：排序用的是快照值，不是可视区实时刷新的值 —— 实时值只负责把数字刷
 * 新，行位置保持稳定，否则每个 tick 都重排会让行在屏幕上来回跳。
 */
export function sortRankedStocks<T extends { change_percent: number | null }>(
  stocks: readonly T[],
  order: "gainers" | "losers"
): T[] {
  const sign = order === "gainers" ? -1 : 1
  const value = (stock: T) =>
    stock.change_percent != null && Number.isFinite(stock.change_percent)
      ? stock.change_percent
      : null
  return [...stocks].sort((left, right) => {
    const a = value(left)
    const b = value(right)
    if (a === null && b === null) return 0
    if (a === null) return 1
    if (b === null) return -1
    return (a - b) * sign
  })
}
