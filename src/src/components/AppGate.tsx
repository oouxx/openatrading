import { useEffect, useState, type ReactNode } from "react"
import { Navigate } from "react-router-dom"

import { gateAllows, isUnlocked, markUnlocked } from "@/lib/app-secret"
import { getApiBaseUrl } from "@/stores/data"
import { isTauri } from "@/lib/env"
import { Skeleton } from "@/components/ui/skeleton"

/**
 * `/app` 的入口门槛：服务端没配 `app_secret` 直接放行；配了就要带对的
 * `?secret=`（带一次之后本标签页记住）。
 *
 * 判定逻辑在 `gateAllows`（纯函数、有单测）；这里只负责发请求与状态切换。
 */
export default function AppGate({ children }: { children: ReactNode }) {
  // 桌面端不走 HTTP，也没有 `/app` 路由。
  const [state, setState] = useState<"checking" | "allowed" | "denied">(
    isTauri ? "allowed" : "checking"
  )

  useEffect(() => {
    if (isTauri) return

    let cancelled = false
    const decide = async () => {
      const base = getApiBaseUrl()
      const required = await fetchGateRequired(base)
      let verified = false
      if (required && !isUnlocked()) {
        const supplied = new URLSearchParams(window.location.search).get("secret")
        verified = supplied !== null && supplied !== "" && (await unlockApp(base, supplied))
        if (verified) markUnlocked()
      }
      if (cancelled) return
      setState(gateAllows({ required, unlocked: isUnlocked(), verified }) ? "allowed" : "denied")
    }
    void decide()
    return () => {
      cancelled = true
    }
  }, [])

  if (state === "checking") {
    return (
      <div className="bg-canvas flex min-h-screen items-center justify-center p-8">
        <Skeleton className="h-8 w-48" />
      </div>
    )
  }
  if (state === "denied") return <Navigate to="/" replace />
  return <>{children}</>
}

/** `GET /api/app/gate`；老网关没有这个接口时当作不设门槛，但要留个日志。 */
async function fetchGateRequired(base: string): Promise<boolean> {
  try {
    const resp = await fetch(`${base}/api/app/gate`)
    if (!resp.ok) {
      console.warn(`[app-gate] /api/app/gate 不可用（HTTP ${resp.status}），按未设门槛处理`)
      return false
    }
    const body = (await resp.json()) as { required?: boolean }
    return body.required === true
  } catch (e) {
    console.warn("[app-gate] 读取入口配置失败，按未设门槛处理", e)
    return false
  }
}

/** `POST /api/app/unlock`。 */
async function unlockApp(base: string, secret: string): Promise<boolean> {
  try {
    const resp = await fetch(`${base}/api/app/unlock`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ secret }),
    })
    if (!resp.ok) {
      console.warn(`[app-gate] secret 校验失败（HTTP ${resp.status}）`)
      return false
    }
    return true
  } catch {
    return false
  }
}
