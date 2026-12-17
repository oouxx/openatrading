/**
 * 会话列表的搜索过滤。
 *
 * 侧栏显示的标题是 `name || first_message || id`，搜索也必须按同一套文案匹配：
 * 以前只匹配 `name`，而绝大多数会话都没有单独命名（`name == null`），
 * 于是输入屏幕上看得见的标题永远搜不到。
 */
export interface SearchableSession {
  id: string
  name?: string | null
  first_message?: string | null
}

export function filterSessions<T extends SearchableSession>(threads: T[], query: string): T[] {
  const keyword = query.trim().toLowerCase()
  if (!keyword) return threads
  return threads.filter((thread) => {
    const title = thread.name || thread.first_message || thread.id
    return title.toLowerCase().includes(keyword)
  })
}
