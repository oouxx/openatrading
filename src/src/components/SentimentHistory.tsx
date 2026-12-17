import { chartColors, withAlpha } from "@/lib/chartColors"

import { useRef, useEffect, useMemo } from "react"
import { createChart, ColorType, type IChartApi, type Time, LineSeries } from "lightweight-charts"
import { useSentimentHistory } from "@/hooks/query/useSentimentHistory"
import { DataEmpty, DataError, DataLoading } from "@/components/data-state"
import { useUiStore } from "@/stores/ui"

export default function SentimentHistory() {
  const theme = useUiStore((state) => state.theme)
  const containerRef = useRef<HTMLDivElement>(null)
  const chartRef = useRef<IChartApi | null>(null)
  const historyQuery = useSentimentHistory()
  const raw = useMemo(() => historyQuery.data ?? [], [historyQuery.data])

  const chartData = useMemo(() => {
    const rows = (raw as Array<{ date: string; sentiment: number }>).slice(-10)
    return rows.map((d) => ({ time: d.date as Time, value: d.sentiment }))
  }, [raw])

  useEffect(() => {
    if (!containerRef.current || !chartData.length) return

    chartRef.current?.remove()

    const chart = createChart(containerRef.current, {
      width: containerRef.current.clientWidth,
      height: 200,
      layout: {
        attributionLogo: false,
        background: { type: ColorType.Solid, color: "transparent" },
        textColor: chartColors.tertiary(),
        fontSize: 12,
      },
      grid: {
        vertLines: { color: withAlpha(chartColors.primary(), 0.06) },
        horzLines: { color: withAlpha(chartColors.primary(), 0.06) },
      },
      timeScale: { borderColor: withAlpha(chartColors.primary(), 0.06), timeVisible: false },
      rightPriceScale: { borderColor: withAlpha(chartColors.primary(), 0.06), autoScale: true },
      crosshair: {
        vertLine: { color: withAlpha(chartColors.primary(), 0.1) },
        horzLine: { color: withAlpha(chartColors.primary(), 0.1) },
      },
    })

    const series = chart.addSeries(LineSeries, {
      color: chartColors.brand(),
      lineWidth: 2,
      crosshairMarkerVisible: true,
      crosshairMarkerRadius: 4,
      lastValueVisible: true,
      priceLineVisible: false,
    })

    series.setData(chartData)

    const last = chartData[chartData.length - 1]
    if (last) {
      series.createPriceLine({
        price: last.value,
        color: chartColors.brand(),
        lineStyle: 2 as const,
        lineWidth: 1,
        axisLabelVisible: false,
        // title: `今日 ${last.value.toFixed(1)}`,
      })
    }

    chart.timeScale().fitContent()
    chartRef.current = chart

    return () => chart.remove()
  }, [chartData, theme])

  return (
    <div className="bg-surface border-hairline p-card-inner rounded-lg border">
      <h3 className="text-caption text-primary mb-4 font-medium">情绪历史走势（近 10 日）</h3>
      {historyQuery.isPending ? (
        <DataLoading size="compact" label="加载情绪历史…" />
      ) : historyQuery.isError && chartData.length === 0 ? (
        <DataError
          size="compact"
          title="情绪历史获取失败"
          description={historyQuery.error.message}
          onRetry={() => void historyQuery.refetch()}
        />
      ) : !chartData.length ? (
        <DataEmpty size="compact" title="暂无情绪历史数据" />
      ) : (
        <div ref={containerRef} style={{ height: 200 }} />
      )}
    </div>
  )
}
