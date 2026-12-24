import { Sparkles } from "lucide-react"
import ThinkingBlock from "./ThinkingBlock"
import { ToolCallItem, ToolIcon, type ToolCall } from "./ToolCallList"
import { cn } from "@/lib/utils"

export type ActivityItem =
  | { type: "thinking"; id: string; content: string; streaming?: boolean }
  | { type: "tool"; id: string; toolCall: ToolCall }

interface ActivityTimelineProps {
  items: ActivityItem[]
  isStreaming?: boolean
  sessionId?: string | null
  className?: string
}

/** 把 thinking 与工具调用按发生顺序串成垂直时间线。 */
export default function ActivityTimeline({
  items,
  isStreaming,
  sessionId,
  className,
}: ActivityTimelineProps) {
  if (items.length === 0) return null

  return (
    <div className={cn("relative my-2", className)}>
      <div className="bg-hairline absolute top-3 bottom-3 left-[11px] w-px" />
      <div className="flex flex-col">
        {items.map((item, i) => (
          <div key={item.id ?? i} className="relative flex gap-2.5 pb-2.5 last:pb-0">
            <div className="bg-surface border-hairline relative z-10 mt-0.5 flex size-[22px] shrink-0 items-center justify-center rounded-full border">
              {item.type === "thinking" ? (
                <Sparkles className="text-warning size-3" />
              ) : (
                <ToolIcon name={item.toolCall.name} className="size-3" />
              )}
            </div>
            <div className="min-w-0 flex-1">
              {item.type === "thinking" ? (
                <ThinkingBlock
                  content={item.content}
                  isStreaming={item.streaming}
                  showIcon={false}
                />
              ) : (
                <ToolCallItem
                  toolCall={item.toolCall}
                  isStreaming={isStreaming}
                  sessionId={sessionId}
                  showIcon={false}
                />
              )}
            </div>
          </div>
        ))}
      </div>
    </div>
  )
}
