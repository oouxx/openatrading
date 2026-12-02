import { describe, expect, test } from "bun:test"

import { gateAllows } from "../src/lib/app-secret"

const base = { required: true, unlocked: false, verified: false }

describe("/app 入口门槛", () => {
  test("服务端没配密码：直接放行", () => {
    expect(gateAllows({ ...base, required: false })).toBe(true)
  })

  test("配了密码：带对 secret 或本会话已解锁才放行", () => {
    expect(gateAllows(base)).toBe(false)
    expect(gateAllows({ ...base, verified: true })).toBe(true)
    expect(gateAllows({ ...base, unlocked: true })).toBe(true)
  })
})
