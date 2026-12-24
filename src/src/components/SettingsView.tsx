import { Suspense, lazy, useState, useEffect, useCallback } from "react"
import { Input } from "@/components/ui/input"
import { Button } from "@/components/ui/button"
import { Skeleton } from "@/components/ui/skeleton"
import { DataEmpty, DataError } from "@/components/data-state"
import { Switch } from "@/components/ui/switch"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"
import { InputGroup, InputGroupAddon, InputGroupInput } from "@/components/ui/input-group"
import { useUiStore } from "@/stores/ui"
import { useSettingsStore } from "@/stores/settingsStore"
import { fetchJson } from "@/stores/data"
import {
  useMcpServers,
  useToggleMcpServer,
  useDeleteMcpServer,
  useSaveMcpServer,
  useTestMcpServer,
} from "@/hooks/query/useMcpServers"
import {
  useExtensions,
  useToggleExtension,
  useUpdateExtensionSetting,
} from "@/hooks/query/useExtensions"
import { useAgentModels } from "@/hooks/query/useAgentModels"
import { clampThinkingLevel, thinkingLevelOptions } from "@/lib/thinking-levels"
import { McpServerForm } from "./McpServerForm"
import { McpServerCard } from "./McpServerCard"
import { McpTemplateGrid } from "./McpTemplateGrid"
import { ExtensionCard } from "./ExtensionCard"
import ModelPicker from "./ModelPicker"
import { AgentApiKeySection } from "./AgentApiKeySection"
import { SettingRow, SettingsSection, SelectField } from "./settings-ui"
import LayoutsSettings from "./LayoutsSettings"

const SkillEditor = lazy(() => import("./SkillEditor"))
import {
  AlertTriangle,
  CheckIcon,
  Info,
  Plus,
  RefreshCw,
  Search,
  Server,
  Trash2,
} from "lucide-react"
import {
  emptyTransport,
  mcpTransportTarget,
  type McpServerPayload,
  type McpTransportType,
} from "../types/mcp"
import { SETTINGS_TABS } from "@/lib/settings-tabs"
import { formatFileSize } from "@/lib/composer-attachments"
import { formatRelativeTime } from "@/lib/format"
import type { SettingsTab } from "@/stores/ui"

/** 凭据类字段只提交到服务端配置，不写入 localStorage，也不从本地读回。 */
const SENSITIVE_KEY_RE = /(token|secret|password|passwd|api[-_]?key|chat_id|channel_id|phone)/i

async function setConfig(section: string, key: string, value: string) {
  if (SENSITIVE_KEY_RE.test(key)) return
  // 本地 key 带 section 前缀，避免字段冲突。
  const lsKey = section.includes(".") ? `${section.split(".").pop()}_${key}` : key
  localStorage.setItem(`openatrading-${lsKey}`, value)
}

interface SocialConfig {
  notify_channel: string
  notify_on_collect: boolean
  notify_on_news: boolean
  telegram_bot_token: string
  telegram_chat_id: string
  telegram_streaming: boolean
  discord_bot_token: string
  discord_channel_id: string
}

interface AgentSettings {
  defaultProvider: string
  defaultModel: string
  thinkingLevel: string
}

const THEME_LABELS: Record<string, string> = { dark: "暗色", light: "浅色" }

type NotifyKey = "collect" | "news"

const NOTIFY_ITEMS: { key: NotifyKey; label: string }[] = [
  { key: "collect", label: "采集" },
  { key: "news", label: "新闻" },
]

/** 固定明/暗预览图。 */
function ThemePreview({ dark }: { dark: boolean }) {
  return (
    <div className="border-hairline w-full overflow-hidden rounded-md border">
      {/* 窗口标题栏 + 红绿灯 */}
      <div
        className={`flex items-center gap-1 px-1.5 py-[5px] ${dark ? "bg-[#1f1f1d]" : "bg-[#f0f0ee]"}`}
      >
        <span className="size-[6px] rounded-full bg-[#ff5f57]" />
        <span className="size-[6px] rounded-full bg-[#febc2e]" />
        <span className="size-[6px] rounded-full bg-[#28c840]" />
        <span
          className={`ml-1.5 h-[5px] w-10 rounded-full ${dark ? "bg-pure-white/25" : "bg-pure-black/15"}`}
        />
      </div>
      {/* 窗口内容：左侧导航条 + 内容骨架 */}
      <div className={`flex h-11 ${dark ? "bg-[#262624]" : "bg-pure-white"}`}>
        <div
          className={`w-5 border-r ${dark ? "border-pure-white/10 bg-[#1c1c1a]" : "border-pure-black/5 bg-[#faf9f5]"}`}
        />
        <div className="flex flex-1 flex-col justify-center gap-[5px] px-1.5">
          <div
            className={`h-[5px] w-2/3 rounded-full ${dark ? "bg-pure-white/30" : "bg-pure-black/15"}`}
          />
          <div
            className={`h-[5px] w-full rounded-full ${dark ? "bg-pure-white/12" : "bg-pure-black/8"}`}
          />
          <div
            className={`h-[5px] w-1/2 rounded-full ${dark ? "bg-pure-white/12" : "bg-pure-black/8"}`}
          />
        </div>
      </div>
    </div>
  )
}

function ThemeCard({
  label,
  dark,
  active,
  onSelect,
}: {
  label: string
  dark: boolean
  active: boolean
  onSelect: () => void
}) {
  return (
    <Button
      type="button"
      variant="outline"
      onClick={onSelect}
      aria-pressed={active}
      className={`relative h-auto w-[140px] flex-col items-stretch justify-start gap-0 rounded-lg p-1.5 text-left font-normal whitespace-normal hover:bg-transparent ${
        active
          ? "border-brand ring-brand/25 hover:border-brand ring-2"
          : "border-hairline hover:border-secondary/50"
      }`}
    >
      <ThemePreview dark={dark} />
      <span
        className={`text-caption mt-1.5 block px-0.5 ${
          active ? "text-primary font-medium" : "text-secondary"
        }`}
      >
        {label}
      </span>
      {active && (
        <span className="bg-brand absolute top-2.5 right-2.5 grid size-[18px] place-items-center rounded-full shadow-sm">
          <CheckIcon className="text-brand-foreground size-3" />
        </span>
      )}
    </Button>
  )
}

const inputCls = "w-64 bg-surface font-number text-caption"

/** `GET /api/cache/stats` 的返回形状：一个目录的用量。 */
interface CacheDirStats {
  files: number
  bytes: number
  path: string
}

/** `GET /api/cache/stats`：四类临时缓存的当前占用 + 上次清理记录。 */
interface CacheStats {
  httpCache: { entries: number; bytes: number }
  attachments: CacheDirStats
  temp: CacheDirStats
  images: CacheDirStats
  totalBytes: number
  /** Unix 毫秒；`null` 表示从未清理过。 */
  lastClearedAt: number | null
  lastFreedBytes: number
}

/** `POST /api/cache/clear`：本次清理释放了多少。 */
interface CacheClearResult {
  httpCacheEntries: number
  removedFiles: number
  freedBytes: number
  errors: string[]
}

export default function SettingsView({ activeTab }: { activeTab: SettingsTab }) {
  const theme = useUiStore((s) => s.theme)
  const setTheme = useUiStore((s) => s.setTheme)

  const apiUrl = useSettingsStore((s) => s.apiUrl)
  const setApiUrl = useSettingsStore((s) => s.setApiUrl)
  const [social, setSocial] = useState<SocialConfig>({
    notify_channel: "telegram",
    notify_on_collect: true,
    notify_on_news: true,
    telegram_bot_token: "",
    telegram_chat_id: "",
    telegram_streaming: true,
    discord_bot_token: "",
    discord_channel_id: "",
  })
  const [editingServer, setEditingServer] = useState<McpServerPayload | null>(null)
  const [editingOriginalName, setEditingOriginalName] = useState<string | null>(null)
  const [showNewForm, setShowNewForm] = useState(false)
  const [mcpSearch, setMcpSearch] = useState("")
  const [agentSettings, setAgentSettings] = useState<AgentSettings>({
    defaultProvider: "",
    defaultModel: "",
    thinkingLevel: "medium",
  })
  const [aboutInfo, setAboutInfo] = useState<Record<string, string> | null>(null)
  const [cacheStats, setCacheStats] = useState<CacheStats | null>(null)
  const [cacheLoading, setCacheLoading] = useState(false)
  const [cacheClearing, setCacheClearing] = useState(false)
  const [cacheError, setCacheError] = useState<string | null>(null)
  const [clearResult, setClearResult] = useState<CacheClearResult | null>(null)
  const [confirmClear, setConfirmClear] = useState(false)

  const mcpQuery = useMcpServers()
  const toggleMcp = useToggleMcpServer()
  const deleteMcp = useDeleteMcpServer()
  const saveMcp = useSaveMcpServer()
  const testMcp = useTestMcpServer()
  const servers = mcpQuery.data?.servers ?? []
  const mcpErrors = mcpQuery.data?.errors ?? []

  const extensionsQuery = useExtensions()
  const toggleExtension = useToggleExtension()
  const saveExtensionSetting = useUpdateExtensionSetting()
  const extensions = extensionsQuery.data ?? []

  const newServerTemplate = (type: McpTransportType = "http"): McpServerPayload => ({
    name: "",
    enabled: true,
    transport: emptyTransport(type),
    exposure: "direct",
  })

  const mcpNeedle = mcpSearch.trim().toLowerCase()
  const visibleServers = mcpNeedle
    ? servers.filter((s) =>
        `${s.name} ${s.transport.type} ${mcpTransportTarget(s.transport)}`
          .toLowerCase()
          .includes(mcpNeedle)
      )
    : servers

  const closeServerForm = () => {
    setShowNewForm(false)
    setEditingServer(null)
    setEditingOriginalName(null)
  }

  const openNewServer = () => {
    setEditingServer(newServerTemplate())
    setEditingOriginalName(null)
    setShowNewForm(true)
    setMcpSearch("")
  }

  const openTemplate = (type: McpTransportType) => {
    setEditingServer(newServerTemplate(type))
    setEditingOriginalName(null)
    setShowNewForm(true)
    setMcpSearch("")
  }

  const loadAbout = useCallback(async () => {
    try {
      const data = await fetchJson<Record<string, string>>("/api/about")
      setAboutInfo(data)
    } catch {
      // 接口不可用时忽略。
    }
  }, [])

  const loadAgentSettings = useCallback(async () => {
    try {
      const data = await fetchJson<Partial<AgentSettings>>("/api/agent/settings")
      setAgentSettings({
        defaultProvider: data.defaultProvider ?? "",
        defaultModel: data.defaultModel ?? "",
        thinkingLevel: data.thinkingLevel ?? "medium",
      })
    } catch {
      // 接口不可用时保留默认值。
    }
  }, [])

  // 每次进入缓存页都重新拉取，避免展示过期的占用统计。
  const loadCacheStats = useCallback(async () => {
    setCacheLoading(true)
    try {
      const data = await fetchJson<CacheStats>("/api/cache/stats")
      setCacheStats(data)
      setCacheError(null)
    } catch (e) {
      setCacheStats(null)
      setCacheError(e instanceof Error && e.message ? e.message : "缓存统计读取失败")
    } finally {
      setCacheLoading(false)
    }
  }, [])

  const clearCache = useCallback(async () => {
    setCacheClearing(true)
    setCacheError(null)
    try {
      const result = await fetchJson<CacheClearResult>("/api/cache/clear", { method: "POST" })
      setClearResult(result)
      setConfirmClear(false)
      await loadCacheStats()
    } catch (e) {
      setCacheError(e instanceof Error && e.message ? e.message : "缓存清理失败")
    } finally {
      setCacheClearing(false)
    }
  }, [loadCacheStats])

  const saveAgentSettings = useCallback(
    async (patch: Partial<AgentSettings>) => {
      const next = { ...agentSettings, ...patch }
      setAgentSettings(next)
      try {
        await fetchJson("/api/agent/settings", {
          method: "POST",
          body: JSON.stringify({
            defaultProvider: next.defaultProvider,
            defaultModel: next.defaultModel,
            thinkingLevel: next.thinkingLevel,
          }),
        })
      } catch (e) {
        console.error("保存 Agent 设置失败", e)
      }
    },
    [agentSettings]
  )

  // 只展示所选模型支持的思考级别。
  const modelsQuery = useAgentModels()
  const selectedModel = modelsQuery.data?.providers
    .find((p) => p.name === agentSettings.defaultProvider)
    ?.models.find((m) => m.id === agentSettings.defaultModel)
  const supportedLevels = selectedModel?.thinkingLevels
  const thinkingOptions = thinkingLevelOptions(supportedLevels)
  // 仅收敛展示，不把 clamp 后的值写回设置。
  const thinkingLevel = clampThinkingLevel(agentSettings.thinkingLevel, supportedLevels)

  useEffect(() => {
    /* eslint-disable react-hooks/set-state-in-effect -- 初始化加载，不在 React 数据流内 */
    loadAbout()
    loadAgentSettings()
    // 只从 localStorage 读回非敏感项。
    const keys = [
      "notify_channel",
      "notify_on_collect",
      "notify_on_news",
      "telegram_streaming",
    ] as const
    const stored: Record<string, string | boolean> = {}
    for (const key of keys) {
      const val = localStorage.getItem(`openatrading-${key}`)
      if (val !== null) {
        const isBool = key.startsWith("notify_on_") || key === "telegram_streaming"
        stored[key] = isBool ? val === "true" : val
      }
    }
    if (Object.keys(stored).length > 0) setSocial((s) => ({ ...s, ...stored }))
  }, [loadAbout, loadAgentSettings])

  // 只在进入缓存页时拉取用量统计。
  useEffect(() => {
    if (activeTab !== "cache") return
    void loadCacheStats()
  }, [activeTab, loadCacheStats])

  // 清理旧版遗留在 localStorage 的凭据字段。
  useEffect(() => {
    try {
      const prefix = "openatrading-"
      Object.keys(localStorage)
        .filter((k) => k.startsWith(prefix) && SENSITIVE_KEY_RE.test(k.slice(prefix.length)))
        .forEach((k) => localStorage.removeItem(k))
    } catch {
      /* localStorage 不可用 */
    }
  }, [])

  const aboutRows: [string, string][] = aboutInfo
    ? [
        ["应用名称", aboutInfo.app_name],
        ["版本", aboutInfo.version],
        ["Git 版本", aboutInfo.git_version],
        ["引擎", aboutInfo.engine],
      ]
    : [
        ["应用名称", "OpenATrading"],
        ["版本", "加载中…"],
      ]

  const { label: pageTitle } = SETTINGS_TABS[activeTab]
  const isMcp = activeTab === "mcp"

  // 技能页自带双栏布局与页头，不使用设置页的窄容器。

  if (activeTab === "skills") {
    return (
      <div className="h-full min-h-0">
        <Suspense
          fallback={
            <div className="p-6">
              <Skeleton className="h-24 w-full" />
            </div>
          }
        >
          <SkillEditor />
        </Suspense>
      </div>
    )
  }

  return (
    <div className="min-h-full">
      <div
        className={`mx-auto w-full px-4 pt-8 pb-16 sm:px-8 ${isMcp ? "max-w-5xl" : "max-w-3xl"}`}
      >
        <header className="mb-8 flex flex-wrap items-start justify-between gap-4">
          <h1 className="text-h1 text-primary font-semibold tracking-[-0.01em]">{pageTitle}</h1>
          {isMcp && (
            <div className="flex items-center gap-1.5">
              <Button
                variant="ghost"
                size="icon-sm"
                onClick={() => void mcpQuery.refetch()}
                title="刷新列表"
                aria-label="刷新列表"
              >
                <RefreshCw className={mcpQuery.isFetching ? "animate-spin" : undefined} />
              </Button>
              <Button size="sm" onClick={openNewServer}>
                <Plus className="size-3.5" />
                添加服务器
              </Button>
            </div>
          )}
        </header>

        <Dialog
          open={showNewForm}
          onOpenChange={(open) => {
            if (!open) closeServerForm()
          }}
        >
          <DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-lg">
            <DialogHeader className="pr-8">
              <DialogTitle>
                {editingOriginalName ? "编辑 MCP 服务器" : "添加 MCP 服务器"}
              </DialogTitle>
              <DialogDescription>
                {editingOriginalName
                  ? "修改配置后，对之后新建的会话生效。"
                  : "配置一个外部工具服务器，保存后对之后新建的会话生效。"}
              </DialogDescription>
            </DialogHeader>
            {editingServer && (
              <McpServerForm
                key={editingOriginalName ?? "new"}
                server={editingServer}
                onChange={setEditingServer}
                onCancel={closeServerForm}
                onSave={async () => {
                  await saveMcp.mutateAsync({
                    config: { ...editingServer, name: editingServer.name.trim() },
                    originalName: editingOriginalName,
                  })
                  closeServerForm()
                }}
                existingNames={servers
                  .filter((s) => s.name !== editingOriginalName)
                  .map((s) => s.name)}
              />
            )}
          </DialogContent>
        </Dialog>

        <div className="space-y-6">
          {activeTab === "layouts" && <LayoutsSettings />}
          {activeTab === "appearance" && (
            <SettingsSection title="基础主题">
              <div className="flex flex-wrap items-start gap-3 py-3">
                <ThemeCard
                  label={THEME_LABELS.light}
                  dark={false}
                  active={theme === "light"}
                  onSelect={() => setTheme("light")}
                />
                <ThemeCard
                  label={THEME_LABELS.dark}
                  dark
                  active={theme === "dark"}
                  onSelect={() => setTheme("dark")}
                />
              </div>
            </SettingsSection>
          )}

          {activeTab === "agent" && (
            <>
              <SettingsSection title="默认模型">
                <ModelPicker
                  provider={agentSettings.defaultProvider}
                  model={agentSettings.defaultModel}
                  onChange={(provider, model) =>
                    saveAgentSettings({ defaultProvider: provider, defaultModel: model })
                  }
                />
                <SettingRow
                  label="思考级别"
                  control={
                    <SelectField
                      value={thinkingLevel}
                      onChange={(v) => saveAgentSettings({ thinkingLevel: v })}
                      options={thinkingOptions}
                      disabled={thinkingOptions.length <= 1}
                      className="w-[140px]"
                    />
                  }
                />
              </SettingsSection>

              <AgentApiKeySection defaultProvider={agentSettings.defaultProvider} />

              <SettingsSection title="数据源">
                <SettingRow
                  label="API 地址"
                  hint="数据服务与 Agent 网关地址"
                  control={
                    <Input
                      value={apiUrl}
                      onChange={(e) => {
                        const v = e.target.value
                        setApiUrl(v)
                        setConfig("agent", "api-url", v)
                      }}
                      placeholder="http://localhost:8081"
                      className={inputCls}
                    />
                  }
                />
              </SettingsSection>
            </>
          )}

          {activeTab === "extensions" && (
            <>
              {extensionsQuery.isPending ? (
                <div className="space-y-2.5">
                  {Array.from({ length: 3 }).map((_, i) => (
                    <Skeleton key={i} className="h-[84px] w-full rounded-lg" />
                  ))}
                </div>
              ) : extensionsQuery.isError ? (
                <div className="bg-surface border-hairline flex flex-col items-center gap-2 rounded-lg border px-6 py-10 text-center">
                  <p className="text-secondary text-caption">无法加载扩展列表</p>
                  <Button size="xs" variant="outline" onClick={() => extensionsQuery.refetch()}>
                    重试
                  </Button>
                </div>
              ) : (
                <div className="space-y-2.5">
                  {extensions.map((ext) => (
                    <ExtensionCard
                      key={ext.id}
                      extension={ext}
                      disabled={toggleExtension.isPending}
                      onToggle={(enabled) => toggleExtension.mutateAsync({ id: ext.id, enabled })}
                      onSaveSetting={(key, value) =>
                        saveExtensionSetting.mutateAsync({ id: ext.id, key, value })
                      }
                    />
                  ))}
                </div>
              )}

              <div className="bg-surface border-hairline text-tertiary text-caption mt-6 flex items-start gap-2 rounded-lg border px-3.5 py-3">
                <Info className="mt-0.5 size-3.5 shrink-0" />
                <p className="leading-5">
                  开关与设置都写入 pi-rs 的{" "}
                  <code className="text-secondary font-number">
                    $PI_RS_HOME/agent/settings.json
                  </code>
                  （开关是 <code className="text-secondary font-number">extensionsEnabled</code>
                  ，设置写各自的段，如 <code className="text-secondary font-number">
                    webSearch
                  </code>{" "}
                  / <code className="text-secondary font-number">webFetch</code>
                  ）。开关对已打开的会话立即生效：停用后 Agent 不再获得该扩展的工具与命令。
                </p>
              </div>
            </>
          )}

          {activeTab === "social" && (
            <>
              <SettingsSection title="通知渠道">
                <SettingRow
                  label="默认通知渠道"
                  control={
                    <SelectField
                      value={social.notify_channel}
                      onChange={async (v) => {
                        setSocial((s) => ({ ...s, notify_channel: v }))
                        try {
                          await setConfig("social", "notify_channel", v)
                        } catch (err) {
                          console.error("保存配置失败", err)
                        }
                      }}
                      options={[
                        { value: "telegram", label: "Telegram" },
                        { value: "discord", label: "Discord" },
                      ]}
                      className="w-[160px]"
                    />
                  }
                />
              </SettingsSection>

              <SettingsSection title="通知事件">
                {NOTIFY_ITEMS.map((item) => (
                  <SettingRow
                    key={item.key}
                    label={item.label}
                    control={
                      <Switch
                        checked={social[`notify_on_${item.key}`] as boolean}
                        onCheckedChange={async (v) => {
                          setSocial((s) => ({ ...s, [`notify_on_${item.key}`]: v }))
                          try {
                            await setConfig("social", `notify_on_${item.key}`, String(v))
                          } catch (err) {
                            console.error("保存配置失败", err)
                          }
                        }}
                      />
                    }
                  />
                ))}
              </SettingsSection>

              <SettingsSection title="Telegram">
                <SettingRow
                  label="Bot Token"
                  control={
                    <Input
                      type="password"
                      value={social.telegram_bot_token}
                      onChange={async (e) => {
                        const v = e.target.value
                        setSocial((s) => ({ ...s, telegram_bot_token: v }))
                        try {
                          await setConfig("social.telegram", "bot_token", v)
                        } catch (err) {
                          console.error("保存配置失败", err)
                        }
                      }}
                      placeholder="123456:ABC-DEF1234gh..."
                      className={inputCls}
                    />
                  }
                />
                <SettingRow
                  label="Chat ID"
                  control={
                    <Input
                      value={social.telegram_chat_id}
                      onChange={async (e) => {
                        const v = e.target.value
                        setSocial((s) => ({ ...s, telegram_chat_id: v }))
                        try {
                          await setConfig("social.telegram", "chat_id", v)
                        } catch (err) {
                          console.error("保存配置失败", err)
                        }
                      }}
                      placeholder="-1001234567890"
                      className={inputCls}
                    />
                  }
                />
                <SettingRow
                  label="流式输出"
                  hint="边生成边更新消息；关闭则生成完再发，重启机器人生效"
                  control={
                    <Switch
                      checked={social.telegram_streaming}
                      onCheckedChange={async (checked) => {
                        setSocial((s) => ({ ...s, telegram_streaming: checked }))
                        try {
                          await setConfig("social.telegram", "streaming", String(checked))
                        } catch (err) {
                          console.error("保存配置失败", err)
                        }
                      }}
                    />
                  }
                />
              </SettingsSection>

              <SettingsSection title="Discord">
                <SettingRow
                  label="Bot Token"
                  control={
                    <Input
                      type="password"
                      value={social.discord_bot_token}
                      onChange={async (e) => {
                        const v = e.target.value
                        setSocial((s) => ({ ...s, discord_bot_token: v }))
                        try {
                          await setConfig("social.discord", "bot_token", v)
                        } catch (err) {
                          console.error("保存配置失败", err)
                        }
                      }}
                      placeholder="MTE4..."
                      className={inputCls}
                    />
                  }
                />
                <SettingRow
                  label="Channel ID"
                  control={
                    <Input
                      value={social.discord_channel_id}
                      onChange={async (e) => {
                        const v = e.target.value
                        setSocial((s) => ({ ...s, discord_channel_id: v }))
                        try {
                          await setConfig("social.discord", "channel_id", v)
                        } catch (err) {
                          console.error("保存配置失败", err)
                        }
                      }}
                      placeholder="123456789012345678"
                      className={inputCls}
                    />
                  }
                />
              </SettingsSection>
            </>
          )}

          {activeTab === "mcp" && (
            <div className="space-y-8">
              {mcpErrors.length > 0 && (
                <div className="border-warning/30 bg-warning/10 rounded-lg border px-3.5 py-3">
                  <div className="flex items-start gap-2">
                    <AlertTriangle className="text-warning mt-0.5 size-3.5 shrink-0" />
                    <div className="min-w-0">
                      <p className="text-warning text-caption font-medium">
                        以下 MCP 配置无法加载，已跳过
                      </p>
                      <ul className="text-secondary mt-1 space-y-0.5">
                        {mcpErrors.map((error, i) => (
                          <li
                            key={`${i}-${error}`}
                            className="font-number text-caption break-words"
                          >
                            {error}
                          </li>
                        ))}
                      </ul>
                    </div>
                  </div>
                </div>
              )}

              <section>
                <div className="mb-3 flex flex-wrap items-end justify-between gap-3">
                  <div className="flex items-baseline gap-2">
                    <h2 className="text-primary text-body font-semibold">已安装</h2>
                    <span className="text-tertiary font-number text-caption">
                      {mcpQuery.isPending
                        ? "…"
                        : mcpNeedle
                          ? `${visibleServers.length} / ${servers.length}`
                          : servers.length}
                    </span>
                  </div>
                  {servers.length > 0 && (
                    <InputGroup className="bg-surface h-8 w-full sm:w-64">
                      <InputGroupAddon>
                        <Search className="size-3.5" />
                      </InputGroupAddon>
                      <InputGroupInput
                        value={mcpSearch}
                        onChange={(e) => setMcpSearch(e.target.value)}
                        placeholder="搜索名称、地址或传输方式"
                        aria-label="搜索 MCP 服务器"
                      />
                    </InputGroup>
                  )}
                </div>

                {mcpQuery.isPending ? (
                  <div className="space-y-2.5">
                    {Array.from({ length: 2 }).map((_, i) => (
                      <div
                        key={i}
                        className="bg-surface border-hairline flex items-start gap-3 rounded-lg border p-4"
                      >
                        <Skeleton className="size-9 shrink-0 rounded-lg" />
                        <div className="flex-1 space-y-2">
                          <Skeleton className="h-4 w-32" />
                          <Skeleton className="h-3 w-2/3" />
                        </div>
                      </div>
                    ))}
                  </div>
                ) : mcpQuery.isError ? (
                  <div className="bg-surface border-hairline rounded-lg border">
                    <DataError
                      title="无法加载 MCP 服务器列表"
                      onRetry={() => void mcpQuery.refetch()}
                    />
                  </div>
                ) : servers.length === 0 ? (
                  <div className="bg-surface border-hairline rounded-lg border">
                    <DataEmpty
                      icon={<Server className="size-4" />}
                      title="还没有 MCP 服务器"
                      description="连接外部工具后，Agent 可以在会话中调用它们。"
                      action={
                        <Button size="sm" onClick={openNewServer}>
                          <Plus className="size-3.5" />
                          添加服务器
                        </Button>
                      }
                    />
                  </div>
                ) : visibleServers.length === 0 ? (
                  <div className="bg-surface border-hairline rounded-lg border">
                    <DataEmpty
                      size="compact"
                      title="没有匹配的服务器"
                      action={
                        <Button size="xs" variant="ghost" onClick={() => setMcpSearch("")}>
                          清除搜索
                        </Button>
                      }
                    />
                  </div>
                ) : (
                  <div className="space-y-2.5">
                    {visibleServers.map((s) => (
                      <McpServerCard
                        key={s.name}
                        server={s}
                        onToggle={() => toggleMcp.mutateAsync(s.name).then(() => undefined)}
                        onDelete={() => deleteMcp.mutateAsync(s.name).then(() => undefined)}
                        onTest={() => testMcp.mutateAsync(s.name)}
                        onEdit={() => {
                          setEditingServer({
                            name: s.name,
                            enabled: s.enabled,
                            transport: s.transport,
                            // codemode 与 deferred 等价，统一成 deferred。
                            exposure: s.exposure === "codemode" ? "deferred" : s.exposure,
                          })
                          setEditingOriginalName(s.name)
                          setShowNewForm(true)
                        }}
                      />
                    ))}
                  </div>
                )}
              </section>

              {(servers.length === 0 || mcpSearch.trim() === "") && (
                <section>
                  <div className="mb-3 flex flex-wrap items-end justify-between gap-3">
                    <h2 className="text-primary text-body font-semibold">快速开始</h2>
                    <p className="text-tertiary text-caption">选择一种传输方式，填入命令或 URL</p>
                  </div>
                  <McpTemplateGrid onUse={openTemplate} />
                </section>
              )}

              <div className="bg-surface border-hairline text-tertiary text-caption flex items-start gap-2 rounded-lg border px-3.5 py-3">
                <Info className="mt-0.5 size-3.5 shrink-0" />
                <p className="leading-5">
                  新增与修改写入 pi-rs 的全局{" "}
                  <code className="text-secondary font-number">$PI_RS_HOME/agent/mcp.json</code>
                  ，对之后新建的会话生效；项目级{" "}
                  <code className="text-secondary font-number">{"{cwd}"}/.pi-rs/mcp.json</code>{" "}
                  的同名条目会覆盖全局，需直接编辑该文件。
                </p>
              </div>
            </div>
          )}

          {activeTab === "cache" && (
            <>
              <SettingsSection title="临时缓存">
                <SettingRow
                  label="行情接口缓存"
                  hint="内存缓存，重启后自动清空"
                  control={
                    <span className="text-primary font-number text-caption">
                      {cacheLoading && !cacheStats
                        ? "统计中…"
                        : cacheStats
                          ? `${cacheStats.httpCache.entries} 条 · ${formatFileSize(cacheStats.httpCache.bytes)}`
                          : "—"}
                    </span>
                  }
                />
                <SettingRow
                  label="附件缓存"
                  hint={cacheStats?.attachments.path ?? "目录尚未创建"}
                  control={
                    <span className="text-primary font-number text-caption">
                      {cacheStats
                        ? `${cacheStats.attachments.files} 个 · ${formatFileSize(cacheStats.attachments.bytes)}`
                        : "—"}
                    </span>
                  }
                />
                <SettingRow
                  label="临时文件"
                  hint={cacheStats?.temp.path ?? "目录尚未创建"}
                  control={
                    <span className="text-primary font-number text-caption">
                      {cacheStats
                        ? `${cacheStats.temp.files} 个 · ${formatFileSize(cacheStats.temp.bytes)}`
                        : "—"}
                    </span>
                  }
                />
                <SettingRow
                  label="图片缓存"
                  hint={cacheStats?.images.path ?? "目录尚未创建"}
                  control={
                    <span className="text-primary font-number text-caption">
                      {cacheStats
                        ? `${cacheStats.images.files} 个 · ${formatFileSize(cacheStats.images.bytes)}`
                        : "—"}
                    </span>
                  }
                />
                <SettingRow
                  label="合计"
                  control={
                    <span className="text-primary font-number text-caption">
                      {cacheStats ? formatFileSize(cacheStats.totalBytes) : "—"}
                    </span>
                  }
                />
              </SettingsSection>

              <SettingsSection title="清理">
                <SettingRow
                  label="清除缓存"
                  hint="只删除上面这些可重新生成的临时数据；会话记录、角色与模拟盘数据不受影响。"
                  control={
                    <div className="flex items-center gap-1.5">
                      <Button
                        variant="ghost"
                        size="sm"
                        onClick={() => void loadCacheStats()}
                        disabled={cacheLoading}
                      >
                        <RefreshCw className={cacheLoading ? "animate-spin" : undefined} />
                        重新统计
                      </Button>
                      <Button
                        variant="destructive"
                        size="sm"
                        onClick={() => {
                          setClearResult(null)
                          setConfirmClear(true)
                        }}
                        disabled={cacheClearing}
                      >
                        <Trash2 />
                        清除缓存
                      </Button>
                    </div>
                  }
                />
                <SettingRow
                  label="上次清理"
                  hint="记录写在数据根，重启后仍在"
                  control={
                    <span className="text-primary font-number text-caption">
                      {cacheStats?.lastClearedAt
                        ? `${formatRelativeTime(new Date(cacheStats.lastClearedAt).toISOString())} · 释放 ${formatFileSize(cacheStats.lastFreedBytes)}`
                        : "从未清理"}
                    </span>
                  }
                />
                {clearResult && (
                  <p className="text-secondary text-caption py-3 leading-5">
                    已释放 {formatFileSize(clearResult.freedBytes)}（内存缓存{" "}
                    {clearResult.httpCacheEntries} 条、文件 {clearResult.removedFiles} 个）。
                    {clearResult.errors.length > 0
                      ? ` 部分条目未能删除：${clearResult.errors.join("；")}`
                      : ""}
                  </p>
                )}
                {cacheError && <p className="text-danger text-caption py-3">{cacheError}</p>}
              </SettingsSection>

              <Dialog open={confirmClear} onOpenChange={setConfirmClear}>
                <DialogContent className="sm:max-w-sm">
                  <DialogHeader className="pr-8">
                    <DialogTitle>清除临时缓存？</DialogTitle>
                    <DialogDescription>
                      将删除行情接口缓存、附件落盘缓存、临时文件与历史图片缓存，共{" "}
                      {cacheStats ? formatFileSize(cacheStats.totalBytes) : "—"}
                      。会话记录、角色与模拟盘数据不会被删除。
                    </DialogDescription>
                  </DialogHeader>
                  <div className="mt-4 flex justify-end gap-2">
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={() => setConfirmClear(false)}
                      disabled={cacheClearing}
                    >
                      取消
                    </Button>
                    <Button
                      variant="destructive"
                      size="sm"
                      onClick={() => void clearCache()}
                      disabled={cacheClearing}
                    >
                      {cacheClearing ? "清理中…" : "确认清除"}
                    </Button>
                  </div>
                </DialogContent>
              </Dialog>
            </>
          )}

          {activeTab === "about" && (
            <>
              <SettingsSection title="应用信息">
                {aboutRows.map(([label, value]) => (
                  <div key={label} className="flex items-center justify-between py-3">
                    <span className="text-secondary text-body">{label}</span>
                    <span className="text-primary font-number text-caption">{value}</span>
                  </div>
                ))}
              </SettingsSection>
            </>
          )}
        </div>
      </div>
    </div>
  )
}
