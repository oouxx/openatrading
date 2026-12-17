import { useQuery } from "@tanstack/react-query"
import { fetchJson } from "@/stores/data"
import { dapanAbnormalKeys } from "./queryKeys"

/** 大盘异动（/api/dapan-abnormal）。 */
export interface DapanAbnormal {
  id: string
  title: string
  bk_yi_dong_type: number
  created_at: number
  bkj_info?: { id?: string; name?: string }
}

export function useDapanAbnormal() {
  return useQuery({
    queryKey: dapanAbnormalKeys.all,
    queryFn: () => fetchJson<DapanAbnormal[]>("/api/dapan-abnormal"),
    staleTime: 30 * 1000,
    // 异动是盘中实时流：面板一直开着时不刷新，用户看到的永远是打开那一刻的快照。
    refetchInterval: 30 * 1000,
    refetchIntervalInBackground: false,
  })
}
