import { getApiBaseUrl } from "@/stores/data"

export interface ImageSourceBlock {
  /** `blob:` / `data:` / `http(s)` / 以 `/` 开头的 API 地址。 */
  url?: string
  /** 内联 base64（历史接口的兜底）。 */
  data?: string
  mimeType?: string
}

/**
 * 图片块的 `src`：优先服务端 URL（`/api/images/<hash>`，按需请求并可长期缓存），
 * 落盘失败或乐观渲染（本地 blob）时回退到内联 base64。
 */
export function imageSrc(block: ImageSourceBlock): string {
  const url = block.url ?? ""
  if (url) {
    if (/^(https?:|data:|blob:)/.test(url)) return url
    return `${getApiBaseUrl()}${url}`
  }
  const data = block.data ?? ""
  if (!data) return ""
  return data.startsWith("data:") ? data : `data:${block.mimeType || "image/png"};base64,${data}`
}
