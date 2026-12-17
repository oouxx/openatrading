import { describe, expect, test } from "bun:test"
import { filterSessions } from "../src/lib/session-filter"

const sessions = [
  { id: "a", name: null, first_message: "昨日行情总结，以及财经早报" },
  { id: "b", name: "复盘模板", first_message: "原始提问" },
  { id: "c", name: null, first_message: null },
]

describe("filterSessions", () => {
  test("没有命名时按 first_message 搜索（侧栏显示的就是它）", () => {
    const result = filterSessions(sessions, "财经早报")
    expect(result.map((s) => s.id)).toEqual(["a"])
  })

  test("有名字时按名字搜索", () => {
    expect(filterSessions(sessions, "复盘模板").map((s) => s.id)).toEqual(["b"])
  })

  test("空查询返回原列表，大小写不敏感", () => {
    expect(filterSessions(sessions, "   ")).toHaveLength(3)
    const upper = [{ id: "x", name: "OpenAI 复盘", first_message: null }]
    expect(filterSessions(upper, "openai")).toHaveLength(1)
  })

  test("名称与消息都没有时按 id 匹配", () => {
    expect(filterSessions(sessions, "c").map((s) => s.id)).toEqual(["c"])
  })
})
