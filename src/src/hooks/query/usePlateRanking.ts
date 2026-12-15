import { keepPreviousData, useQuery } from "@tanstack/react-query"
import { fetchJson } from "@/stores/data"
import { plateRankingKeys } from "./queryKeys"

export interface PlateLeaderStock {
  symbol: string
  stock_chi_name: string
  change_percent?: number | null
  price_change?: number | null
}

export interface PlateLeaderStocks {
  items: PlateLeaderStock[]
}

export interface PlateRankingItem {
  plate_code: string
  plate_name: string
  pcp: number
  top_n_stocks: PlateLeaderStocks
}

export interface PlateRankingsResponse {
  generated_at: number
  gainers: PlateRankingItem[]
  losers: PlateRankingItem[]
}

/** 0=全部，1=概念，2=行业。 */
export type PlateRankType = 0 | 1 | 2

export interface PlateStock {
  symbol: string
  name?: string
  last_px?: number
  px_change?: number
  px_change_rate?: number
  preclose_px?: number
  open_px?: number
  high_px?: number
  low_px?: number
  amplitude?: number
  turnover_ratio?: number
  limit_up_days?: number
  last_limit_up?: number
  limit_status?: number
  nearly_new_acc_pcp?: number
  turnover_volume?: number
  turnover_value?: number
  market_value?: number
  circulation_value?: number
  pe_rate?: number
  dyn_pe?: number
  dyn_pb_rate?: number
  volume_ratio?: number
  circulation_shares?: number
  total_shares?: number
  trade_status?: string
  update_time?: number
  core_flag?: number | null
  desc: string
  desc_url?: string | null
  industrial_chain_id?: number | null
  industrial_chain_name?: string
  is_new: boolean
  need_pay: boolean
  labels?: StockLabel[]
}

export interface StockLabel {
  code: string
  symbol: string
  label_name: string
  label_type: string
  description: string
  effect: number
}

export interface PlateIndustrialChain {
  id: number
  name: string
  order: number
  stocks: string[]
  stock_premium_infos: PlateStock[]
}

export interface PlateQuestionAnswer {
  question: string
  html_answer: string
}

export interface PlateSubset {
  plate_id: number
  plate_name: string
}

export interface PlateDetail {
  id: string
  stocks: PlateStock[]
}

export function usePlateRankings(rankType: PlateRankType) {
  return useQuery({
    queryKey: plateRankingKeys.rankings(rankType),
    queryFn: () => fetchJson<PlateRankingsResponse>(`/api/plate-rankings?type=${rankType}`),
    // 服务端缓存 30 秒，前端 30 秒一轮；切分类时先留着上一份数据，别整块闪加载态。
    placeholderData: keepPreviousData,
    staleTime: 25 * 1000,
    refetchInterval: 30 * 1000,
    refetchIntervalInBackground: false,
  })
}

export function usePlateDetail(plateCode: string) {
  return useQuery({
    queryKey: plateRankingKeys.detail(plateCode),
    queryFn: () => fetchJson<PlateDetail>(`/api/plate-details/${encodeURIComponent(plateCode)}`),
    // 板块成分股是腾讯快照，服务端缓存 60 秒，前端同样 60 秒一轮。
    staleTime: 55 * 1000,
    refetchInterval: 60 * 1000,
    refetchIntervalInBackground: false,
    enabled: Boolean(plateCode),
  })
}
