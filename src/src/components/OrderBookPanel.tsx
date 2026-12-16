import { OrderBookLadder } from "@/components/OrderBookLadder"
import { useOrderBook } from "@/hooks/query/useOrderBook"

/**
 * 五档行情面板：标题 + 盘口十档（同花顺式排版见 `OrderBookLadder`）。
 *
 * 数据走行情通道（`useOrderBook`，后端每个 symbol 只跑一条上游轮询），
 * 所以面板开着的时间越长数据越新，而不是打开那一刻的快照。
 */
export function OrderBookPanel({
  symbol,
  name,
  placeholder = "选择股票后显示五档行情",
  className,
  showHeader = true,
}: {
  symbol: string
  name?: string
  /** 没有标的时的说明文案（弹窗与格子里的措辞不同） */
  placeholder?: string
  className?: string
  /** 弹窗里用「五档 · 名称」做区头；格子里表头已经显示名称了，不需要重复 */
  showHeader?: boolean
}) {
  const { book, error } = useOrderBook(symbol)

  if (!symbol) {
    return (
      <div
        className={`border-hairline text-tertiary text-caption flex h-full min-h-24 items-center justify-center rounded-lg border border-dashed px-3 text-center ${
          className ?? ""
        }`}
      >
        {placeholder}
      </div>
    )
  }

  return (
    <div
      className={`border-hairline flex min-w-0 flex-col rounded-lg border px-1 py-1.5 ${className ?? ""}`}
    >
      {showHeader && (
        <div className="text-tertiary text-caption mb-1 shrink-0 px-1 leading-none">
          五档{name ? ` · ${name}` : ""}
        </div>
      )}
      <OrderBookLadder book={book} error={error} />
    </div>
  )
}
