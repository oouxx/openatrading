import { useMemo, useState } from "react"
import { Input } from "@/components/ui/input"
import { Button } from "@/components/ui/button"
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarTrigger,
} from "@/components/ui/sidebar"
import { Search, Plus, Settings, Users, Star, Trash2 } from "lucide-react"
import { useAppMode } from "@/contexts/useAppMode"
import type { ChatSession } from "@/hooks/useChatThreads"
import { paneKinds, useActiveLayout } from "@/stores/layoutStore"
import { cn } from "@/lib/utils"
import { filterSessions } from "@/lib/session-filter"
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog"

interface ConversationSidebarProps {
  threads: ChatSession[]
  /** 会话列表拉取失败的原因；有值时不能显示成「还没有会话」。 */
  threadsError?: string | null
  onRetryThreads?: () => void
  activeThreadId: string | null
  onSelectThread: (id: string) => void
  onNewThread: () => void
  onDeleteThread: (id: string) => void
}

const WORKSPACE_NAV = [
  { mode: "roles", label: "模拟盘", icon: Users },
  { mode: "watchlist", label: "自选", icon: Star },
] as const

export default function ConversationSidebar({
  threads,
  threadsError,
  onRetryThreads,
  activeThreadId,
  onSelectThread,
  onNewThread,
  onDeleteThread,
}: ConversationSidebarProps) {
  const { mode, setMode } = useAppMode()
  const activeLayout = useActiveLayout()
  const [search, setSearch] = useState("")
  // 删除会话会同时删掉会话文件和附件，且无法恢复：先确认再删。
  const [pendingDelete, setPendingDelete] = useState<ChatSession | null>(null)

  // 布局里已经摆了模拟盘/自选的列，侧栏再留一份入口就是同一块屏幕上两个入口指向
  // 同一份内容——点下去还会把工作区顶掉。按当前布局的列内容动态收起。
  const workspaceNav = useMemo(() => {
    const kinds = paneKinds(activeLayout.root)
    return WORKSPACE_NAV.filter(
      (item) =>
        !(item.mode === "roles" || item.mode === "watchlist") ||
        !kinds.has(item.mode as "roles" | "watchlist")
    )
  }, [activeLayout])

  const filteredThreads = useMemo(() => filterSessions(threads, search), [threads, search])

  return (
    <Sidebar collapsible="icon">
      <SidebarHeader className="gap-2 px-3 pt-3 pb-1 group-data-[collapsible=icon]:px-1.5 group-data-[collapsible=icon]:pt-2">
        <div className="text-primary flex h-8 items-center gap-2.5 px-1 group-data-[collapsible=icon]:justify-center group-data-[collapsible=icon]:gap-0 group-data-[collapsible=icon]:px-0">
          {/* 折叠态 48px 只放得下一个控件：品牌图标让位给折叠按钮 */}
          <img
            src="/app-icon.png"
            alt=""
            className="size-5 shrink-0 rounded-sm group-data-[collapsible=icon]:hidden"
          />
          <span className="text-body truncate font-semibold tracking-tight group-data-[collapsible=icon]:hidden">
            openatrading
          </span>
          {/* 折叠按钮跟着侧栏自己走：工作区的每一格（包括对话）都不再自带这条工具条 */}
          <SidebarTrigger className="text-tertiary hover:text-primary ml-auto group-data-[collapsible=icon]:mx-auto group-data-[collapsible=icon]:shrink-0" />
        </div>

        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton
              onClick={onNewThread}
              tooltip="新建会话"
              className="border-hairline bg-surface hover:bg-hover hover:border-secondary/25 h-9 rounded-md border transition-colors group-data-[collapsible=icon]:size-8 group-data-[collapsible=icon]:justify-center group-data-[collapsible=icon]:border-0 group-data-[collapsible=icon]:bg-transparent group-data-[collapsible=icon]:p-0"
            >
              <Plus className="text-brand" />
              <span className="text-primary font-medium group-data-[collapsible=icon]:hidden">
                新建会话
              </span>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarHeader>

      <SidebarContent>
        {/* 布局里已经摆了模拟盘/自选时这一组会被清空，空分组连标题一起收掉 */}
        {workspaceNav.length > 0 && (
          <SidebarGroup className="pt-3 pb-1">
            <SidebarGroupLabel className="text-tertiary text-micro mb-1 px-2 font-medium group-data-[collapsible=icon]:hidden">
              工作台
            </SidebarGroupLabel>
            <SidebarMenu>
              {workspaceNav.map((item) => {
                const Icon = item.icon
                const active = mode === item.mode
                return (
                  <SidebarMenuItem key={item.mode}>
                    <SidebarMenuButton
                      onClick={() => setMode(active ? "chat" : item.mode)}
                      isActive={active}
                      tooltip={item.label}
                      className={cn(
                        "text-secondary hover:text-primary h-9",
                        "data-[active=true]:text-primary data-[active=true]:font-medium"
                      )}
                    >
                      <Icon className={active ? "text-brand" : undefined} />
                      <span className="group-data-[collapsible=icon]:hidden">{item.label}</span>
                    </SidebarMenuButton>
                  </SidebarMenuItem>
                )
              })}
            </SidebarMenu>
          </SidebarGroup>
        )}

        <SidebarGroup className="min-h-0 flex-1 pt-4 group-data-[collapsible=icon]:hidden">
          <SidebarGroupLabel className="text-tertiary text-micro mb-1 px-2 font-medium">
            会话
          </SidebarGroupLabel>

          <div className="px-0 pb-2 group-data-[collapsible=icon]:hidden">
            <div className="relative">
              <Search className="text-tertiary pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2" />
              <Input
                placeholder="搜索会话…"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                className="text-caption h-8 rounded-md pl-8"
              />
            </div>
          </div>

          <SidebarMenu>
            {threadsError && threads.length === 0 ? (
              <div className="px-2 py-6 text-center group-data-[collapsible=icon]:hidden">
                <p className="text-danger text-caption">会话列表加载失败</p>
                <p className="text-tertiary text-caption mt-1 break-words">{threadsError}</p>
                {onRetryThreads && (
                  <Button
                    variant="outline"
                    size="xs"
                    className="mt-2"
                    onClick={() => onRetryThreads()}
                  >
                    重试
                  </Button>
                )}
              </div>
            ) : filteredThreads.length === 0 ? (
              <p className="text-tertiary text-caption px-2 py-6 text-center leading-relaxed group-data-[collapsible=icon]:hidden">
                {search.trim() ? "没有匹配的会话" : "还没有会话"}
              </p>
            ) : (
              filteredThreads.map((t) => (
                <SidebarMenuItem key={t.id} className="group/item">
                  <SidebarMenuButton
                    isActive={activeThreadId === t.id}
                    onClick={() => {
                      setMode("chat")
                      onSelectThread(t.id)
                    }}
                    tooltip={t.name || t.first_message || t.id}
                    className={cn(
                      "text-secondary hover:text-primary h-9",
                      "data-[active=true]:bg-hover data-[active=true]:text-primary data-[active=true]:font-medium"
                    )}
                  >
                    <span className="truncate">{t.name || t.first_message || t.id}</span>
                  </SidebarMenuButton>
                  <Button
                    variant="ghost"
                    size="icon-xs"
                    className="text-tertiary hover:text-danger absolute top-1/2 right-1.5 z-10 -translate-y-1/2 opacity-0 transition-opacity group-focus-within/item:opacity-100 group-hover/item:opacity-100 focus-visible:opacity-100"
                    onClick={(e) => {
                      e.stopPropagation()
                      setPendingDelete(t)
                    }}
                    title="删除"
                    aria-label={`删除会话 ${t.name || t.first_message || t.id}`}
                  >
                    <Trash2 />
                  </Button>
                </SidebarMenuItem>
              ))
            )}
          </SidebarMenu>
        </SidebarGroup>
      </SidebarContent>

      <Dialog
        open={pendingDelete !== null}
        onOpenChange={(open) => {
          if (!open) setPendingDelete(null)
        }}
      >
        <DialogContent className="sm:max-w-sm">
          <DialogHeader>
            <DialogTitle>
              删除会话
              {pendingDelete
                ? `「${pendingDelete.name || pendingDelete.first_message || pendingDelete.id}」`
                : ""}
            </DialogTitle>
            <DialogDescription className="sr-only">确认删除会话及其附件</DialogDescription>
          </DialogHeader>
          <p className="text-body text-secondary">
            会话消息与附件都会被删除，历史无法恢复。
          </p>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setPendingDelete(null)}>
              取消
            </Button>
            <Button
              variant="destructive"
              onClick={() => {
                const id = pendingDelete?.id
                setPendingDelete(null)
                if (id) onDeleteThread(id)
              }}
            >
              删除
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <SidebarFooter className="border-hairline border-t px-3 py-2 group-data-[collapsible=icon]:px-1.5">
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton
              onClick={() => setMode(mode === "settings" ? "chat" : "settings")}
              isActive={mode === "settings"}
              tooltip="设置"
              className="text-secondary hover:text-primary data-[active=true]:text-primary h-9"
            >
              <Settings />
              <span className="group-data-[collapsible=icon]:hidden">设置</span>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarFooter>
    </Sidebar>
  )
}
