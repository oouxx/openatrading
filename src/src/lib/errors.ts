/** 把 catch 到的未知错误转成可展示的文案。 */
export function errorText(error: unknown): string {
  if (error instanceof Error) return error.message
  return error ? String(error) : "未知错误"
}
