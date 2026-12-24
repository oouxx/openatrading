import { type ReactNode } from "react"
import { Loader2, Sparkles, CheckCircle2, XCircle } from "lucide-react"

export type AgentPhase = "idle" | "starting" | "processing" | "settled" | "error"

interface AgentStatusBarProps {
  phase: AgentPhase

  errorMessage?: string
}

interface PhaseVisual {
  icon: ReactNode
  label: string
  color: string
  barColor: string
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

export default function AgentStatusBar({ phase, errorMessage }: AgentStatusBarProps) {
  const vis = phaseVisual(phase)

  // 仅在处理中或出错时显示；完成状态由消息本身表达。
  if (phase === "idle" || phase === "settled") return null

  return (
    <div className="flex items-center gap-2 px-0 py-1">
      <div className={`flex items-center gap-2 ${vis.color} transition-colors duration-300`}>
        {vis.icon}
        <span className="font-number text-caption font-medium">{vis.label}</span>
      </div>

      {(phase === "starting" || phase === "processing") && (
        <div className="bg-hairline h-[2px] flex-1 overflow-hidden rounded-full">
          {/* 固定宽度、只动 transform，避免每帧重排。 */}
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
