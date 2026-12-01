import {
  memo,
  useState,
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  type ComponentProps,
} from "react"
import ReactMarkdown from "react-markdown"
import remarkGfm from "remark-gfm"
import rehypeRaw from "rehype-raw"
import rehypeSanitize from "rehype-sanitize"
import type { Components } from "react-markdown"
import { Check, Copy } from "lucide-react"
import { Button } from "@/components/ui/button"
import { useUiStore } from "@/stores/ui"

type HighlightPlugin = (typeof import("rehype-highlight"))["default"]
type RehypePlugins = NonNullable<ComponentProps<typeof ReactMarkdown>["rehypePlugins"]>

let highlightPluginPromise: Promise<HighlightPlugin> | null = null

/** True when the message has a fenced block with a non-Mermaid language. */
function hasHighlightableCode(content: string): boolean {
  return /(?:```|~~~)(?!mermaid\b)[\w.+#-]+/.test(content)
}

/** Load the syntax-highlighting plugin only when a message actually has code. */
function loadHighlightPlugin(): Promise<HighlightPlugin> {
  if (!highlightPluginPromise) {
    highlightPluginPromise = import("rehype-highlight")
      .then(({ default: plugin }) => plugin)
      .catch((error) => {
        highlightPluginPromise = null
        throw error
      })
  }
  return highlightPluginPromise
}

// ── Code Block Component ──────────────────────────────

function CodeBlock({ className, children, ...props }: React.ComponentPropsWithoutRef<"code">) {
  const [copied, setCopied] = useState(false)
  // rehype-highlight adds `language-*` and `hljs` classes; pick only the
  // language class so the header label never shows the stray `hljs` token.
  const language =
    className
      ?.split(/\s+/)
      .find((c) => c.startsWith("language-"))
      ?.slice("language-".length) ?? ""

  const handleCopy = useCallback(() => {
    const text = String(children).replace(/\n$/, "")
    navigator.clipboard.writeText(text).then(() => {
      setCopied(true)
      setTimeout(() => setCopied(false), 2000)
    })
  }, [children])

  return (
    <div className="bg-hover border-hairline group my-3 overflow-hidden rounded-lg border">
      {/* Header bar */}
      <div className="border-hairline flex items-center justify-between border-b px-4 py-2">
        <span className="text-tertiary font-number text-caption">{language || "code"}</span>
        <Button
          variant="ghost"
          size="xs"
          onClick={handleCopy}
          // 触摸设备没有 hover：按钮必须常驻，否则永远不可见。
          className="hover:text-secondary text-tertiary can-hover:opacity-0 can-hover:group-hover:opacity-100 can-hover:focus-visible:opacity-100 px-2 transition-opacity"
        >
          {copied ? (
            <>
              <Check className="text-success size-3" />
              <span className="text-success">已复制</span>
            </>
          ) : (
            <>
              <Copy className="size-3" />
              <span>复制</span>
            </>
          )}
        </Button>
      </div>
      {/* Code content */}
      <pre className="font-number text-caption overflow-x-auto p-3">
        <code className={className} {...props}>
          {children}
        </code>
      </pre>
    </div>
  )
}

// ── Inline Code Component ────────────────────────────
// 样式归 `.markdown-prose :not(pre) > code`（跟随正文尺寸），这里只保证
// 行内代码不被当成代码块处理。

function InlineCode({ children, ...props }: React.ComponentPropsWithoutRef<"code">) {
  return <code {...props}>{children}</code>
}

// ── Mermaid Diagram Component ─────────────────────────
// Renders ```mermaid blocks as diagrams. During streaming the raw source is
// shown (the diagram would be incomplete); once the block is complete the
// diagram is rendered. Falls back to the code block on parse errors.

function MermaidBlock({ code, isStreaming }: { code: string; isStreaming?: boolean }) {
  const theme = useUiStore((s) => s.theme)
  const containerRef = useRef<HTMLDivElement | null>(null)
  const [failedCode, setFailedCode] = useState<string | null>(null)
  const id = useId().replace(/[^a-zA-Z0-9]/g, "")
  const failed = failedCode === code

  useEffect(() => {
    if (isStreaming) return
    let cancelled = false
    ;(async () => {
      try {
        const { default: mermaid } = await import("mermaid")
        mermaid.initialize({
          startOnLoad: false,
          securityLevel: "strict",
          theme: theme === "dark" ? "dark" : "default",
        })
        const { svg } = await mermaid.render(`mmd-${id}`, code)
        if (!cancelled && containerRef.current) {
          containerRef.current.innerHTML = svg
        }
      } catch {
        if (!cancelled) setFailedCode(code)
      }
    })()
    return () => {
      cancelled = true
    }
  }, [code, isStreaming, theme, id])

  if (isStreaming || failed) {
    return <CodeBlock className="language-mermaid">{code}</CodeBlock>
  }
  return <div ref={containerRef} className="my-2 overflow-x-auto" />
}

// ── Markdown Components ──────────────────────────────

const getMdComponents = (isStreaming: boolean): Components => ({
  code: ({ className, children, ...props }) => {
    const isInline = !className
    if (isInline) {
      return <InlineCode {...props}>{children}</InlineCode>
    }
    if (className?.includes("language-mermaid")) {
      return <MermaidBlock code={String(children).replace(/\n$/, "")} isStreaming={isStreaming} />
    }
    return (
      <CodeBlock className={className} {...props}>
        {children}
      </CodeBlock>
    )
  },
  pre: ({ children }) => <>{children}</>,
  table: ({ children }) => (
    <div className="markdown-table">
      <table className="data-table">{children}</table>
    </div>
  ),
  a: ({ children, href }) => (
    <a href={href} target="_blank" rel="noreferrer">
      {children}
    </a>
  ),
})

// 两套组件表在模块级固化：`getMdComponents()` 每次渲染调用都会造出一批新的组件
// 引用，React 会把每个代码块/表格当成新类型卸载重挂，流式时每个 delta 都白重挂一次。
const MD_COMPONENTS = getMdComponents(false)
const MD_COMPONENTS_STREAMING = getMdComponents(true)
const MD_REMARK_PLUGINS = [remarkGfm]

// ── Streaming Indicator ────────────────────────────────
// A subtle pulsing cursor shown at the end of streaming text (Claude-style).

function StreamingIndicator() {
  return (
    <span className="relative ml-0.5 inline-block h-[1em] w-[2px] align-text-bottom">
      <span
        className="absolute inset-y-0 left-0 w-full animate-pulse rounded-sm bg-current opacity-70"
        style={{ animationDuration: "1s" }}
      />
    </span>
  )
}

// ── Pulsating Dots ────────────────────────────────────
// Claude-style loading indicator: three dots that pulse in/out with opacity.

function PulsatingDots() {
  return (
    <div className="flex items-center gap-1 py-1">
      {[0, 1, 2].map((i) => (
        <span
          key={i}
          className="bg-ink-muted inline-block size-1.5 rounded-full"
          style={{
            animation: "pulsating-dot 1.4s ease-in-out infinite",
            animationDelay: `${i * 0.2}s`,
          }}
        />
      ))}
    </div>
  )
}

// ── Main Component ───────────────────────────────────

interface TextBlockProps {
  content: string
  isStreaming?: boolean
}

export default memo(function TextBlock({ content, isStreaming }: TextBlockProps) {
  const [highlightPlugin, setHighlightPlugin] = useState<HighlightPlugin | null>(null)

  // Highlighting pulls in highlight.js/lowlight (~200 kB). Defer that chunk
  // until the message contains a fenced code block; plain chat replies never
  // pay for it.
  useEffect(() => {
    if (highlightPlugin || !hasHighlightableCode(content)) return
    let cancelled = false
    loadHighlightPlugin()
      .then((plugin) => {
        if (!cancelled) setHighlightPlugin(() => plugin)
      })
      .catch((error) => console.warn("[markdown] 代码高亮插件加载失败", error))
    return () => {
      cancelled = true
    }
  }, [content, highlightPlugin])

  const rehypePlugins = useMemo<RehypePlugins>(
    () => [rehypeRaw, rehypeSanitize, ...(highlightPlugin ? [highlightPlugin] : [])],
    [highlightPlugin]
  )

  if (!content && isStreaming) {
    return <PulsatingDots />
  }

  if (!content) return null

  // Always render with ReactMarkdown, even during streaming (Claude-style
  // progressive markdown rendering). The markdown parser handles partial
  // content gracefully — incomplete constructs simply don't close until the
  // final delta arrives.
  return (
    <div className="markdown-prose">
      <ReactMarkdown
        remarkPlugins={MD_REMARK_PLUGINS}
        rehypePlugins={rehypePlugins}
        components={isStreaming ? MD_COMPONENTS_STREAMING : MD_COMPONENTS}
      >
        {content}
      </ReactMarkdown>
      {isStreaming && <StreamingIndicator />}
    </div>
  )
})
