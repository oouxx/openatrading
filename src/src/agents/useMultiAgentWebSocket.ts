// 每个活跃会话独立维护一条 WebSocket 连接与转写列表。

import { useCallback, useEffect, useMemo, useRef } from "react"
import { sendWithOptimisticUserTurn } from "./promptDispatch"
import { appendUserTurn, applyEvent, canReplaceWithHistory, historyToTurns } from "./reducer"
import type {
  HistoryMessage,
  PromptFile,
  PromptImage,
  TranscriptEvent,
  TranscriptTurn,
} from "./types"
import { getApiBaseUrl } from "@/stores/data"

export enum ReadyState {
  UNINSTANTIATED = -1,
  CONNECTING = 0,
  OPEN = 1,
  CLOSING = 2,
  CLOSED = 3,
}

function wsBaseUrl(): string {
  const base = getApiBaseUrl()
  if (base) {
    return base.replace(/^http:/, "ws:").replace(/^https:/, "wss:")
  }
  return `${window.location.protocol === "https:" ? "wss" : "ws"}://${window.location.host}`
}

// ── Internal connection state ────────────────────────────────────────────

interface ConnectionState {
  ws: WebSocket | null
  turns: TranscriptTurn[]
  readyState: ReadyState
  reconnectCount: number
  reconnectTimer: ReturnType<typeof setTimeout> | null
  readyResolve: (() => void) | null
  /** 已收到的最大事件 seq；重连时通过 lastSeq 补发缺口。 */
  lastSeq: number
  /** turns 的单调版本号，防止过期历史快照覆盖实时内容。 */
  turnRevision: number
  /** 最新一次历史请求号，忽略重叠请求的旧响应。 */
  historyRequestSeq: number
}

function createConnectionState(): ConnectionState {
  return {
    ws: null,
    turns: [],
    readyState: ReadyState.UNINSTANTIATED,
    reconnectCount: 0,
    reconnectTimer: null,
    readyResolve: null,
    lastSeq: 0,
    turnRevision: 0,
    historyRequestSeq: 0,
  }
}

function teardownConnection(conn: ConnectionState) {
  if (conn.ws) {
    conn.ws.onopen = null
    conn.ws.onclose = null
    conn.ws.onmessage = null
    conn.ws.onerror = null
    if (conn.ws.readyState === WebSocket.OPEN || conn.ws.readyState === WebSocket.CONNECTING) {
      conn.ws.close()
    }
    conn.ws = null
  }
  if (conn.reconnectTimer) {
    clearTimeout(conn.reconnectTimer)
    conn.reconnectTimer = null
  }
  // Resolve any pending waitForReady promise so callers don't hang forever.
  conn.readyResolve?.()
  conn.readyResolve = null
  conn.readyState = ReadyState.CLOSED
}

// ── Hook ─────────────────────────────────────────────────────────────────

export interface UseMultiAgentWebSocketOptions {
  /** Called when any session's turns are updated */
  onTurnsUpdate?: (sessionId: string, turns: TranscriptTurn[]) => void
  /** Called when a terminal event (agent_end / notice) is received for a session */
  onTerminal?: (sessionId: string) => void
}

export function useMultiAgentWebSocket(
  sessionIds: string[],
  options: UseMultiAgentWebSocketOptions = {}
) {
  const connectionsRef = useRef<Map<string, ConnectionState>>(new Map())
  const optionsRef = useRef(options)
  const mountedRef = useRef(true)

  useEffect(() => {
    optionsRef.current = options
  }, [options])

  const prevSessionIdsRef = useRef<string[]>([])

  // ── History loading ────────────────────────────────────────────────────

  const fetchHistory = useCallback(
    async (sid: string, conn: ConnectionState, isStreaming = false) => {
      try {
        const requestSeq = ++conn.historyRequestSeq
        const revisionAtRequest = conn.turnRevision
        const base = getApiBaseUrl()
        const res = await fetch(`${base}/api/ai/sessions/${sid}/messages`)
        if (!res.ok) return
        const msgs: HistoryMessage[] = await res.json()
        if (!msgs || msgs.length === 0) return
        if (requestSeq !== conn.historyRequestSeq || conn.turnRevision !== revisionAtRequest) {
          return
        }
        // 流式会话的实时转写优先于历史快照，否则正在看的回复会消失。
        if (!canReplaceWithHistory(conn.turns, isStreaming)) return
        const turns = historyToTurns(msgs)
        conn.turns = turns
        conn.turnRevision++
        if (mountedRef.current) {
          optionsRef.current.onTurnsUpdate?.(sid, [...turns])
        }
      } catch {
        // History loading is best-effort; live events will still arrive.
      }
    },
    []
  )

  // onclose 内部会重连自身，用 ref 持有最新回调避免循环依赖。
  const connectSessionRef = useRef<(sid: string, conn: ConnectionState) => void>(() => {})

  const connectSession = useCallback(
    (sid: string, conn: ConnectionState) => {
      if (!mountedRef.current) return

      const lastSeqParam = conn.lastSeq > 0 ? `&lastSeq=${conn.lastSeq}` : ""
      const url = `${wsBaseUrl()}/api/ai/sessions/ws?id=${sid}${lastSeqParam}`
      conn.readyState = ReadyState.CONNECTING

      const ws = new WebSocket(url)
      conn.ws = ws

      ws.onopen = () => {
        if (!mountedRef.current || ws !== conn.ws) return
        conn.readyState = ReadyState.OPEN
        conn.reconnectCount = 0
        conn.readyResolve?.()
        conn.readyResolve = null
        // 首次连接拉完整历史；重连由服务端按 lastSeq 补发缺口。
        if (conn.lastSeq === 0) {
          fetchHistory(sid, conn)
        }
      }

      ws.onclose = () => {
        if (!mountedRef.current || ws !== conn.ws) return
        conn.readyState = ReadyState.CLOSED

        const maxAttempts = 20
        if (conn.reconnectCount < maxAttempts) {
          const delay = Math.min(1000 * Math.pow(1.5, conn.reconnectCount), 30000)
          conn.reconnectCount++
          if (conn.reconnectTimer) clearTimeout(conn.reconnectTimer)
          conn.reconnectTimer = setTimeout(() => {
            if (mountedRef.current && ws === conn.ws) connectSessionRef.current(sid, conn)
          }, delay)
        }
      }

      ws.onerror = () => {}

      ws.onmessage = (event: MessageEvent) => {
        if (!mountedRef.current || ws !== conn.ws) return
        try {
          const parsed = JSON.parse(event.data) as Record<string, unknown>
          // 缺口过大无法补发时，清空转写并重新拉完整历史。
          if (parsed.kind === "session" && parsed.type === "resync_required") {
            conn.turns = []
            conn.turnRevision++
            optionsRef.current.onTurnsUpdate?.(sid, [])
            fetchHistory(sid, conn)
            const seq = Number(parsed.seq)
            if (Number.isFinite(seq) && seq > 0) conn.lastSeq = seq
            return
          }
          // 按 seq 去重；seq=0 是带外事件，总是接受。
          const seq = Number(parsed.seq)
          if (Number.isFinite(seq) && seq > 0) {
            if (seq <= conn.lastSeq) return
            conn.lastSeq = seq
          }
          const prev = conn.turns
          const { turns: newTurns, terminal } = applyEvent(prev, parsed as TranscriptEvent)
          conn.turns = newTurns
          conn.turnRevision++
          optionsRef.current.onTurnsUpdate?.(sid, [...newTurns])
          if (terminal) {
            optionsRef.current.onTerminal?.(sid)
          }
        } catch {
          // 忽略无法解析的消息。
        }
      }
    },
    [fetchHistory]
  )

  useEffect(() => {
    connectSessionRef.current = connectSession
  }, [connectSession])

  // 只在 sessionIds 内容变化时同步连接。这里不能有 cleanup，否则每次依赖变化都会
  // 断掉全部连接；卸载清理放在下方单独的空依赖 effect 中。
  useEffect(() => {
    mountedRef.current = true
    const prev = prevSessionIdsRef.current
    prevSessionIdsRef.current = sessionIds

    const connections = connectionsRef.current
    const desired = new Set(sessionIds)
    const previous = new Set(prev)

    if (desired.size === previous.size) {
      let same = true
      for (const sid of desired) {
        if (!previous.has(sid)) {
          same = false
          break
        }
      }
      if (same) return
    }

    for (const [sid, conn] of connections) {
      if (!desired.has(sid)) {
        teardownConnection(conn)
        connections.delete(sid)
      }
    }

    for (const sid of desired) {
      if (!connections.has(sid)) {
        const conn = createConnectionState()
        connections.set(sid, conn)
        connectSession(sid, conn)
      }
    }
  }, [sessionIds, connectSession])

  useEffect(() => {
    const connections = connectionsRef.current
    return () => {
      mountedRef.current = false
      for (const conn of connections.values()) {
        teardownConnection(conn)
      }
      connections.clear()
    }
  }, [])

  // ── Public API ────────────────────────────────────────────────────────

  // 连接不存在时按需创建，避免发送路径因竞态抛 "Session not found"。
  const ensureConnection = useCallback(
    (sid: string) => {
      let conn = connectionsRef.current.get(sid)
      if (!conn) {
        conn = createConnectionState()
        connectionsRef.current.set(sid, conn)
        connectSession(sid, conn)
      }
      return conn
    },
    [connectSession]
  )

  const waitForReady = useCallback(async (sid: string): Promise<void> => {
    let conn = connectionsRef.current.get(sid)
    if (!conn) {
      for (let i = 0; i < 50; i++) {
        await new Promise((r) => setTimeout(r, 50))
        conn = connectionsRef.current.get(sid)
        if (conn) break
      }
      if (!conn) {
        throw new Error(`Session ${sid} not found`)
      }
    }
    if (conn.readyState === ReadyState.OPEN) return
    return new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => {
        if (conn.readyResolve === resolve) conn.readyResolve = null
        reject(new Error(`Session ${sid} 连接超时`))
      }, 10000)
      conn.readyResolve = () => {
        clearTimeout(timer)
        resolve()
      }
    })
  }, [])

  const sendPrompt = useCallback(
    async (
      sid: string,
      text: string,
      images?: PromptImage[],
      files?: PromptFile[]
    ): Promise<void> => {
      ensureConnection(sid)
      await waitForReady(sid)
      const conn = connectionsRef.current.get(sid)
      // socket 在 ready 之后又被关掉时不能静默返回：调用方会以为消息发出去了，
      // 输入框已清空、聊天记录里也插了一条「已发送」，而服务端什么都没收到。
      if (!conn?.ws || conn.ws.readyState !== WebSocket.OPEN) {
        throw new Error("连接已断开")
      }
      const ws = conn.ws
      // 先乐观追加用户回合再发送，避免首个助手事件把回复排到问题前面；
      // 发送失败时回滚并让调用方恢复输入框。
      await sendWithOptimisticUserTurn(
        () => {
          conn.turns = appendUserTurn(conn.turns, text, images ?? [], files ?? [])
          conn.turnRevision++
          optionsRef.current.onTurnsUpdate?.(sid, [...conn.turns])
          return conn.turns[conn.turns.length - 1]?.id ?? null
        },
        (turnId) => {
          conn.turns = conn.turns.filter((turn) => turn.id !== turnId)
          conn.turnRevision++
          optionsRef.current.onTurnsUpdate?.(sid, [...conn.turns])
        },
        () => {
          ws.send(
            JSON.stringify({ type: "prompt", text, images: images ?? [], files: files ?? [] })
          )
        }
      )
    },
    [ensureConnection, waitForReady]
  )

  const interrupt = useCallback(
    async (sid: string): Promise<void> => {
      ensureConnection(sid)
      await waitForReady(sid)
      const conn = connectionsRef.current.get(sid)
      if (conn?.ws && conn.ws.readyState === WebSocket.OPEN) {
        conn.ws.send(JSON.stringify({ type: "interrupt" }))
      }
    },
    [ensureConnection, waitForReady]
  )

  const respondToPermission = useCallback(
    async (sid: string, id: string, approved: boolean): Promise<void> => {
      ensureConnection(sid)
      await waitForReady(sid)
      const conn = connectionsRef.current.get(sid)
      if (conn?.ws && conn.ws.readyState === WebSocket.OPEN) {
        conn.ws.send(JSON.stringify({ type: "permission_response", id, approved }))
      }
    },
    [ensureConnection, waitForReady]
  )

  const getTurns = useCallback((sid: string): TranscriptTurn[] => {
    return connectionsRef.current.get(sid)?.turns ?? []
  }, [])

  const isReady = useCallback((sid: string): boolean => {
    return connectionsRef.current.get(sid)?.readyState === ReadyState.OPEN
  }, [])

  /** 主动从 REST 加载会话历史（切换到已连接会话时使用）。 */
  const loadHistory = useCallback(
    async (sid: string, isStreaming = false): Promise<void> => {
      const conn = connectionsRef.current.get(sid)
      if (!conn) return
      await fetchHistory(sid, conn, isStreaming)
    },
    [fetchHistory]
  )

  return useMemo(
    () => ({
      sendPrompt,
      interrupt,
      respondToPermission,
      getTurns,
      isReady,
      loadHistory,
    }),
    [sendPrompt, interrupt, respondToPermission, getTurns, isReady, loadHistory]
  )
}
