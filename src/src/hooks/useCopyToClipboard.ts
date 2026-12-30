import { useCallback, useEffect, useRef, useState } from "react"

/**
 * 复制到剪贴板，并在 `ms` 毫秒内把 `copied` 置为 true（按钮显示「已复制」）。
 * 卸载时清掉定时器，避免对已卸载组件 setState。
 */
export function useCopyToClipboard(ms = 2000) {
  const [copied, setCopied] = useState(false)
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null)

  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current)
    },
    []
  )

  const copy = useCallback(
    (text: string) => {
      void navigator.clipboard?.writeText(text).then(() => {
        setCopied(true)
        if (timer.current) clearTimeout(timer.current)
        timer.current = setTimeout(() => setCopied(false), ms)
      })
    },
    [ms]
  )

  return { copied, copy }
}
