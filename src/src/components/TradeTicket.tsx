import { useEffect, useRef, useState } from "react"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Command, CommandEmpty, CommandItem, CommandList } from "@/components/ui/command"
import { useRoleAccount } from "@/hooks/query/useRoleQueries"
import { usePlaceOrder } from "@/hooks/query/useRoleMutations"
import { useRealtimeQuote } from "@/hooks/query/useRealtimeQuote"
import { searchStocks } from "@/lib/stock-utils"
import { formatMoney } from "@/lib/format"
import {
  BOARD_LOT,
  buyShareOptions,
  extractStockCode,
  maxBuyableShares,
  sellShareOptions,
} from "@/lib/trade"
import type { RolePosition, StockSearchItem } from "@/stores/data"

/** 模拟盘下单表单：弹窗（模拟盘页）与网格下单格共用同一套校验与快捷仓位。 */

const DASH = "—"

function errorText(error: unknown): string {
  if (error instanceof Error) return error.message
  return error ? String(error) : "未知错误"
}

function FieldError({ children }: { children: string }) {
  return <p className="text-danger text-caption mt-1">{children}</p>
}

/** 下单表单字段：label + 内联提示 + 控件 + 错误。 */
function OrderField({
  label,
  id,
  hint,
  error,
  children,
}: {
  label: string
  id: string
  /** 内联提示（现价、最多可买股数等）。 */
  hint?: React.ReactNode
  error?: string | null
  children: React.ReactNode
}) {
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-baseline justify-between gap-2">
        {/* 窄格里 label 会被内联提示挤到逐字换行（"股/数"），它比提示重要，不许折 */}
        <label htmlFor={id} className="text-secondary text-caption shrink-0 whitespace-nowrap">
          {label}
        </label>
        {hint}
      </div>
      {children}
      {error && <FieldError>{error}</FieldError>}
    </div>
  )
}

/** 下单摘要：常驻显示关键金额（字段非法时显示 —）。 */
function OrderSummary({
  rows,
  warn,
}: {
  rows: { label: string; value: React.ReactNode; strong?: boolean }[]
  warn?: string | null
}) {
  return (
    <div className="bg-canvas border-hairline text-caption flex flex-col gap-0.5 rounded-lg border px-2.5 py-1.5">
      {rows.map((r) => (
        <div key={r.label} className="flex items-center justify-between gap-3">
          <span className="text-secondary">{r.label}</span>
          <span
            className={`font-number ${r.strong ? "text-primary font-medium" : "text-secondary"}`}
          >
            {r.value}
          </span>
        </div>
      ))}
      {warn && <p className="text-warning">{warn}</p>}
    </div>
  )
}

function QuickShares({
  options,
  value,
  onPick,
}: {
  options: { label: string; shares: number }[]
  value: string
  onPick: (shares: number) => void
}) {
  if (options.length === 0) return null
  return (
    <div className="flex flex-wrap items-center gap-1">
      {options.map((option) => (
        <Button
          key={option.label}
          type="button"
          variant="outline"
          size="xs"
          onClick={() => onPick(option.shares)}
          aria-pressed={value === String(option.shares)}
          className={`h-6 px-2 ${
            value === String(option.shares)
              ? "border-brand text-brand hover:border-brand hover:text-brand"
              : "border-hairline text-secondary hover:bg-hover"
          }`}
        >
          {option.label}
        </Button>
      ))}
    </div>
  )
}

// ── 买入 ──────────────────────────────────────────────

export function BuyTicketForm({
  roleName,
  preset,
  onSymbolChange,
  onDone,
}: {
  roleName: string
  /** 已确定的标的（网格跟随当前股票时传入）；换标的由父级 key 重挂载。 */
  preset?: { code: string; name: string } | null
  /** 标的变更时通知外部更新五档。 */
  onSymbolChange?: (code: string) => void
  onDone?: () => void
}) {
  const placeOrder = usePlaceOrder()
  const { data: account } = useRoleAccount(roleName)
  const [symbol, setSymbol] = useState(preset?.code ?? "")
  const [stockName, setStockName] = useState(preset?.name ?? "")
  const [shares, setShares] = useState("")
  // null 表示跟随现价；空字符串表示用户主动清空。
  const [priceOverride, setPriceOverride] = useState<string | null>(null)
  const [attempted, setAttempted] = useState(false)
  const [formError, setFormError] = useState<string | null>(null)
  const [results, setResults] = useState<StockSearchItem[]>([])
  const [searching, setSearching] = useState(false)
  const [searched, setSearched] = useState(false)
  const [searchError, setSearchError] = useState<string | null>(null)
  // 从下拉选中后回填代码，记录要跳过的具体代码，避免再次搜索弹回下拉。
  const skipSearchFor = useRef<string | null>(null)
  const commandRef = useRef<HTMLDivElement | null>(null)
  const sharesRef = useRef<HTMLInputElement | null>(null)
  // 候选由外部过滤，cmdk 不会自动重选第一行，这里自行记录高亮项。
  const [activeCode, setActiveCode] = useState<string | null>(null)
  const highlightedCode = results.some((item) => item.code === activeCode)
    ? activeCode
    : (results[0]?.code ?? null)

  // 只对合法 6 位代码拉行情。
  const quoteSymbol = extractStockCode(symbol) ?? ""
  const { data: quote, isLoading: quoteLoading } = useRealtimeQuote(quoteSymbol)
  const livePx = typeof quote?.last_px === "number" && quote.last_px > 0 ? quote.last_px : null
  // 非交易状态不自动带入现价（停牌或休市时上游无法区分）。
  const suspended = !!quote?.trade_status && quote.trade_status !== "TRADE"
  const autoPx = suspended ? null : livePx
  const price = priceOverride ?? (autoPx === null ? "" : autoPx.toFixed(2))
  // 有代码但拿不到现价时，提示用户手动填写。
  const quoteMissing = quoteSymbol !== "" && !quoteLoading && livePx === null
  const cash = account?.cash ?? null
  const maxShares = maxBuyableShares(cash, Number(price))

  const handleSymbolChange = (value: string) => {
    setSymbol(value)
    onSymbolChange?.(value)
    // 代码变化后旧股票名称和价格立即失效。
    setStockName("")
    setPriceOverride(null)
    setResults([])
    setSearched(false)
    setSearchError(null)
    setSearching(value.trim() !== "")
  }

  useEffect(() => {
    const q = symbol.trim()
    if (skipSearchFor.current === q) {
      skipSearchFor.current = null
      return
    }
    skipSearchFor.current = null
    if (!q) return
    let cancelled = false
    const timer = setTimeout(async () => {
      setSearching(true)
      try {
        const items = await searchStocks(q)
        if (cancelled) return
        // 指数不能下单（000001 裸码落到后端会成为平安银行）。
        setResults(items.filter((item) => item.kind !== "index"))
      } catch (e) {
        if (cancelled) return
        setResults([])
        // 搜索失败要明确提示，避免误显示为「无匹配股票」。
        setSearchError(errorText(e))
      } finally {
        if (!cancelled) {
          setSearching(false)
          setSearched(true)
        }
      }
    }, 300)
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }, [symbol])

  const pickStock = (item: StockSearchItem) => {
    const picked = item.symbol ?? item.code
    skipSearchFor.current = picked
    setSymbol(picked)
    onSymbolChange?.(picked)
    setStockName(item.name)
    setPriceOverride(null)
    setResults([])
    setSearched(false)
    setSearchError(null)
    // 选中时让未完成的旧请求失效，避免 finally 重置新的搜索状态。
    setSearching(false)
    // 选完股票直接接着填股数，不用再点一下输入框
    sharesRef.current?.focus()
  }

  // 无结果时也展开下拉，显示「无匹配股票」。
  const showSuggestions = symbol.trim() !== "" && (searching || searched || results.length > 0)

  // 方向键移动 cmdk 高亮，回车选中高亮项（失效时退回第一条）。
  const handleSymbolKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.nativeEvent.isComposing) return
    const pickable = showSuggestions && results.length > 0
    // 回车在代码框中选中候选，不提交表单。
    if (e.key === "Enter") {
      e.preventDefault()
      if (!pickable) return
      const active = results.find((item) => item.code === highlightedCode) ?? results[0]
      if (active) pickStock(active)
      return
    }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      if (!pickable) return
      e.preventDefault()
      commandRef.current?.dispatchEvent(new KeyboardEvent("keydown", { key: e.key, bubbles: true }))
    }
  }

  // ── 校验 ──
  const sharesNum = Number(shares)
  const priceNum = Number(price)
  const symbolOk = extractStockCode(symbol) !== null
  const sharesOk = shares.trim() !== "" && Number.isFinite(sharesNum) && sharesNum > 0
  const priceOk = price.trim() !== "" && Number.isFinite(priceNum) && priceNum > 0
  const lotOk = sharesOk && sharesNum % BOARD_LOT === 0
  const valid = symbolOk && sharesOk && lotOk && priceOk
  const estimated = sharesOk && priceOk ? sharesNum * priceNum : null

  const symbolError = attempted && !symbolOk ? "请输入 6 位股票代码，或从搜索结果中选择股票" : null
  const sharesError = attempted
    ? !sharesOk
      ? "股数必须为正数"
      : !lotOk
        ? `股数必须是 ${BOARD_LOT} 的整数倍`
        : null
    : null
  const priceError =
    attempted && !priceOk ? (quoteLoading ? "现价获取中，请稍候或手填" : "请填写买入价格") : null

  const quickShares = buyShareOptions(maxShares)
  // 没有价格时无法计算可买股数，此时不要报「资金不足」。
  const sharesHint =
    cash === null || !priceOk ? undefined : maxShares < BOARD_LOT ? (
      <span className="text-warning text-micro">可用资金不足一手</span>
    ) : (
      <span className="text-tertiary text-micro">最多 {maxShares} 股</span>
    )

  const handleSubmit = async () => {
    setAttempted(true)
    setFormError(null)
    if (!valid || placeOrder.isPending) return
    try {
      await placeOrder.mutateAsync({
        roleName,
        side: "buy",
        symbol: symbol.trim(),
        stockName: stockName.trim() || undefined,
        shares: sharesNum,
        price: priceNum,
      })
      setShares("")
      setAttempted(false)
      onDone?.()
    } catch (e) {
      // 展示后端返回的业务错误原因。
      setFormError(errorText(e))
    }
  }

  return (
    <form
      className="@container flex min-w-0 flex-1 flex-col gap-2"
      onSubmit={(e) => {
        e.preventDefault()
        void handleSubmit()
      }}
      onKeyDown={(e) => {
        // 输入法选词回车不提交表单。
        if (e.key === "Enter" && e.nativeEvent.isComposing) e.preventDefault()
      }}
    >
      {/* 预设标的（网格里）时股票名已在格子表头里，表单不再重复一遍 */}
      {!preset && (
        <OrderField label="股票" id="buy-symbol" error={symbolError}>
          <div className="relative">
            <Input
              id="buy-symbol"
              value={symbol}
              onChange={(e) => handleSymbolChange(e.target.value)}
              onKeyDown={handleSymbolKeyDown}
              placeholder="输入代码或名称，如 300272 / 开能健康"
              autoComplete="off"
              aria-invalid={symbolError ? true : undefined}
              className="font-number text-caption"
              autoFocus
            />
            {/* 搜索结果必须脱离表单文档流：列表高度不能把弹窗/格子撑大。 */}
            {showSuggestions && (
              <div className="border-hairline bg-elevated shadow-modal absolute inset-x-0 top-full z-20 mt-1 overflow-hidden rounded-lg border">
                <Command
                  ref={commandRef}
                  shouldFilter={false}
                  value={highlightedCode ?? undefined}
                  onValueChange={(value) => setActiveCode(value)}
                  className="bg-transparent"
                >
                  <CommandList className="max-h-52">
                    {searchError ? (
                      <div className="text-danger text-caption px-3 py-3">
                        股票搜索失败：{searchError}
                      </div>
                    ) : (
                      <CommandEmpty className="text-secondary text-caption py-3">
                        {searching ? "搜索中…" : "无匹配股票，可直接输入 6 位代码"}
                      </CommandEmpty>
                    )}
                    {results.map((r) => (
                      <CommandItem
                        key={r.code}
                        value={r.code}
                        onSelect={() => pickStock(r)}
                        className="hover:bg-hover data-selected:bg-hover text-caption flex cursor-pointer items-center gap-2 px-3 py-2"
                      >
                        <span className="font-number text-primary">{r.code}</span>
                        <span className="text-secondary truncate">{r.name}</span>
                      </CommandItem>
                    ))}
                  </CommandList>
                </Command>
              </div>
            )}
          </div>
        </OrderField>
      )}

      {/* 名称只做确认，不再提供手填输入框：留空时后端会用行情补全，
          手填名称只会带来拼错和前后不一致 */}
      {!preset && stockName && !showSuggestions && (
        <div className="text-caption -mt-1 flex items-center gap-2">
          <span className="text-primary truncate font-medium">{stockName}</span>
        </div>
      )}

      <div className="grid gap-x-3 gap-y-2 @[16rem]:grid-cols-2">
        <OrderField label="股数" id="buy-shares" hint={sharesHint} error={sharesError}>
          <Input
            id="buy-shares"
            ref={sharesRef}
            value={shares}
            onChange={(e) => setShares(e.target.value)}
            placeholder="100"
            inputMode="numeric"
            aria-invalid={sharesError ? true : undefined}
            className="font-number text-caption"
          />
        </OrderField>
        <OrderField
          label="价格"
          id="buy-price"
          hint={
            livePx !== null && priceOverride !== null ? (
              <Button
                type="button"
                variant="link"
                size="xs"
                onClick={() => setPriceOverride(null)}
                className="text-brand text-caption h-auto p-0"
              >
                恢复现价 {livePx.toFixed(2)}
              </Button>
            ) : quoteLoading && quoteSymbol ? (
              <span className="text-tertiary text-micro">行情加载中…</span>
            ) : quoteMissing ? (
              <span className="text-tertiary text-micro">取不到现价</span>
            ) : undefined
          }
          error={priceError}
        >
          <Input
            id="buy-price"
            value={price}
            onChange={(e) => setPriceOverride(e.target.value)}
            placeholder={autoPx === null ? "10.50" : autoPx.toFixed(2)}
            inputMode="decimal"
            aria-invalid={priceError ? true : undefined}
            className="font-number text-caption"
          />
        </OrderField>
      </div>

      <QuickShares options={quickShares} value={shares} onPick={(n) => setShares(String(n))} />

      <OrderSummary
        rows={[
          {
            label: "预估金额",
            value: estimated === null ? DASH : `¥${formatMoney(estimated)}`,
            strong: true,
          },
          { label: "可用资金", value: cash === null ? DASH : `¥${formatMoney(cash)}` },
        ]}
        warn={
          cash !== null && estimated !== null && estimated > cash + 0.005
            ? `超出可用资金 ¥${formatMoney(estimated - cash)}，下单会被拒绝`
            : null
        }
      />

      <div className="mt-auto flex items-center gap-2 pt-1">
        {formError && <span className="text-danger text-caption mr-auto">{formError}</span>}
        <Button type="submit" disabled={placeOrder.isPending} className="ml-auto">
          {placeOrder.isPending ? "提交中…" : "买入"}
        </Button>
      </div>
    </form>
  )
}

// ── 卖出 ──────────────────────────────────────────────

export function SellTicketForm({
  roleName,
  position,
  onDone,
}: {
  roleName: string
  position: RolePosition
  onDone?: () => void
}) {
  // T+1：当日买入不可卖；旧响应缺少该字段时退回持仓股数。
  const sellable = position.available_shares ?? position.shares
  // 被 T+1 锁定的股数需要向用户解释。
  const lockedToday = Math.max(0, position.shares - sellable)
  const placeOrder = usePlaceOrder()
  const [shares, setShares] = useState(String(sellable))
  const [price, setPrice] = useState(
    position.last_price === null ? "" : String(position.last_price)
  )
  const [attempted, setAttempted] = useState(false)
  const [formError, setFormError] = useState<string | null>(null)

  const sharesNum = Number(shares)
  const priceNum = Number(price)
  const sharesOk =
    shares.trim() !== "" &&
    Number.isFinite(sharesNum) &&
    Number.isInteger(sharesNum) &&
    sharesNum > 0 &&
    sharesNum <= sellable
  const priceOk = price.trim() !== "" && Number.isFinite(priceNum) && priceNum > 0
  const valid = sharesOk && priceOk
  // 已实现盈亏 =（卖价 − 成本价）× 股数。
  const estimatedPnl = sharesOk && priceOk ? (priceNum - position.cost_price) * sharesNum : null
  const estimatedAmount = sharesOk && priceOk ? sharesNum * priceNum : null
  const sellOptions = sellShareOptions(sellable)

  const sharesError = attempted
    ? shares.trim() === ""
      ? "请输入卖出股数"
      : !Number.isFinite(sharesNum) || sharesNum <= 0
        ? "股数必须为正数"
        : !Number.isInteger(sharesNum)
          ? "股数必须是整数"
          : sharesNum > sellable
            ? `最多可卖 ${sellable} 股`
            : null
    : null
  const priceError = attempted && !priceOk ? "价格必须为正数" : null

  const handleSubmit = async () => {
    setAttempted(true)
    setFormError(null)
    if (!valid || placeOrder.isPending) return
    try {
      await placeOrder.mutateAsync({
        roleName,
        side: "sell",
        symbol: position.symbol,
        stockName: position.stock_name,
        shares: sharesNum,
        price: priceNum,
      })
      setAttempted(false)
      onDone?.()
    } catch (e) {
      setFormError(errorText(e))
    }
  }

  // 全部持仓今日买入时直接提示，不展示无法提交的表单。
  if (sellable <= 0) {
    return (
      <p className="text-secondary text-caption">
        {position.stock_name || position.symbol} 今日买入的 {position.shares} 股按 T+1
        下一交易日才能卖出。
      </p>
    )
  }

  return (
    <form
      className="@container flex min-w-0 flex-1 flex-col gap-2"
      onSubmit={(e) => {
        e.preventDefault()
        void handleSubmit()
      }}
      onKeyDown={(e) => {
        // 输入法选词回车不提交表单。
        if (e.key === "Enter" && e.nativeEvent.isComposing) e.preventDefault()
      }}
    >
      <div className="text-caption flex min-w-0 items-baseline gap-2">
        <span className="text-primary truncate font-medium">
          {position.stock_name || position.symbol}
        </span>
        <span className="text-tertiary font-number truncate">
          成本 {formatMoney(position.cost_price)} · 持仓 {position.shares} 股
        </span>
      </div>

      {lockedToday > 0 && (
        <p className="text-warning text-caption">
          今日买入的 {lockedToday} 股按 T+1 下一交易日才能卖出
        </p>
      )}

      <div className="grid gap-x-3 gap-y-2 @[16rem]:grid-cols-2">
        <OrderField
          label="股数"
          id="sell-shares"
          hint={<span className="text-tertiary text-micro">最多 {sellable} 股</span>}
          error={sharesError}
        >
          <Input
            id="sell-shares"
            value={shares}
            onChange={(e) => setShares(e.target.value)}
            placeholder={String(sellable)}
            inputMode="numeric"
            aria-invalid={sharesError ? true : undefined}
            className="font-number text-caption"
          />
        </OrderField>
        <OrderField
          label="价格"
          id="sell-price"
          hint={<span className="text-tertiary text-micro">现价见五档</span>}
          error={priceError}
        >
          <Input
            id="sell-price"
            value={price}
            onChange={(e) => setPrice(e.target.value)}
            placeholder="10.50"
            inputMode="decimal"
            aria-invalid={priceError ? true : undefined}
            className="font-number text-caption"
          />
        </OrderField>
      </div>

      <QuickShares options={sellOptions} value={shares} onPick={(n) => setShares(String(n))} />

      <OrderSummary
        rows={[
          {
            label: "成交金额",
            value: estimatedAmount === null ? DASH : `¥${formatMoney(estimatedAmount)}`,
            strong: true,
          },
          {
            label: "预估盈亏",
            value:
              estimatedPnl === null
                ? DASH
                : `${estimatedPnl >= 0 ? "+" : "-"}¥${formatMoney(Math.abs(estimatedPnl))}`,
          },
        ]}
      />

      <div className="mt-auto flex items-center gap-2 pt-1">
        {formError && <span className="text-danger text-caption mr-auto">{formError}</span>}
        <Button type="submit" disabled={placeOrder.isPending} className="ml-auto">
          {placeOrder.isPending ? "提交中…" : "卖出"}
        </Button>
      </div>
    </form>
  )
}
