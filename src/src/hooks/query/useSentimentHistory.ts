import { useQuery } from "@tanstack/react-query"
import { fetchJson } from "@/stores/data"
import { sentimentHistoryKeys } from "./queryKeys"
import type { SentimentHistoryDay } from "@/stores/data"

export function useSentimentHistory(days = 10) {
  return useQuery({
    queryKey: sentimentHistoryKeys.byDays(days),
    queryFn: () => fetchJson<SentimentHistoryDay[]>(`/api/sentiment-history?days=${days}`),
    staleTime: 6 * 60 * 60 * 1000,
    // 接口是 10 个上游请求并行（单日 5 秒超时）：只重试一次，别让错误态拖到 15 秒后才出现。
    retry: 1,
  })
}
