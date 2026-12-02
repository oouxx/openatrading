/**
 * `/app` 的入口门槛：能不能渲染由服务端的**运行时**配置决定
 * （`[service] app_secret`），前端只负责带上 `?secret=` 去问一次。
 *
 * 注意这是**隐藏入口**，不是安全边界：
 * - 会话解锁标记只存在 sessionStorage，手动写就能绕过；
 * - 其余 `/api/*` 不做鉴权，知道接口的人仍能直接取数据。
 */

const UNLOCK_KEY = "openatrading-app-unlocked"

export interface GateDecision {
  /** 服务端是否配置了入口密码。 */
  required: boolean
  /** 本标签页本次会话已解锁。 */
  unlocked: boolean
  /** 本次带来的 `?secret=` 已通过服务端校验。 */
  verified: boolean
}

/** 纯函数，便于测试。 */
export function gateAllows(decision: GateDecision): boolean {
  if (!decision.required) return true
  return decision.unlocked || decision.verified
}

/** 本会话是否已经解锁（刷新页面不用重新带 secret）。 */
export function isUnlocked(): boolean {
  try {
    return sessionStorage.getItem(UNLOCK_KEY) === "1"
  } catch {
    return false
  }
}

export function markUnlocked(): void {
  try {
    sessionStorage.setItem(UNLOCK_KEY, "1")
  } catch {
    // 隐私模式下写不了：下次访问仍需要带上 secret。
  }
}
