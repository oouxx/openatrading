import { useQuery } from "@tanstack/react-query"
import { fetchJson } from "@/stores/data"
import { overviewKeys } from "./queryKeys"
import type { OverviewData } from "@/stores/data"

export function useOverview() {
  return useQuery({
    queryKey: overviewKeys.all,
    queryFn: () => fetchJson<OverviewData>("/api/overview"),
    // 后端缓存 30 秒：前端 60 秒一轮，面板开着时情绪/涨停数不会停在打开那一刻。
    staleTime: 30 * 1000,
    refetchInterval: 60 * 1000,
    refetchIntervalInBackground: false,
  })
}
