import { useCallback, useEffect, useState, startTransition } from "react"
import { fetchJson } from "@/stores/data"

export interface ChatSession {
  id: string
  name: string
  created: string
  modified: string
  message_count: number
  status: string
  path: string
  cwd: string
  first_message: string | null
  parent_session_path: string | null
}

/**
 * 会话列表。
 */
export function useThreads() {
  const [sessions, setSessions] = useState<ChatSession[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)

  const reload = useCallback(async () => {
    try {
      const data = await fetchJson<ChatSession[]>("/api/ai/sessions")
      setSessions(data || [])
      setError(null)
    } catch (e) {
      // 失败时保留现有列表：接口抖一下不能把侧栏清空成「还没有会话」。
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    startTransition(() => reload())
  }, [reload])

  const deleteSession = useCallback(async (id: string) => {
    await fetchJson(`/api/ai/sessions/${id}`, { method: "DELETE" })
    setSessions((prev) => prev.filter((s) => s.id !== id))
  }, [])

  return { sessions, loading, error, reload, deleteSession }
}

export async function fetchCommands() {
  try {
    return await fetchJson<{ name: string; description: string; command_type: string }[]>(
      "/api/ai/commands"
    )
  } catch {
    return []
  }
}
