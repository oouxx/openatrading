import { useCallback, useMemo } from "react"
import { useActiveStockStore, type ActiveStock } from "@/stores/activeStockStore"
import { useLayoutStore } from "@/stores/layoutStore"

export interface PaneStock {
  /** 这一格此刻在看的票（还没选过标的时为 `null`）。 */
  stock: ActiveStock | null
  /** 解绑过：固定在 `stock` 上，不再跟工作区标的走。 */
  pinned: boolean
  /** 换票：跟随中的格子改工作区标的，已解绑的格子改自己的固定值。 */
  select: (code: string, name: string) => void
  /** 解绑 / 恢复跟随。 */
  togglePinned: () => void
}

/**
 * 看盘格的标的来源：默认跟随 activeStockStore；解绑后把固定标的写入布局
 *（自定义布局写叶子，内置布局写 presetSymbols 覆盖表）。
 */
export function usePaneStock({
  layoutId,
  leafId,
  symbol,
  symbolName,
}: {
  layoutId: string
  leafId: string
  /** 布局里记着的固定值（自定义布局写在叶子上）。 */
  symbol?: string
  symbolName?: string
}): PaneStock {
  const override = useLayoutStore((s) => s.presetSymbols[layoutId]?.[leafId])
  const setPaneSymbol = useLayoutStore((s) => s.setPaneSymbol)
  const followActiveStock = useLayoutStore((s) => s.followActiveStock)
  const active = useActiveStockStore((s) => s.stock)
  const setActive = useActiveStockStore((s) => s.set)

  // 内置布局固定值写入覆盖表。
  const pinnedCode = symbol ?? override?.code
  const pinnedName = symbol ? symbolName : override?.name
  const pinned = !!pinnedCode

  const stock = useMemo(
    () => (pinnedCode ? { code: pinnedCode, name: pinnedName ?? pinnedCode } : active),
    [pinnedCode, pinnedName, active]
  )

  const select = useCallback(
    (code: string, name: string) => {
      // 已解绑格改自己的固定值；跟随格只更新工作区当前标的。
      if (pinned) setPaneSymbol(layoutId, leafId, code, name)
      setActive({ code, name })
    },
    [pinned, layoutId, leafId, setPaneSymbol, setActive]
  )

  const togglePinned = useCallback(() => {
    if (!pinned) {
      if (stock) setPaneSymbol(layoutId, leafId, stock.code, stock.name)
      return
    }
    followActiveStock(layoutId, leafId)
  }, [pinned, stock, layoutId, leafId, setPaneSymbol, followActiveStock])

  return { stock, pinned, select, togglePinned }
}
