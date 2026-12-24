import {
  lazy,
  memo,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react"
import { Square, ArrowDown, ArrowUp, FileText, Loader2, Paperclip, X } from "lucide-react"
import SystemNoticeBlock from "@/components/chat/SystemNoticeBlock"
import AgentStatusBar from "@/components/chat/AgentStatusBar"
import { TurnActions } from "@/components/chat/TurnActions"
import { type ActivityItem } from "@/components/chat/ActivityTimeline"
import ActivityGroup from "@/components/chat/ActivityGroup"
import { summarizeTool } from "@/lib/tool-summary"
import type { AgentPhase } from "@/components/chat/AgentStatusBar"
import { Button } from "@/components/ui/button"
import { Textarea } from "@/components/ui/textarea"
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "@/components/ui/dialog"
import { Command, CommandGroup, CommandItem, CommandList } from "@/components/ui/command"
import { defaultFilter } from "cmdk"

import { fetchCommands } from "@/hooks/useChatThreads"
import { Skeleton } from "@/components/ui/skeleton"
import { useMultiAgentWebSocket } from "@/agents/useMultiAgentWebSocket"
import type { PromptFile, PromptImage, TranscriptBlock, TranscriptTurn } from "@/agents/types"
import {
  formatFileSize,
  isImageAttachment,
  mergeComposerAttachments,
  readComposerAttachments,
  revokeAttachmentPreviews,
  uploadComposerAttachments,
  type ComposerAttachment,
} from "@/lib/composer-attachments"
import { uploadAttachments } from "@/lib/attachments-api"
import { keepValidSelection } from "@/lib/selection"
import { imageSrc } from "@/lib/image-src"

const TextBlock = lazy(() => import("@/components/chat/TextBlock"))

interface SlashCommand {
  name: string
  description: string
  command_type: string
}

interface AiCopilotProps {
  activeThreadId: string | null
  onActiveThreadChange: (id: string | null) => void
  onReload?: () => void
}

interface ImagePreview {
  src: string
  alt: string
  name: string
}

/** 一条消息最多带的附件数（图片与文件共用；不设本地字节上限，交给后端处理）。 */
const MAX_ATTACHMENTS = 10
/** 输入框自动增高上限，与 textarea 的 max-h-[200px] 保持一致。 */
const TEXTAREA_MAX_HEIGHT = 200

const SUGGESTIONS = ["复盘今日大盘", "资金流向了哪里", "整理首板晋级梯队", "看看我的自选"]

function AiCopilot({ activeThreadId, onActiveThreadChange, onReload }: AiCopilotProps) {
  const [input, setInput] = useState("")
  const [attachments, setAttachments] = useState<ComposerAttachment[]>([])
  // 读取回调合并到最新附件列表，避免基于旧快照覆盖。
  const attachmentsRef = useRef<ComposerAttachment[]>([])
  const pendingAttachmentReadsRef = useRef(0)
  // 用 ref 锁防止连点重复发送。
  const sendingRef = useRef(false)
  const [isReadingAttachments, setIsReadingAttachments] = useState(false)
  /** 上传进度（0..1）；null 表示未上传。 */
  const [uploadProgress, setUploadProgress] = useState<number | null>(null)
  /** 取消当前上传。 */
  const uploadAbortRef = useRef<AbortController | null>(null)
  const [previewImage, setPreviewImage] = useState<ImagePreview | null>(null)
  // 输入区的可见错误（发送失败 / 附件被拒）。
  const [composerError, setComposerError] = useState<string | null>(null)
  const [draggingFiles, setDraggingFiles] = useState(false)
  // 输入卡片实测高度，用于消息列表底部留白。
  const [composerHeight, setComposerHeight] = useState(0)
  const composerObserverRef = useRef<ResizeObserver | null>(null)
  const setComposerCard = useCallback((node: HTMLDivElement | null) => {
    composerObserverRef.current?.disconnect()
    composerObserverRef.current = null
    if (!node) {
      setComposerHeight(0)
      return
    }
    const observer = new ResizeObserver(([entry]) => setComposerHeight(entry.contentRect.height))
    observer.observe(node)
    composerObserverRef.current = observer
  }, [])
  const fileInputRef = useRef<HTMLInputElement | null>(null)
  const replaceAttachments = useCallback((next: ComposerAttachment[]) => {
    attachmentsRef.current = next
    setAttachments(next)
  }, [])
  // 卸载时回收预览 blob URL。
  useEffect(
    () => () => {
      revokeAttachmentPreviews(attachmentsRef.current)
      attachmentsRef.current = []
    },
    []
  )
  const [commands, setCommands] = useState<SlashCommand[]>([])
  const [showSlash, setShowSlash] = useState(false)
  const [threadTurns, setThreadTurns] = useState<Map<string, TranscriptTurn[]>>(new Map())
  const [streamingThreads, setStreamingThreads] = useState<Set<string>>(() => new Set())
  const streamingThreadsRef = useRef<Set<string>>(streamingThreads)

  const setSessionStreaming = useCallback((sessionId: string, isStreaming: boolean) => {
    const current = streamingThreadsRef.current
    if (current.has(sessionId) === isStreaming) return
    const next = new Set(current)
    if (isStreaming) next.add(sessionId)
    else next.delete(sessionId)
    streamingThreadsRef.current = next
    setStreamingThreads(next)
  }, [])

  const threadTurnsRef = useRef<Map<string, TranscriptTurn[]>>(threadTurns)
  useEffect(() => {
    threadTurnsRef.current = threadTurns
  }, [threadTurns])

  // 错误原因由 notice 卡承载，状态条只显示 error 状态。
  const agentPhase = useMemo<AgentPhase>(() => {
    const turns = activeThreadId ? threadTurns.get(activeThreadId) : undefined
    if (!turns || turns.length === 0) return "idle"
    const lastTurn = turns[turns.length - 1]
    if (lastTurn.isError) return "error"
    if (lastTurn.status === "in_progress") {
      // 用户已点停止：终止事件可能仍在路上，状态条先不再显示运行中。
      if (!activeThreadId || !streamingThreads.has(activeThreadId)) return "settled"
      const hasRunningTool = lastTurn.blocks.some(
        (b) => b.type === "tool_call" && (b.status === "running" || b.status === "streaming")
      )
      return hasRunningTool ? "processing" : "starting"
    }
    return "settled"
  }, [threadTurns, activeThreadId, streamingThreads])

  const msgContainerRef = useRef<HTMLDivElement>(null)
  const textareaRef = useRef<HTMLTextAreaElement | null>(null)
  const slashMenuRef = useRef<HTMLDivElement | null>(null)
  const composerRef = useRef<HTMLDivElement | null>(null)
  // 代码插入斜杠命令后把光标移到末尾。
  const caretToEndRef = useRef(false)

  const SCROLL_THRESHOLD = 60

  /** 仅在用户接近底部时滚动到底部。 */
  const scrollDown = useCallback(() => {
    requestAnimationFrame(() => {
      const el = msgContainerRef.current
      if (!el) return
      const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < SCROLL_THRESHOLD
      if (atBottom) {
        el.scrollTop = el.scrollHeight
      }
    })
  }, [])

  // 流式更新按帧合并：reducer 逐事件执行，通知 React 合并到每帧一次。
  const flushRafRef = useRef<number | null>(null)
  const flushTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const flushScrollRef = useRef(false)
  const flushTurnsRef = useRef<() => void>(() => {})

  const cancelScheduledFlush = useCallback(() => {
    if (flushRafRef.current !== null) {
      cancelAnimationFrame(flushRafRef.current)
      flushRafRef.current = null
    }
    if (flushTimerRef.current !== null) {
      clearTimeout(flushTimerRef.current)
      flushTimerRef.current = null
    }
  }, [])

  /** 只保留最近打开的几个会话的转写，淘汰非当前且未流式的条目。 */
  const MAX_CACHED_TRANSCRIPTS = 6

  const commitThreadTurns = useCallback(() => {
    const turns = threadTurnsRef.current
    if (turns.size > MAX_CACHED_TRANSCRIPTS) {
      const keep = new Set<string>(streamingThreadsRef.current)
      if (activeThreadId) keep.add(activeThreadId)
      for (const id of [...turns.keys()]) {
        if (turns.size <= MAX_CACHED_TRANSCRIPTS) break
        if (!keep.has(id)) turns.delete(id)
      }
    }
    setThreadTurns(new Map(turns))
  }, [activeThreadId])

  const flushTurns = useCallback(() => {
    cancelScheduledFlush()
    commitThreadTurns()
    if (flushScrollRef.current) {
      flushScrollRef.current = false
      scrollDown()
    }
  }, [cancelScheduledFlush, commitThreadTurns, scrollDown])
  useEffect(() => {
    flushTurnsRef.current = flushTurns
  }, [flushTurns])

  const scheduleTurnsFlush = useCallback((scroll: boolean) => {
    if (scroll) flushScrollRef.current = true
    if (flushRafRef.current !== null || flushTimerRef.current !== null) return
    flushRafRef.current = requestAnimationFrame(() => flushTurnsRef.current())
    // 窗口隐藏/最小化时 rAF 会被挂起：定时器兜底，后台会话状态不会停更。
    flushTimerRef.current = setTimeout(() => flushTurnsRef.current(), 120)
  }, [])

  useEffect(() => cancelScheduledFlush, [cancelScheduledFlush])

  /** 加载历史后无条件滚动到底部。 */
  const scrollToBottomForced = useCallback(() => {
    requestAnimationFrame(() => {
      // 等 React 完成新转写渲染后再滚动。
      requestAnimationFrame(() => {
        const el = msgContainerRef.current
        if (el) el.scrollTop = el.scrollHeight
      })
    })
  }, [])

  useEffect(() => {
    fetchCommands()
      .then(setCommands)
      .catch((error) => console.warn("[chat] 加载 slash commands 失败", error))
  }, [])

  // 只为当前会话和仍在后台流式的会话建立 WebSocket，其余按需加载历史。
  const allSessionIds = [
    ...new Set([...(activeThreadId ? [activeThreadId] : []), ...streamingThreads]),
  ]

  const wsAgent = useMultiAgentWebSocket(allSessionIds, {
    onTurnsUpdate: useCallback(
      (sessionId: string, turns: TranscriptTurn[]) => {
        threadTurnsRef.current.set(sessionId, turns)
        scheduleTurnsFlush(sessionId === activeThreadId)
      },
      [activeThreadId, scheduleTurnsFlush]
    ),
    onTerminal: useCallback(
      (sessionId: string) => {
        setSessionStreaming(sessionId, false)
        onReload?.()
      },
      [onReload, setSessionStreaming]
    ),
  })

  // 已加载过历史的会话；用于区分历史加载中与真正的空会话。
  const [loadedHistory, setLoadedHistory] = useState<Set<string>>(() => new Set())

  // 切换会话时主动拉取历史（已连接会话的 onopen 不会再次触发）。
  useEffect(() => {
    if (!activeThreadId) return
    const threadId = activeThreadId
    const markLoaded = () =>
      setLoadedHistory((prev) => (prev.has(threadId) ? prev : new Set(prev).add(threadId)))

    wsAgent
      .loadHistory(threadId, streamingThreadsRef.current.has(threadId))
      .then(scrollToBottomForced)
      .finally(markLoaded)
  }, [activeThreadId, wsAgent, scrollToBottomForced])

  // 切换会话时让消息列表淡入，避免历史异步到达时闪跳。
  useEffect(() => {
    const el = msgContainerRef.current
    if (!el || !activeThreadId) return
    el.style.transition = "none"
    el.style.opacity = "0"
    const raf = requestAnimationFrame(() => {
      el.style.transition = "opacity 160ms cubic-bezier(.32,.72,0,1)"
      el.style.opacity = "1"
    })
    return () => cancelAnimationFrame(raf)
  }, [activeThreadId])

  // 保持权限回调引用稳定，避免 TurnRenderer 的 memo 失效。
  const respondToPermissionActive = useCallback(
    (id: string, approved: boolean): Promise<void> => {
      if (!activeThreadId) return Promise.resolve()
      return wsAgent.respondToPermission(activeThreadId, id, approved)
    },
    [activeThreadId, wsAgent]
  )

  const send = useCallback(
    async (override?: string) => {
      if (pendingAttachmentReadsRef.current > 0) {
        setComposerError("附件还在读取，请稍候再发送")
        return
      }
      const text = (override ?? input).trim()
      const attachments = attachmentsRef.current
      if (!text && attachments.length === 0) return
      if (sendingRef.current) return
      sendingRef.current = true

      // 先确定会话 id（附件落盘目录依赖它）；新会话先生成客户端 id。
      let sessionId = activeThreadId
      if (!sessionId) {
        sessionId = `sess_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`
        onActiveThreadChange(sessionId)
        // 让 React 先完成重渲染并建立 WebSocket 连接。
        await new Promise((resolve) => setTimeout(resolve, 0))
      }

      // 图片与文件分开上传：图片走 image blocks，文件由后端提取文本。
      let images: PromptImage[] = []
      let files: PromptFile[] = []
      if (attachments.length > 0) {
        setIsReadingAttachments(true)
        setUploadProgress(0)
        const controller = new AbortController()
        uploadAbortRef.current = controller
        try {
          const uploaded = await uploadComposerAttachments(
            attachments,
            sessionId,
            uploadAttachments,
            {
              signal: controller.signal,
              onProgress: (loaded, total) =>
                setUploadProgress(total > 0 ? Math.min(1, loaded / total) : 0),
            }
          )
          if (uploaded.rejected.length > 0) {
            throw new Error(uploaded.rejected.join("；"))
          }
          images = uploaded.images
          files = uploaded.files
        } catch (e) {
          const cancelled = e instanceof Error && e.name === "UploadCancelled"
          setIsReadingAttachments(false)
          setUploadProgress(null)
          uploadAbortRef.current = null
          sendingRef.current = false
          // 取消上传不显示为错误。
          if (cancelled) setComposerError("已取消上传，附件仍在输入框里")
          else {
            const reason = e instanceof Error && e.message ? e.message : "上传失败"
            setComposerError(`附件上传失败：${reason}`)
          }
          return
        }
        setIsReadingAttachments(false)
        setUploadProgress(null)
        uploadAbortRef.current = null
      }
      // 发送前清空输入，失败时再恢复。
      setInput("")
      replaceAttachments([])
      revokeAttachmentPreviews(attachments)
      setShowSlash(false)
      setComposerError(null)

      // 记录发送前是否已有回合在跑，失败时恢复。
      const wasStreaming = streamingThreadsRef.current.has(sessionId)
      setSessionStreaming(sessionId, true)

      // 发送失败时恢复输入内容并说明原因。
      try {
        // 用已确定的 sessionId 直接发送；传输层会先乐观追加用户回合。
        await wsAgent.sendPrompt(sessionId, text, images, files)
      } catch (e) {
        console.error("发送失败:", e)
        // 只补回发送期间未新增的内容，不覆盖用户正在编辑的输入。
        setInput((current) => (current.length === 0 ? text : current))
        // 只补回丢失的附件到剩余容量。
        const restored = mergeComposerAttachments(
          attachmentsRef.current,
          attachments,
          MAX_ATTACHMENTS
        )
        // 重建被退回图片的预览 URL。
        const sentIds = new Set(attachments.map((attachment) => attachment.id))
        replaceAttachments(
          restored.attachments.map((attachment) =>
            sentIds.has(attachment.id) && attachment.kind === "image" && attachment.file
              ? { ...attachment, previewUrl: URL.createObjectURL(attachment.file) }
              : attachment
          )
        )
        setSessionStreaming(sessionId, wasStreaming)
        const reason = e instanceof Error && e.message ? e.message : "连接已断开"
        const restoreWarning = restored.rejected.join("；")
        setComposerError(
          `发送失败：${reason}。内容已保留，可重试。${restoreWarning ? `；${restoreWarning}` : ""}`
        )
        textareaRef.current?.focus()
      } finally {
        sendingRef.current = false
      }

      // 发送后把焦点还给输入框。
      textareaRef.current?.focus()
    },
    [input, activeThreadId, onActiveThreadChange, setSessionStreaming, wsAgent, replaceAttachments]
  )

  // ── Attachment handlers ─────────────────────────────────────────────
  /** 附件唯一入口（选择、粘贴、拖拽），被拒文件返回可见原因。 */
  const addAttachments = useCallback(
    async (files: File[]) => {
      if (files.length === 0) return
      pendingAttachmentReadsRef.current += 1
      setIsReadingAttachments(true)
      try {
        const result = readComposerAttachments(files, {
          currentCount: attachmentsRef.current.length,
          maxAttachments: MAX_ATTACHMENTS,
          createId: () => crypto.randomUUID(),
        })
        const merged = mergeComposerAttachments(
          attachmentsRef.current,
          result.attachments,
          MAX_ATTACHMENTS
        )
        if (merged.added > 0) {
          replaceAttachments(merged.attachments)
          setShowSlash(false)
          textareaRef.current?.focus()
        }
        const rejected = [...new Set([...result.rejected, ...merged.rejected])]
        setComposerError(rejected.length > 0 ? rejected.join("；") : null)
      } finally {
        pendingAttachmentReadsRef.current = Math.max(0, pendingAttachmentReadsRef.current - 1)
        if (pendingAttachmentReadsRef.current === 0) setIsReadingAttachments(false)
      }
    },
    [replaceAttachments]
  )

  const handleAttachFiles = useCallback(
    async (e: React.ChangeEvent<HTMLInputElement>) => {
      const files = Array.from(e.target.files ?? [])
      e.target.value = ""
      await addAttachments(files)
    },
    [addAttachments]
  )

  /** 粘贴截图或文件。剪贴板同时带文字时保留默认粘贴。 */
  const onComposerPaste = useCallback(
    (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
      const clipboardFiles = Array.from(e.clipboardData.items)
        .filter((item) => item.kind === "file")
        .map((item) => item.getAsFile())
        .filter((file): file is File => file !== null)
      const files = clipboardFiles.length > 0 ? clipboardFiles : Array.from(e.clipboardData.files)
      if (files.length === 0) return
      if (!e.clipboardData.getData("text/plain")) e.preventDefault()
      void addAttachments(files)
    },
    [addAttachments]
  )

  // 拖拽文件进输入卡片。`types` 里没有 Files 的拖拽（选中文字等）不拦截。
  const onComposerDragOver = useCallback((e: React.DragEvent) => {
    if (!e.dataTransfer.types.includes("Files")) return
    e.preventDefault()
    e.dataTransfer.dropEffect = "copy"
    setDraggingFiles(true)
  }, [])

  const onComposerDragLeave = useCallback((e: React.DragEvent) => {
    // 鼠标在卡片内部子元素之间移动也会触发 dragleave，用 relatedTarget 过滤。
    if (e.currentTarget.contains(e.relatedTarget as Node | null)) return
    setDraggingFiles(false)
  }, [])

  const onComposerDrop = useCallback(
    (e: React.DragEvent) => {
      setDraggingFiles(false)
      if (!e.dataTransfer.types.includes("Files")) return
      e.preventDefault()
      void addAttachments(Array.from(e.dataTransfer.files))
    },
    [addAttachments]
  )

  const removeAttachment = useCallback(
    (id: string) => {
      replaceAttachments(attachmentsRef.current.filter((attachment) => attachment.id !== id))
    },
    [replaceAttachments]
  )

  // ── Stop / interrupt ──────────────────────────────────────────────────
  const stop = useCallback(async () => {
    if (!activeThreadId) return
    const sessionId = activeThreadId
    // 先给本地反馈，后端的终止事件到达后再更新转写。
    setSessionStreaming(sessionId, false)
    await wsAgent.interrupt(sessionId)
  }, [wsAgent, activeThreadId, setSessionStreaming])

  // ── Slash commands ────────────────────────────────────────────────────
  // 父层负责过滤：菜单展示与 Enter 行为共用同一份结果。
  const slashFilter = input.startsWith("/") ? input.slice(1) : ""
  const slashMatches = showSlash
    ? commands.filter((cmd) => defaultFilter(cmd.name, slashFilter) > 0)
    : []

  // ── Input handlers ────────────────────────────────────────────────────
  const onInputChange = useCallback((e: React.ChangeEvent<HTMLTextAreaElement>) => {
    const value = e.target.value
    setInput(value)
    setComposerError(null)

    // 输入包含空白后退出命令菜单。
    setShowSlash(value.startsWith("/") && !/\s/.test(value))
  }, [])

  const onInputKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
      // 输入法组合中的 Enter 用于选词，不发送。
      if (e.nativeEvent.isComposing || e.keyCode === 229) return

      if (showSlash) {
        if (e.key === "Escape") {
          e.preventDefault()
          setShowSlash(false)
          return
        }
        // 没有匹配命令时不接管 Enter，让内容可以正常发送。
        if (slashMatches.length > 0 && SLASH_MENU_KEYS.has(e.key)) {
          e.preventDefault()
          slashMenuRef.current?.dispatchEvent(
            new KeyboardEvent("keydown", { key: e.key, bubbles: true })
          )
          return
        }
      }
      if (e.key === "Enter" && !e.shiftKey) {
        e.preventDefault()
        send()
      }
    },
    [send, showSlash, slashMatches.length]
  )

  // 输入框随内容增高；超过上限后内部滚动。
  useLayoutEffect(() => {
    const el = textareaRef.current
    if (!el) return
    el.style.height = "auto"
    el.style.height = `${Math.min(el.scrollHeight, TEXTAREA_MAX_HEIGHT)}px`
  }, [input])

  // 插入命令后把光标移到末尾。
  useEffect(() => {
    if (!caretToEndRef.current) return
    caretToEndRef.current = false
    const el = textareaRef.current
    if (!el) return
    el.focus()
    el.setSelectionRange(el.value.length, el.value.length)
  }, [input])

  // 阻止浏览器在拖拽文件到输入卡片外时直接打开文件。
  useEffect(() => {
    const preventFileNavigation = (e: DragEvent) => {
      if (e.dataTransfer?.types.includes("Files")) e.preventDefault()
    }
    document.addEventListener("dragover", preventFileNavigation)
    document.addEventListener("drop", preventFileNavigation)
    return () => {
      document.removeEventListener("dragover", preventFileNavigation)
      document.removeEventListener("drop", preventFileNavigation)
    }
  }, [])

  // 点击输入区外部时收起斜杠菜单。
  useEffect(() => {
    if (!showSlash) return
    const onPointerDown = (e: MouseEvent) => {
      if (!composerRef.current?.contains(e.target as Node)) setShowSlash(false)
    }
    document.addEventListener("mousedown", onPointerDown)
    return () => document.removeEventListener("mousedown", onPointerDown)
  }, [showSlash])

  // ── Derived state ─────────────────────────────────────────────────────
  const currentTurns = useMemo(
    () => (activeThreadId ? (threadTurns.get(activeThreadId) ?? []) : []),
    [activeThreadId, threadTurns]
  )
  // 把连续的 assistant turn 合成一个渲染单元（一轮提问只展示一枚活动胶囊）。
  const renderUnits = useMemo(() => mergeAssistantTurns(currentTurns), [currentTurns])
  const isStreamingActive = activeThreadId ? streamingThreads.has(activeThreadId) : false
  // 会话已选中、但历史还没回来：显示骨架而不是空态
  const historyPending =
    Boolean(activeThreadId) &&
    currentTurns.length === 0 &&
    !isStreamingActive &&
    !loadedHistory.has(activeThreadId as string)
  const isEmpty = currentTurns.length === 0 && !isStreamingActive && !historyPending
  const [showJumpBottom, setShowJumpBottom] = useState(false)

  // 切换会话后在新转写渲染完成时滚动到底部。
  const lastSessionRef = useRef<string | null>(null)
  const pendingScrollRef = useRef(false)
  useLayoutEffect(() => {
    if (lastSessionRef.current !== activeThreadId) {
      lastSessionRef.current = activeThreadId
      pendingScrollRef.current = true
    }
    if (!pendingScrollRef.current) return
    const el = msgContainerRef.current
    if (el) el.scrollTop = el.scrollHeight
    if (currentTurns.length > 0) {
      pendingScrollRef.current = false
    }
  }, [activeThreadId, currentTurns])

  const onContainerScroll = useCallback((e: React.UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < SCROLL_THRESHOLD
    setShowJumpBottom(!atBottom && el.scrollHeight > el.clientHeight)
  }, [])

  // 输入卡片（首屏居中与底部悬浮共用）。
  const hasPayload = input.trim().length > 0 || attachments.length > 0

  const renderInputField = () => (
    <div ref={composerRef} className="relative flex-1">
      {composerError && (
        <p role="status" className="text-danger text-caption mb-1.5 px-1">
          {composerError}
        </p>
      )}

      <div
        ref={setComposerCard}
        onDragOver={onComposerDragOver}
        onDragLeave={onComposerDragLeave}
        onDrop={onComposerDrop}
        className={`bg-surface border-hairline shadow-card focus-within:border-brand/50 focus-within:ring-brand/15 relative flex flex-col gap-2 rounded-lg border px-3 pt-3 pb-2 transition-colors focus-within:ring-2 ${
          draggingFiles ? "border-brand/60 ring-brand/20 ring-2" : ""
        }`}
      >
        {/* Attached image previews + file chips */}
        {attachments.length > 0 && (
          <div className="flex flex-wrap items-center gap-1.5 px-0.5">
            {attachments.map((attachment, i) => {
              if (isImageAttachment(attachment)) {
                const src = attachment.previewUrl
                return (
                  <div key={attachment.id} className="relative">
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      onClick={() =>
                        setPreviewImage({
                          src,
                          alt: `附件 ${i + 1}：${attachment.name}`,
                          name: attachment.name,
                        })
                      }
                      className="border-hairline h-16 w-16 cursor-zoom-in overflow-hidden rounded-md border p-0 hover:opacity-90"
                      aria-label={`预览附件 ${i + 1}：${attachment.name}`}
                      title={attachment.name}
                    >
                      <img src={src} alt="" className="h-full w-full object-cover" />
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-xs"
                      onClick={() => {
                        if (isImageAttachment(attachment)) {
                          revokeAttachmentPreviews([attachment])
                        }
                        removeAttachment(attachment.id)
                      }}
                      className="bg-scrim-strong text-brand-foreground hover:bg-scrim absolute -top-1.5 -right-1.5 size-5 rounded-full"
                      aria-label={`移除附件 ${i + 1}`}
                    >
                      <X />
                    </Button>
                  </div>
                )
              }

              return (
                <div
                  key={attachment.id}
                  className="border-hairline bg-canvas flex h-16 max-w-[14rem] min-w-0 items-center gap-2 rounded-md border px-2.5"
                  title={attachment.name}
                >
                  <FileText className="text-secondary size-4 shrink-0" />
                  <div className="min-w-0 flex-1">
                    <p className="text-caption text-primary truncate">{attachment.name}</p>
                    <p className="text-micro text-tertiary">{formatFileSize(attachment.size)}</p>
                  </div>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-xs"
                    onClick={() => {
                      if (isImageAttachment(attachment)) {
                        revokeAttachmentPreviews([attachment])
                      }
                      removeAttachment(attachment.id)
                    }}
                    className="text-tertiary hover:text-primary hover:bg-hover shrink-0 rounded-full"
                    aria-label={`移除附件 ${i + 1}`}
                  >
                    <X />
                  </Button>
                </div>
              )
            })}
          </div>
        )}

        <Textarea
          ref={textareaRef}
          className="text-body text-primary placeholder:text-tertiary max-h-[200px] min-h-[24px] w-full resize-none border-0 bg-transparent px-0.5 py-0 leading-[1.6] shadow-none dark:bg-transparent"
          placeholder="问点什么，比如「复盘今天的市场」"
          aria-label="输入消息"
          aria-expanded={showSlash}
          aria-controls={showSlash ? SLASH_MENU_ID : undefined}
          rows={1}
          value={input}
          onChange={onInputChange}
          onKeyDown={onInputKeyDown}
          onPaste={onComposerPaste}
        />

        <div className="flex items-center gap-1">
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            onClick={() => fileInputRef.current?.click()}
            className="text-secondary hover:text-brand hover:bg-hover rounded-md"
            aria-label="添加附件"
            title={`添加附件（最多 ${MAX_ATTACHMENTS} 个，大小不限；也可粘贴或拖入）`}
            disabled={isStreamingActive}
          >
            <Paperclip className="size-4" />
          </Button>
          {isReadingAttachments ? (
            <span className="text-tertiary text-micro flex items-center gap-1">
              <Loader2 className="size-3 animate-spin" />
              {uploadProgress === null
                ? "正在处理附件…"
                : `上传中 ${Math.round(uploadProgress * 100)}%`}
            </span>
          ) : isStreamingActive ? (
            <span className="text-tertiary text-micro">Enter 可引导当前回答</span>
          ) : null}
          <div className="flex-1" />
          {isStreamingActive ? (
            <Button
              size="icon"
              variant="secondary"
              className="rounded-full"
              onClick={() => void stop()}
              aria-label="停止生成"
              title="停止生成"
            >
              <Square className="size-3.5" fill="currentColor" />
            </Button>
          ) : isReadingAttachments ? (
            // 上传期间发送键变为取消。
            <Button
              size="icon"
              variant="secondary"
              onClick={() => uploadAbortRef.current?.abort()}
              className="rounded-full"
              aria-label="取消上传"
              title="取消上传"
            >
              <X className="size-4" />
            </Button>
          ) : (
            hasPayload && (
              <Button
                size="icon"
                onClick={() => void send()}
                className="rounded-full"
                aria-label="发送"
                title="发送（Enter）"
              >
                <ArrowUp className="size-4" />
              </Button>
            )
          )}
        </div>

        {draggingFiles && (
          <div className="bg-surface/95 border-brand/60 pointer-events-none absolute inset-0 z-20 flex items-center justify-center rounded-lg border-2">
            <span className="text-brand text-caption flex items-center gap-2 font-medium">
              <Paperclip className="size-4" />
              松开以添加附件
            </span>
          </div>
        )}
      </div>

      {showSlash && (
        <div id={SLASH_MENU_ID} className="absolute right-0 bottom-full left-0 z-20 mb-1">
          <SlashCommandMenu
            commands={slashMatches}
            ref={slashMenuRef}
            onSelect={(cmd) => {
              caretToEndRef.current = true
              setInput(`/${cmd.name} `)
              setShowSlash(false)
            }}
          />
        </div>
      )}

      {/* 隐藏的文件输入框，由附件按钮触发。 */}
      <input
        ref={fileInputRef}
        type="file"
        multiple
        className="hidden"
        onChange={handleAttachFiles}
      />
    </div>
  )

  // ── Render ────────────────────────────────────────────────────────────
  return (
    <div className="flex h-full flex-col">
      {historyPending ? (
        // 历史加载中显示骨架，避免先闪空态再跳成消息。
        <div className="flex min-h-0 flex-1 flex-col gap-6 px-6 py-8">
          <div className="mx-auto w-full max-w-[48rem] space-y-3">
            <Skeleton className="ml-auto h-9 w-1/3 rounded-lg" />
            <Skeleton className="h-24 w-full" />
            <Skeleton className="h-4 w-2/3" />
            <Skeleton className="h-4 w-1/2" />
          </div>
        </div>
      ) : isEmpty ? (
        <div className="flex min-h-0 flex-1 items-center justify-center px-6">
          <div className="w-full max-w-[44rem] pb-8">
            <div className="text-center">
              <img
                src="/app-icon.png"
                alt=""
                className="mx-auto mb-5 size-9 rounded-md opacity-90"
              />
              <h2 className="text-hero text-primary font-semibold tracking-[-0.01em]">
                今天想复盘什么？
              </h2>
              <p className="text-secondary text-body mt-2.5">
                说一句就行。行情、资金、涨停与自选，我会自己去找数据。
              </p>
            </div>

            <div className="mt-8">{renderInputField()}</div>

            <div className="mt-5 flex flex-wrap items-center justify-center gap-2">
              {SUGGESTIONS.map((s) => (
                <Button
                  key={s}
                  type="button"
                  variant="outline"
                  size="sm"
                  className="text-caption text-secondary hover:text-primary hover:border-secondary/30 h-7 rounded-full px-3 font-normal"
                  onClick={() => {
                    setInput(s)
                    textareaRef.current?.focus()
                  }}
                >
                  {s}
                </Button>
              ))}
            </div>
          </div>
        </div>
      ) : (
        <div className="relative flex min-h-0 flex-1 flex-col">
          <div
            ref={msgContainerRef}
            onScroll={onContainerScroll}
            className="flex flex-1 scrollbar-gutter-stable flex-col overflow-y-auto py-6"
          >
            <div
              className="mx-auto flex w-full max-w-[48rem] flex-col gap-6 px-6"
              style={{ paddingBottom: composerHeight + 80 }}
            >
              {renderUnits.map((unit, idx) => {
                const isLast = idx === renderUnits.length - 1
                const blocks = unit.blocks

                return (
                  <div key={unit.key}>
                    {unit.kind === "user" ? (
                      <div className="flex w-full justify-end">
                        <div className="bg-hover text-primary max-w-[85%] rounded-lg px-4 py-2.5">
                          {blocks.some((b) => b.type === "file") && (
                            <div className="mb-2 flex flex-wrap gap-2">
                              {blocks.map((b) => {
                                if (b.type !== "file") return null
                                return (
                                  <span
                                    key={b.id}
                                    className="bg-surface border-hairline text-secondary text-caption flex max-w-[14rem] items-center gap-1.5 rounded-md border px-2 py-1"
                                    title={b.name}
                                  >
                                    <FileText className="size-3.5 shrink-0" />
                                    <span className="truncate">{b.name}</span>
                                  </span>
                                )
                              })}
                            </div>
                          )}
                          {blocks.some((b) => b.type === "image") && (
                            <div className="mb-2 flex flex-wrap gap-2">
                              {blocks.map((b) => {
                                if (b.type !== "image") return null
                                const src = imageSrc(b)
                                return (
                                  <Button
                                    key={b.id}
                                    type="button"
                                    variant="ghost"
                                    size="icon"
                                    onClick={() =>
                                      setPreviewImage({
                                        src,
                                        alt: "历史消息图片",
                                        name: "历史图片",
                                      })
                                    }
                                    className="border-hairline h-24 w-24 cursor-zoom-in overflow-hidden rounded-lg border p-0 hover:opacity-90"
                                    aria-label="预览历史消息图片"
                                  >
                                    <img src={src} alt="" className="h-full w-full object-cover" />
                                  </Button>
                                )
                              })}
                            </div>
                          )}
                          <p className="text-body leading-[1.7] break-words whitespace-pre-wrap">
                            {blocks.map((b) => ("content" in b ? b.content : "")).join("")}
                          </p>
                        </div>
                      </div>
                    ) : (
                      <div className="group/turn flex w-full flex-col">
                        <div className="text-body w-full min-w-0 leading-[1.7] break-words">
                          <TurnRenderer
                            sessionId={activeThreadId}
                            blocks={blocks}
                            isStreaming={isLast && isStreamingActive}
                            respondToPermission={respondToPermissionActive}
                          />
                        </div>
                        {unit.complete && (
                          <TurnActions text={blocks.map(answerText).join("\n\n")} />
                        )}
                      </div>
                    )}
                  </div>
                )
              })}

              <AgentStatusBar phase={agentPhase} />
            </div>
          </div>

          {showJumpBottom && (
            <Button
              variant="outline"
              size="sm"
              onClick={() => {
                const el = msgContainerRef.current
                if (el) el.scrollTop = el.scrollHeight
                setShowJumpBottom(false)
              }}
              // 按钮位置跟随输入卡片高度。
              style={{ bottom: composerHeight + 72 }}
              className="bg-surface border-hairline shadow-modal hover:border-brand/40 hover:text-brand text-secondary absolute left-1/2 z-20 -translate-x-1/2 rounded-full"
            >
              <ArrowDown className="size-3" />
              回到最新
            </Button>
          )}

          <div className="from-canvas via-canvas/92 pointer-events-none absolute inset-x-0 bottom-0 z-10 bg-linear-to-t to-transparent px-6 pt-14 pb-5">
            <div className="pointer-events-auto mx-auto flex w-full max-w-[48rem] items-end gap-2">
              {renderInputField()}
            </div>
          </div>
        </div>
      )}

      <Dialog
        open={previewImage !== null}
        onOpenChange={(open) => {
          if (!open) setPreviewImage(null)
        }}
      >
        <DialogContent
          showCloseButton={false}
          className="bg-surface border-hairline shadow-modal max-h-[92vh] w-auto max-w-[92vw] gap-0 overflow-hidden rounded-lg border p-0 sm:max-w-[92vw]"
        >
          <DialogTitle className="sr-only">{previewImage?.name ?? "图片预览"}</DialogTitle>
          <DialogDescription className="sr-only">图片预览，可按 Esc 关闭</DialogDescription>
          {previewImage && (
            <img
              src={previewImage.src}
              alt={previewImage.alt}
              className="max-h-[82vh] max-w-[90vw] object-contain"
            />
          )}
          <DialogClose asChild>
            <Button
              type="button"
              variant="secondary"
              size="icon-sm"
              className="shadow-card absolute top-3 right-3"
              aria-label="关闭图片预览"
            >
              <X />
            </Button>
          </DialogClose>
        </DialogContent>
      </Dialog>
    </div>
  )
}

/** 提取一轮回答里的正文文本，供复制使用。 */
function answerText(block: TranscriptBlock): string {
  return block.type === "text" ? block.content : ""
}

// ── Slash command menu ─────────────────────────────────────────────────────

/** 菜单容器 id，供 textarea 的 aria-controls 引用。 */
const SLASH_MENU_ID = "slash-command-menu"

/** 菜单打开时转交给 cmdk 的按键。 */
const SLASH_MENU_KEYS = new Set(["ArrowDown", "ArrowUp", "Enter"])

/** 命令分组标题。 */
const SLASH_GROUP_LABELS: Record<string, string> = {
  slash: "基础命令",
  extension: "扩展命令",
  skill: "技能",
}

function groupByType(commands: SlashCommand[]): [string, SlashCommand[]][] {
  const map = new Map<string, SlashCommand[]>()
  for (const cmd of commands) {
    const key = (cmd.command_type || "slash").toLowerCase()
    const bucket = map.get(key)
    if (bucket) bucket.push(cmd)
    else map.set(key, [cmd])
  }
  return [...map.entries()]
}

/** 斜杠命令候选列表（commands 已按输入过滤）。 */
function SlashCommandMenu({
  commands,
  onSelect,
  ref,
}: {
  commands: SlashCommand[]
  onSelect: (cmd: SlashCommand) => void
  ref?: React.Ref<HTMLDivElement>
}) {
  const groups = useMemo(() => groupByType(commands), [commands])
  // 菜单在 cmdk 外过滤，这里手动维持有效高亮项。
  const [selected, setSelected] = useState<string | null>(() => commands[0]?.name ?? null)
  const highlighted = keepValidSelection(
    selected,
    commands.map((cmd) => cmd.name)
  )

  return (
    <Command
      ref={ref}
      shouldFilter={false}
      label="斜杠命令"
      value={highlighted ?? undefined}
      onValueChange={(value) => setSelected(value)}
      className="bg-popover text-popover-foreground border-hairline shadow-modal overflow-hidden rounded-lg! border p-1"
    >
      <CommandList label="斜杠命令" className="max-h-[min(18rem,50vh)] p-0">
        {groups.length === 0 ? (
          <p className="text-tertiary text-caption px-2 py-3 text-center">
            没有匹配的命令，按 Enter 直接发送
          </p>
        ) : (
          groups.map(([type, cmds]) => (
            <CommandGroup key={type} heading={SLASH_GROUP_LABELS[type] ?? type}>
              {cmds.map((cmd) => (
                <CommandItem
                  key={cmd.name}
                  value={cmd.name}
                  onSelect={() => onSelect(cmd)}
                  className="hover:bg-hover text-caption flex cursor-pointer items-center gap-3 rounded-md px-2 py-1.5 [&>svg]:hidden"
                >
                  <span className="font-number text-brand shrink-0">/{cmd.name}</span>
                  {cmd.description && (
                    <span className="text-tertiary min-w-0 flex-1 truncate text-right">
                      {cmd.description}
                    </span>
                  )}
                </CommandItem>
              ))}
            </CommandGroup>
          ))
        )}
      </CommandList>
      {groups.length > 0 && (
        <div className="border-hairline text-tertiary text-micro mt-1 flex items-center gap-3 border-t px-2 pt-1.5 pb-0.5">
          <span>↑↓ 选择</span>
          <span>Enter 运行</span>
          <span>Esc 关闭</span>
        </div>
      )}
    </Command>
  )
}

// ── Turn renderer ─────────────────────────────────────────────────────────

/** 一条用户消息，或若干条连续 assistant turn 合并的一段回复。 */
type RenderUnit = {
  key: string
  kind: "user" | "assistant"
  blocks: TranscriptBlock[]

  complete: boolean
}

/** 把连续的 assistant turn 合并成一个渲染单元。 */
function mergeAssistantTurns(turns: TranscriptTurn[]): RenderUnit[] {
  const units: RenderUnit[] = []
  for (const turn of turns) {
    const last = units[units.length - 1]
    if (turn.role === "assistant" && last?.kind === "assistant") {
      last.blocks = [...last.blocks, ...turn.blocks]
      last.complete = turn.status === "complete"
      continue
    }
    units.push({
      key: turn.id,
      kind: turn.role,
      blocks: turn.blocks,
      complete: turn.status === "complete",
    })
  }
  return units
}

interface TurnRendererProps {
  sessionId: string | null
  /** 渲染单元的全部块（可能来自多个 assistant turn）。 */
  blocks: TranscriptBlock[]
  isStreaming: boolean
  respondToPermission: (id: string, approved: boolean) => Promise<void>
}

/** 按引用比较块列表，内容未变则复用渲染。 */
function sameBlocks(a: TranscriptBlock[], b: TranscriptBlock[]): boolean {
  if (a === b) return true
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false
  return true
}

/** 逐块按引用比较，避免流式刷新时重解析整段 Markdown。 */
function sameTurnProps(prev: TurnRendererProps, next: TurnRendererProps): boolean {
  return (
    prev.sessionId === next.sessionId &&
    prev.isStreaming === next.isStreaming &&
    prev.respondToPermission === next.respondToPermission &&
    sameBlocks(prev.blocks, next.blocks)
  )
}

const TurnRenderer = memo(function TurnRenderer({
  sessionId,
  blocks,
  isStreaming,
  respondToPermission,
}: TurnRendererProps) {
  // 活动时间线：thinking 与 tool call 按顺序展示，其它块在时间线结束后渲染。
  const nodes: React.ReactNode[] = []
  let activity: ActivityItem[] = []
  let idx = 0

  const flushActivity = () => {
    if (activity.length === 0) return
    nodes.push(
      <ActivityGroup
        key={`activity-${idx++}`}
        items={activity}
        isStreaming={isStreaming}
        sessionId={sessionId}
      />
    )
    activity = []
  }

  for (const block of blocks) {
    if (block.type === "thinking") {
      activity.push({
        type: "thinking",
        id: block.id,
        content: block.content,
        streaming: isStreaming && block.streaming,
      })
      continue
    }
    if (block.type === "tool_call") {
      activity.push({
        type: "tool",
        id: block.id,
        toolCall: {
          id: block.id,
          name: block.name,
          args: block.input,
          result: block.result,
          partialResult: block.partialResult,
          status: block.status === "done" ? "success" : block.status,
          output: block.output,
        },
      })
      continue
    }
    // 空块与 turn 类型的工具结果预览不阻断活动分组。
    if (block.type === "system_notice" && block.kind === "turn") continue
    if (block.type === "text" && !block.content.trim()) continue

    flushActivity()

    if (block.type === "text") {
      nodes.push(
        <Suspense key={`t-${idx++}`} fallback={<Skeleton className="my-2 h-4 w-2/3" />}>
          <TextBlock content={block.content} isStreaming={isStreaming && block.streaming} />
        </Suspense>
      )
    } else if (block.type === "system_notice" && block.kind !== "turn") {
      nodes.push(
        <SystemNoticeBlock
          key={`t-${idx++}`}
          notices={[
            {
              id: block.id,
              kind: block.kind,
              detail: block.detail,
              isError: block.isError,
              status: block.status,
              attempt: block.attempt,
              maxAttempts: block.maxAttempts,
              delayMs: block.delayMs,
            },
          ]}
        />
      )
    } else if (block.type === "permission_request") {
      nodes.push(
        <PermissionRequestCard
          key={`t-${idx++}`}
          block={block}
          respondToPermission={respondToPermission}
        />
      )
    }
  }
  flushActivity()

  return <>{nodes}</>
}, sameTurnProps)

// ── Permission request card ──────────────────────────────────────────────

interface PermissionRequestCardProps {
  block: Extract<TranscriptBlock, { type: "permission_request" }>
  respondToPermission: (id: string, approved: boolean) => Promise<void>
}

function PermissionRequestCard({ block, respondToPermission }: PermissionRequestCardProps) {
  const [resolved, setResolved] = useState(block.resolved)

  const handleApprove = async () => {
    if (resolved) return
    await respondToPermission(block.id, true)
    setResolved(true)
  }

  const handleReject = async () => {
    if (resolved) return
    await respondToPermission(block.id, false)
    setResolved(true)
  }

  if (resolved) return null

  return (
    <div className="border-warning/30 bg-warning/10 my-2 overflow-hidden rounded-lg border">
      <div className="flex items-center gap-2 px-3 py-2">
        <span className="text-warning text-caption font-medium">
          允许执行「{summarizeTool(block.toolName, JSON.stringify(block.toolInput))}」？
        </span>
      </div>
      <div className="border-hairline border-t px-3 py-2">
        <pre className="text-secondary font-number text-caption mt-1 overflow-x-auto whitespace-pre-wrap">
          {JSON.stringify(block.toolInput, null, 2)}
        </pre>
      </div>
      <div className="border-hairline flex items-center justify-end gap-2 border-t px-3 py-2">
        <Button variant="destructive" size="sm" onClick={handleReject}>
          拒绝
        </Button>
        <Button
          variant="ghost"
          size="sm"
          className="bg-success/10 text-success hover:bg-success/20 hover:text-success"
          onClick={handleApprove}
        >
          允许
        </Button>
      </div>
    </div>
  )
}

// ── Copilot ──────────────────────────────────────────────────────────────

/** 整个对话面板只在自身状态变化时重渲染。 */
export default memo(AiCopilot)
