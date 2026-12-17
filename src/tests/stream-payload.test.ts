import { describe, expect, test } from "bun:test"
import { pickSymbolPayload } from "../src/lib/stream-payload"

const quote = (symbol: string) => ({ symbol, last_px: 1 })

describe("pickSymbolPayload", () => {
  test("精确命中", () => {
    const payload = { "600519.SS": quote("600519.SS"), "000001.SZ": quote("000001.SZ") }
    expect(pickSymbolPayload(payload, "600519.SS")).toEqual(quote("600519.SS"))
  })

  test("请求不带后缀 / 键不带后缀都能对上", () => {
    expect(pickSymbolPayload({ "600519.SS": quote("600519.SS") }, "600519")).toEqual(
      quote("600519.SS")
    )
    expect(pickSymbolPayload({ "600519": quote("600519") }, "600519.SS")).toEqual(quote("600519"))
  })

  test("并集里有多只票时不乱认：找不到就是 undefined", () => {
    const payload = { "600519.SS": quote("600519.SS"), "000001.SZ": quote("000001.SZ") }
    expect(pickSymbolPayload(payload, "300308.SZ")).toBeUndefined()
  })

  test("只有一条但是别人的票也不能兜底（回放的上一帧可能只含另一只票）", () => {
    expect(pickSymbolPayload({ "600519.SS": quote("600519.SS") }, "300308.SZ")).toBeUndefined()
  })

  test("同一裸码不同交易所不能串：000001.SS 是上证指数，000001.SZ 是平安银行", () => {
    const payload = { "000001.SZ": quote("000001.SZ") }
    expect(pickSymbolPayload(payload, "000001.SS")).toBeUndefined()
    expect(pickSymbolPayload({ "000001.SS": quote("000001.SS") }, "000001.SZ")).toBeUndefined()
  })

  test("旧的单发对象形状：声明了同一只票才认", () => {
    expect(pickSymbolPayload(quote("600519.SS"), "600519.SS")).toEqual(quote("600519.SS"))
    expect(pickSymbolPayload(quote("600519.SS"), "300308.SZ")).toBeUndefined()
    expect(pickSymbolPayload(quote("000001.SZ"), "000001.SS")).toBeUndefined()
  })

  test("错误 payload 不当作数据", () => {
    expect(pickSymbolPayload({ error: "boom" }, "600519.SS")).toBeUndefined()
  })
})
