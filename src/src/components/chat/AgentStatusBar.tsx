import { type ReactNode } from "react"
import { Loader2, Sparkles, CheckCircle2, XCircle } from "lucide-react"

// ── Types ────────────────────────────────────────────────

export type AgentPhase = "idle" | "starting" | "processing" | "settled" | "error"

interface AgentStatusBarProps {
  /** Current agent lifecycle phase. */
  phase: AgentPhase
  /** Optional error message when phase is "error". */
  errorMessage?: string
}

// ── Phase descriptors ────────────────────────────────────

interface PhaseVisual {
  icon: ReactNode
  label: string
  color: string /* Tailwind text color */
  barColor: string /* Tailwind bg for progress bar */
  pulse: boolean
}

function phaseVisual(phase: AgentPhase): PhaseVisual {
  switch (phase) {
    case "idle":
      return {
        icon: <Sparkles className="text-tertiary size-3" />,
        label: "等待输入",
        color: "text-tertiary",
        barColor: "bg-transparent",
        pulse: false,
      }
    case "starting":
      return {
        icon: <Sparkles className="text-brand size-3.5 animate-pulse" />,
        label: "开始处理",
        color: "text-brand",
        barColor: "bg-brand/40",
        pulse: true,
      }
    case "processing":
      return {
        icon: <Loader2 className="text-brand size-3.5 animate-spin" />,
        label: "处理中",
        color: "text-brand",
        barColor: "bg-brand/40",
        pulse: true,
      }
    case "settled":
      return {
        icon: <CheckCircle2 className="text-success size-3.5" />,
        label: "处理完成",
        color: "text-success",
        barColor: "bg-success/60",
        pulse: false,
      }
    case "error":
      return {
        icon: <XCircle className="text-danger size-3.5" />,
        label: "处理出错",
        color: "text-danger",
        barColor: "bg-danger/60",
        pulse: false,
      }
  }
}

// ── Main Component ───────────────────────────────────────

export default function AgentStatusBar({ phase, errorMessage }: AgentStatusBarProps) {
  const vis = phaseVisual(phase)

  // Only render while the agent is actively working or has errored. The
  // completed assistant message itself signals success, so a lingering
  // "处理完成" banner (like `idle`) is hidden — matching Claude/ChatGPT,
  // which show no persistent status bar once a turn is done.
  if (phase === "idle" || phase === "settled") return null

  return (
    <div className="flex items-center gap-2 px-0 py-1">
      {/* Phase indicator dot + label */}
      <div className={`flex items-center gap-2 ${vis.color} transition-colors duration-300`}>
        {vis.icon}
        <span className="font-number text-caption font-medium">{vis.label}</span>
      </div>

      {/* Animated progress bar (during active phases) */}
      {(phase === "starting" || phase === "processing") && (
        <div className="bg-hairline h-[2px] flex-1 overflow-hidden rounded-full">
          {/* 宽度固定、只动 transform：动 width 会让这条状态栏（及其所在的消息流）
              每帧重排，同屏过渡跟着掉帧。 */}
          <div
            className={`h-full w-1/2 origin-left rounded-full transition-[background-color] duration-300 [will-change:transform] ${vis.barColor}`}
            style={{
              animation:
                phase === "processing"
                  ? "agent-progress 2s ease-in-out infinite"
                  : "agent-progress-start 1s ease-in-out infinite",
            }}
          />
        </div>
      )}

      {/* Error message */}
      {phase === "error" && errorMessage && (
        <span className="text-tertiary font-number text-caption ml-1 truncate">{errorMessage}</span>
      )}
    </div>
  )
}
