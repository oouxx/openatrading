import { useEffect } from "react"
import { eachLeaf } from "@/lib/layoutTypes"
import { useLayoutStore } from "@/stores/layoutStore"
import { combosFor, useLayoutShortcutStore } from "@/stores/layoutShortcutStore"
import { pressedCombo } from "@/lib/shortcuts"
import { useRightPanelStore } from "@/stores/rightPanelStore"
import { useUiStore } from "@/stores/ui"

/**
 * 工作区的全局快捷键：布局切换（默认 ⌘1–9，可自定义）、⌘, 设置、⌘E/⌘S 编辑结构、
 * ⌘↵ 放大格子、Esc 逐层返回。数字按物理键位判断，输入框聚焦时不抢键。
 */
export function useWorkspaceShortcuts() {
  const setLayout = useLayoutStore((s) => s.setLayout)
  const stopEditing = useLayoutStore((s) => s.stopEditing)

  useEffect(() => {
    /** 光标在输入框里时让位给文本编辑，别把按键抢走。 */
    const inEditable = (event: KeyboardEvent) => {
      // 目标可能不是元素（window/document）。
      const target = event.target
      if (!(target instanceof HTMLElement)) return false
      return (
        target.tagName === "INPUT" ||
        target.tagName === "TEXTAREA" ||
        target.isContentEditable ||
        target.getAttribute("role") === "textbox"
      )
    }

    const handler = (event: KeyboardEvent) => {
      const mod = event.metaKey || event.ctrlKey

      // ⌘, 打开设置（已在设置页则保持）。
      if (mod && !event.altKey && event.key === ",") {
        event.preventDefault()
        useUiStore.getState().setMode("settings")
        return
      }

      // ⌘S 结束编辑；同时阻止浏览器保存网页。
      if (mod && !event.altKey && event.key.toLowerCase() === "s") {
        event.preventDefault()
        if (useLayoutStore.getState().editingId) stopEditing()
        return
      }

      // ⌘E 编辑当前布局；内置布局先克隆再编辑。
      if (mod && !event.altKey && event.key.toLowerCase() === "e" && !inEditable(event)) {
        event.preventDefault()
        const state = useLayoutStore.getState()
        if (state.editingId) return
        const layout = state.layouts.find((item) => item.id === state.activeId)
        if (!layout) return
        if (layout.builtin) {
          const cloned = state.cloneLayout(layout.id)
          useLayoutStore.getState().startEditing(cloned)
        } else {
          state.startEditing(layout.id)
        }
        return
      }

      // Esc 优先级：子页面 → 还原放大格 → 退出编辑态。
      if (event.key === "Escape") {
        const state = useLayoutStore.getState()
        const activeId = state.activePaneId
        const detailPane =
          activeId && state.paneDetail[activeId] ? activeId : Object.keys(state.paneDetail)[0]
        if (detailPane) {
          state.closePaneDetail(detailPane)
          return
        }
        const panel = useRightPanelStore.getState()
        if (panel.plateTarget) {
          panel.closePlate()
          return
        }
        if (state.maximizedPaneId) {
          state.setMaximizedPane(null)
          return
        }
        if (state.editingId) stopEditing()
        return
      }

      // ⌘↵ 放大/还原光标所在格；输入框和弹窗存在时不抢键。
      if (
        mod &&
        !event.shiftKey &&
        !event.altKey &&
        event.key === "Enter" &&
        !inEditable(event) &&
        !document.querySelector('[role="dialog"]')
      ) {
        event.preventDefault()
        const state = useLayoutStore.getState()
        const layout = state.layouts.find((item) => item.id === state.activeId)
        if (!layout) return
        if (state.maximizedPaneId) {
          state.setMaximizedPane(null)
          return
        }
        // 没有当前格时放大第一格。
        let target = state.activePaneId
        if (!target) {
          eachLeaf(layout.root, (leaf) => {
            target ??= leaf.id
          })
        }
        if (target) state.setMaximizedPane(target)
        return
      }

      // 布局快捷键。
      if (!inEditable(event)) {
        const combo = pressedCombo(event)
        const bindings = combosFor(
          useLayoutStore.getState().layouts,
          useLayoutShortcutStore.getState().combos
        )
        // 非 macOS 同时接受 meta/ctrl。
        const target =
          bindings.find((item) => item.combo === combo) ??
          (combo.startsWith("Ctrl+")
            ? bindings.find((item) => item.combo === combo.replace(/^Ctrl\+/, "Meta+"))
            : undefined)
        if (target) {
          event.preventDefault()
          if (useUiStore.getState().mode !== "chat") useUiStore.getState().setMode("chat")
          setLayout(target.layoutId)
          return
        }
      }
    }
    window.addEventListener("keydown", handler)
    return () => window.removeEventListener("keydown", handler)
  }, [setLayout, stopEditing])
}
