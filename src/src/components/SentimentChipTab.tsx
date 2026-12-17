import { useMemo } from "react"
import { type SentimentHistoryDay } from "@/stores/data"
import { useSentimentHistory } from "@/hooks/query/useSentimentHistory"
import { useOverview } from "@/hooks/query/useOverview"
import { DataEmpty, DataError, DataLoading } from "@/components/data-state"
import SentimentHistory from "./SentimentHistory"

export default function SentimentChipTab() {
  const overviewQuery = useOverview()
  const historyQuery = useSentimentHistory()
  const overview = overviewQuery.data
  const history = useMemo(
    () => (historyQuery.data ?? []) as SentimentHistoryDay[],
    [historyQuery.data]
  )

  const currentSentiment = history.length ? history[history.length - 1].sentiment : 50
  const currentSentimentPct = Math.min(Math.max(currentSentiment, 0), 100)

  // Count consecutive hot/cold days
  const { hotDays, coldDays } = useMemo(() => {
    let hot = 0
    let cold = 0
    for (let i = history.length - 1; i >= 0; i--) {
      if (history[i].sentiment >= 75) hot++
      else break
    }
    for (let i = history.length - 1; i >= 0; i--) {
      if (history[i].sentiment < 50) cold++
      else break
    }
    return { hotDays: hot, coldDays: cold }
  }, [history])

  const currentPhaseLabel = useMemo(() => {
    const s = currentSentiment
    if (s >= 75) return hotDays > 1 ? `偏热区间 第${hotDays}日` : "偏热区间"
    if (s >= 50) return "正常区间"
    return coldDays > 1 ? `偏冷区间 第${coldDays}日` : "偏冷区间"
  }, [currentSentiment, hotDays, coldDays])

  const currentPhaseClass = useMemo(() => {
    const s = currentSentiment
    if (s >= 75) return "bg-up/15 text-up"
    if (s >= 50) return "bg-brand/15 text-brand"
    return "bg-down/15 text-down"
  }, [currentSentiment])

  const phaseAdvice = useMemo(() => {
    const s = currentSentiment
    if (s >= 75 && hotDays >= 3)
      return "历史规律：偏热第3日后，次日大概率出现情绪降温或震荡整理。建议：今日减少新建仓，持仓者注意设好止盈位。"
    if (s >= 75) return "情绪偏热，短线赚钱效应好，但需警惕连续升温后的回调风险。"
    if (s >= 50) return "情绪正常偏暖，短线操作环境尚可，可适度参与。"
    if (coldDays >= 3) return "连续偏冷，历史规律显示情绪冰点后可能迎来反弹，关注企稳信号。"
    return "情绪偏冷，建议观望为主，等待回暖信号再参与。"
  }, [currentSentiment, hotDays, coldDays])

  const bombRate = useMemo(() => {
    const b = overview?.bomb_rate ?? 0
    return b > 1 ? b : b * 100
  }, [overview])

  const bombRateClass = bombRate > 30 ? "text-up" : bombRate > 20 ? "text-brand" : "text-down"

  const riseRatio = useMemo(() => {
    const r = overview?.rise_count ?? 0
    const f = Math.max(overview?.fall_count ?? 1, 1)
    const ratio = r / f
    return {
      display: ratio.toFixed(2),
      class: ratio >= 2 ? "text-up" : ratio >= 1 ? "text-brand" : "text-down",
    }
  }, [overview])

  const riskHint = useMemo(() => {
    const s = currentSentiment
    if (s >= 75 && bombRate > 25) return "情绪过热+炸板率高，注意风险"
    if (s >= 75) return "情绪过热，注意回调"
    if (bombRate > 30) return "炸板率偏高，追涨风险大"
    if (s < 50) return "情绪偏冷，观望为主"
    return "暂无明显风险信号"
  }, [currentSentiment, bombRate])

  return (
    <div className="@container space-y-4 p-4 @2xl:p-6">
      <div className="grid grid-cols-1 gap-4 @lg:grid-cols-2">
        {/* 市场情绪周期判断 */}
        <div className="bg-surface border-hairline p-card-inner rounded-lg border">
          <h3 className="text-caption text-primary mb-4 font-medium">市场情绪周期判断</h3>
          {historyQuery.isPending ? (
            <DataLoading size="compact" label="加载情绪数据…" />
          ) : historyQuery.isError && history.length === 0 ? (
            <DataError
              size="compact"
              title="情绪数据获取失败"
              description={historyQuery.error.message}
              onRetry={() => void historyQuery.refetch()}
            />
          ) : !history.length ? (
            <DataEmpty size="compact" title="暂无情绪历史数据" />
          ) : (
            <div className="space-y-3">
              <div className="flex items-center gap-3">
                <span
                  className={`text-caption font-number rounded-full px-3 py-1 ${currentPhaseClass}`}
                >
                  {currentPhaseLabel}
                </span>
              </div>
              <div className="bg-hover h-1.5 overflow-hidden rounded-full">
                <div
                  className={`h-full rounded-full ${
                    currentSentiment >= 75
                      ? "bg-up"
                      : currentSentiment >= 50
                        ? "bg-brand"
                        : "bg-down"
                  }`}
                  style={{ width: currentSentimentPct + "%" }}
                />
              </div>
              <div className="text-micro text-tertiary flex justify-between">
                <span>冷淡</span>
                <span>正常</span>
                <span>偏热</span>
              </div>
              <p className="text-body text-secondary mt-3">{phaseAdvice}</p>
            </div>
          )}
        </div>

        {/* 市场筹码结构分析 */}
        <div className="bg-surface border-hairline p-card-inner rounded-lg border">
          <h3 className="text-caption text-primary mb-4 font-medium">市场筹码结构分析</h3>
          {overviewQuery.isPending ? (
            <DataLoading size="compact" label="加载筹码数据…" />
          ) : overviewQuery.isError && !overview ? (
            <DataError
              size="compact"
              title="市场概览获取失败"
              description={overviewQuery.error.message}
              onRetry={() => void overviewQuery.refetch()}
            />
          ) : !overview ? (
            <DataEmpty size="compact" title="暂无市场概览" />
          ) : (
            <div className="space-y-3">
              <div className="text-caption flex justify-between">
                <span className="text-secondary">涨停家数</span>
                <span className="text-up font-number">{overview.limit_up_count}</span>
              </div>
              <div className="text-caption flex justify-between">
                <span className="text-secondary">跌停家数</span>
                <span className="text-down font-number">{overview.limit_down_count}</span>
              </div>
              <div className="text-caption flex justify-between">
                <span className="text-secondary">炸板率</span>
                <span className={`font-number ${bombRateClass}`}>{bombRate.toFixed(1)}%</span>
              </div>
              <div className="text-caption flex justify-between">
                <span className="text-secondary">涨跌比</span>
                <span className={`font-number ${riseRatio.class}`}>{riseRatio.display}</span>
              </div>
              <div className="border-hairline mt-3 border-t pt-3">
                <div className="text-caption flex justify-between">
                  <span className="text-secondary">风险提示</span>
                  <span className="text-warning font-number">{riskHint}</span>
                </div>
              </div>
            </div>
          )}
        </div>
      </div>
      <SentimentHistory />
    </div>
  )
}
