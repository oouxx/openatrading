/** 候选列表变化时保持高亮项有效，避免旧高亮失效导致 Enter 选不中。 */
export function keepValidSelection(current: string | null, values: string[]): string | null {
  if (current && values.includes(current)) return current
  return values[0] ?? null
}
