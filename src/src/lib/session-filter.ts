/** 会话列表搜索：按侧栏展示标题（name / first_message / id）匹配。 */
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
