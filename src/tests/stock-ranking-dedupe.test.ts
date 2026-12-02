import { describe, expect, test } from "bun:test"

import { mergeStockRankingPages, sortRankedStocks } from "../src/lib/stock-ranking"

describe("stock ranking pagination", () => {
  test("deduplicates stocks repeated across page boundaries", () => {
    const stock = (symbol: string, name: string) => ({ symbol, name })
    const merged = mergeStockRankingPages([
      { items: [stock("000893.SZ", "亚钾国际"), stock("600000.SS", "浦发银行")] },
      { items: [stock("000893.SZ", "亚钾国际"), stock("300750.SZ", "宁德时代")] },
    ])

    expect(merged.map((item) => item.symbol)).toEqual(["000893.SZ", "600000.SS", "300750.SZ"])
  })
})

describe("stock ranking order", () => {
  const stock = (symbol: string, change: number | null) => ({
    symbol,
    change_percent: change,
  })

  test("gainers sort descending, missing values sink to the end", () => {
    const sorted = sortRankedStocks(
      [stock("a", 3), stock("b", null), stock("c", 9), stock("d", 1)],
      "gainers"
    )
    expect(sorted.map((item) => item.symbol)).toEqual(["c", "a", "d", "b"])
  })

  test("losers sort ascending", () => {
    const sorted = sortRankedStocks([stock("a", -3), stock("b", -9), stock("c", -1)], "losers")
    expect(sorted.map((item) => item.symbol)).toEqual(["b", "a", "c"])
  })

  test("equal values keep the snapshot order", () => {
    const sorted = sortRankedStocks(
      [stock("first", 10), stock("second", 10), stock("third", 10)],
      "gainers"
    )
    expect(sorted.map((item) => item.symbol)).toEqual(["first", "second", "third"])
  })

  test("fixes the page seam where a later page outranks the previous one", () => {
    const pages = [
      { items: [stock("top", 20), stock("seam-old", 5)] },
      // 滚动加载时行情已变：下一页第一行涨得比上一页末尾还多
      { items: [stock("seam-new", 12), stock("tail", 4)] },
    ]
    const sorted = sortRankedStocks(mergeStockRankingPages(pages), "gainers")
    expect(sorted.map((item) => item.symbol)).toEqual(["top", "seam-new", "seam-old", "tail"])
  })
})
