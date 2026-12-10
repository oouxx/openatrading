import { keepPreviousData, useQuery } from "@tanstack/react-query"

import { fetchJson } from "@/stores/data"
import { fundFlowKeys } from "./queryKeys"

/** 资金流榜单方向：净流入（主力净额降序）/ 净流出（升序）。 */
export type FundFlowOrder = "inflow" | "outflow"

/** 板块分类：东财行业 / 概念。 */
export type FundFlowBoardKind = "industry" | "concept"

/** 资金流榜单里的一只个股（金额单位元）。 */
export interface StockFundFlowRow {
  symbol: string
  code: string
  name: string
  price: number | null
  change_percent: number | null
  main_net: number | null
  main_net_ratio: number | null
  super_large_net: number | null
  large_net: number | null
  medium_net: number | null
  small_net: number | null
}

/** 资金流榜单里的一个板块。 */
export interface BoardFundFlowRow {
  code: string
  name: string
  change_percent: number | null
  main_net: number | null
  main_net_ratio: number | null
  rise_count: number
  fall_count: number
  stay_count: number
  leading_stock: string | null
  leading_stock_pct: number | null
}

/** 日频资金流（主力 + 四档）。 */
export interface FundFlowDay {
  date: string
  close: number | null
  change_percent: number | null
  main_net: number | null
  main_net_ratio: number | null
  super_large_net: number | null
  large_net: number | null
  medium_net: number | null
  small_net: number | null
}

export interface FundFlowList<T> {
  generated_at: number
  items: T[]
  /** 上游抖动时后端回退到最近一次成功数据，会带这个标记。 */
  stale?: boolean
}

export interface StockFundFlowDetail {
  generated_at: number
  daily: FundFlowDay[]
  stale?: boolean
}

export interface BoardFundFlowDetail {
  generated_at: number
  code: string
  days: FundFlowDay[]
  stocks: StockFundFlowRow[]
  stale?: boolean
}

/**
 * 资金流比涨跌幅榜慢：服务端 30 秒缓存，前端 30 秒一轮。
 * 东财对 `fid=f62` 的查询有限流，跟着行情榜 15 秒一次会把自己打限流。
 */
const LIVE_OPTIONS = {
  placeholderData: keepPreviousData,
  staleTime: 20 * 1000,
  refetchInterval: 30 * 1000,
  refetchIntervalInBackground: false,
} as const

export function useStockFundFlow(order: FundFlowOrder, limit = 20) {
  return useQuery({
    queryKey: fundFlowKeys.stocks(order, limit),
    queryFn: () =>
      fetchJson<FundFlowList<StockFundFlowRow>>(
        `/api/fund-flow/stocks?order=${order}&limit=${limit}`
      ),
    ...LIVE_OPTIONS,
  })
}

export function useStockFundFlowDetail(symbol: string | null) {
  return useQuery({
    queryKey: fundFlowKeys.stockDetail(symbol ?? ""),
    queryFn: () => fetchJson<StockFundFlowDetail>(`/api/fund-flow/stocks/${symbol}`),
    ...LIVE_OPTIONS,
    enabled: Boolean(symbol),
  })
}

export function useBoardFundFlow(kind: FundFlowBoardKind, order: FundFlowOrder, limit = 20) {
  return useQuery({
    queryKey: fundFlowKeys.boards(kind, order, limit),
    queryFn: () =>
      fetchJson<FundFlowList<BoardFundFlowRow>>(
        `/api/fund-flow/boards?type=${kind}&order=${order}&limit=${limit}`
      ),
    ...LIVE_OPTIONS,
  })
}

export function useBoardFundFlowDetail(code: string | null, order: FundFlowOrder, limit = 10) {
  return useQuery({
    queryKey: fundFlowKeys.boardDetail(code ?? "", order, limit),
    queryFn: () =>
      fetchJson<BoardFundFlowDetail>(
        `/api/fund-flow/boards/${code}?order=${order}&limit=${limit}`
      ),
    ...LIVE_OPTIONS,
    enabled: Boolean(code),
  })
}
