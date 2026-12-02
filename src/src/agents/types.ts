// ── Transcript rendering data model (docs/agentTransport.md §5) ────────────
//
// The frontend renders a conversation as a list of *turns*, each turn a list
// of *blocks*. This model is shared 1:1 between the WebSocket (Web) and Tauri
// IPC (desktop) transports; only the transport layer differs.

/** A single renderable unit inside a turn. */
export type TranscriptBlock =
  | { type: "text"; id: string; content: string; streaming: boolean }
  /**
   * 图片来源三选一：
   * - `url`：乐观渲染的本地 blob，或 Web 端 `/api/images/<hash>`；
   * - `path`：桌面端磁盘缓存路径（走 Tauri asset 协议）；
   * - `data`：后端落盘失败时的 base64 兜底。
   */
  | {
      type: "image"
      id: string
      data?: string
      mimeType: string
      url?: string
      path?: string
    }
  | { type: "file"; id: string; name: string; size: number }
  | { type: "thinking"; id: string; content: string; streaming: boolean }
  | {
      type: "tool_call"
      id: string
      name: string
      /** Raw tool input — string for completed calls, accumulated deltas while streaming. */
      input: string
      status: "streaming" | "running" | "done" | "error"
      /** Tool result text once available. */
      result?: string
      /** Partial result streamed during execution. */
      partialResult?: string
      /** Preview info for truncated tool results (§15). */
      output?: { preview: string; truncated: boolean; fullLength: number }
    }
  | {
      type: "system_notice"
      id: string
      kind: "compaction" | "retry" | "turn" | "notice"
      detail: string
      isError?: boolean
      /** Transient lifecycle status for compaction/retry indicators. */
      status?: "active" | "done" | "error"
      attempt?: number
      maxAttempts?: number
      delayMs?: number
    }
  | {
      type: "permission_request"
      id: string
      toolName: string
      toolInput: unknown
      resolved: boolean
    }

export interface TranscriptTurn {
  id: string
  role: "user" | "assistant"
  /** `in_progress` while the agent is producing this turn, `complete` once settled. */
  status: "in_progress" | "complete"
  blocks: TranscriptBlock[]
  /** Set when the assistant turn ended in an error. */
  isError?: boolean
}

// ── Wire event envelope (matches backend `TranscriptEvent` serde tags) ──────
//
// Backend serializes all events as `TranscriptEvent::Session(SessionEventPayload)`:
//   { "kind": "session", "type": "...", ... }
// The `type` field discriminates all variants: AgentStart, MessageUpdate,
// ToolExecutionStart, TurnStart, AgentSettled, CompactionStart, etc.
// `assistant_message_event` is a nested `#[serde(tag = "type")]` enum with
// snake_case variants: text_delta / text_end / thinking_delta / thinking_end /
// toolcall_delta / toolcall_end / done / error.

export interface AssistantMessageEvent {
  type: string
  delta?: string
  content?: string
  toolCall?: { id: string; name: string; arguments: unknown }
  error?: { errorMessage?: string | null }
  message?: { errorMessage?: string | null }
}

/** Unified session event payload — matches `SessionEventPayload` (snake_case).
 *
 * All events from the backend use `kind: "session"` with a `type` field that
 * discriminates the variant: AgentStart, MessageUpdate, ToolExecutionStart,
 * TurnStart, AgentSettled, CompactionStart, etc. */
export interface SessionEvent {
  kind: "session"
  type: string
  /** Assistant message event (nested serde enum) — present for MessageUpdate. */
  assistant_message_event?: AssistantMessageEvent
  /** Tool execution fields — present for ToolExecutionStart/Update/End. */
  tool_call_id?: string
  tool_name?: string
  args?: unknown
  /** Streamed partial result — may arrive as a JSON value (object/array). */
  partial_result?: unknown
  /** Final tool result — may arrive as a JSON value (object/array). */
  result?: unknown
  is_error?: boolean
  /** Tool results from turn_end. */
  tool_results?: ToolResultPayload[]
  /** Retry / lifecycle fields. */
  will_retry?: boolean
  reason?: string
  aborted?: boolean
  error_message?: string | null
  attempt?: number
  max_attempts?: number
  delay_ms?: number
  success?: boolean
  final_error?: string | null
  /** Notice fields. */
  text?: string
  /** Permission request fields (§11). */
  id?: string
  tool_input?: unknown
}

export type TranscriptEvent = SessionEvent | { kind: string; [k: string]: unknown }

/** A single image attachment sent with a prompt.
 *
 * `path` 是磁盘上的绝对路径：后端读它、交给 pi-rs 的图片管线归一化成
 * `ContentBlock::Image`。`data` 只在没有路径时使用（Web 端拿不到服务器路径，
 * 所以统一走 `POST /api/attachments` 换路径）。
 *
 * `previewUrl` 是本地的 blob URL，只用于乐观渲染，不上线。 */
export interface PromptImage {
  path?: string
  data?: string
  mimeType?: string
  previewUrl?: string
}

/** A non-image file attachment sent with a prompt.
 *
 * `path` 同上：prompt 里只放路径，由 pi-rs 的 `read` 工具按需分页读取（小文本
 * 由后端内联，省一次往返）。`name` / `size` / `mimeType` 只用于展示。 */
export interface PromptFile {
  path?: string
  data?: string
  name: string
  mimeType?: string
  size?: number
}

/** Client → server transport (matches backend `ClientCommand`). */
export type ClientCommand =
  | { type: "prompt"; text: string; images?: PromptImage[]; files?: PromptFile[] }
  | { type: "interrupt" }
  | { type: "ping" }
  | { type: "permission_response"; id: string; approved: boolean }

// ── History message shape (GET /api/ai/sessions/:id/messages) ─────────────

/** Tool result preview payload with truncation info (§15). */
export interface ToolResultPayload {
  preview: string
  truncated: boolean
  fullLength: number
}

/** Structured content block returned in history messages (finding #10). */
export type HistoryBlock =
  | { type: "thinking"; text: string }
  | {
      type: "tool_use"
      id: string
      name: string
      input: unknown
      /** Tool result text, joined from the persisted `toolResult` message. */
      result?: string
      /** Whether the tool result reported an error. */
      is_error?: boolean
    }
  | { type: "text"; text: string }
  | {
      type: "image"
      /** 内联 base64；后端落盘成功后不再下发。 */
      data?: string
      /** Media type, e.g. `image/png`. */
      mimeType: string
      /** 图片缓存里的绝对路径（桌面端 asset 协议用）。 */
      path?: string
      /** Web 端相对地址 `/api/images/<name>`。 */
      url?: string
    }
  | {
      type: "file"
      /** Attachment name; the extracted text stays in the prompt, not the UI. */
      name: string
      size: number
    }

export interface HistoryMessage {
  role: string
  content: string
  created_at?: string
  /** Structured blocks for assistant turns (thinking / tool_use / text). */
  blocks?: HistoryBlock[]
}
