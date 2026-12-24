import { create } from "zustand"

/** 工作区当前"正在看"的那只股票。 */
export interface ActiveStock {
  /** 行情代码（如 `600519.SS`），K 线与盘口接口都吃这个格式 */
  code: string
  name: string
}

interface ActiveStockState {
  stock: ActiveStock | null
  set: (stock: ActiveStock | null) => void
}

/** 工作区当前标的；未解绑的看盘格都读同一份，只存内存。 */
export const useActiveStockStore = create<ActiveStockState>((set) => ({
  stock: null,
  // 重复设置同一只票不触发更新。
  set: (stock) => set((state) => (stock && state.stock?.code === stock.code ? state : { stock })),
}))
