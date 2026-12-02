import { convertFileSrc } from "@tauri-apps/api/core"

import { isTauri } from "@/lib/env"
import { getApiBaseUrl } from "@/stores/data"

export interface ImageSourceBlock {
  /** 磁盘缓存里的绝对路径（桌面端 asset 协议）。 */
  path?: string
  /** `blob:` / `data:` / `http(s)` / 以 `/` 开头的 API 地址。 */
  url?: string
  /** 内联 base64（历史接口的兜底）。 */
  data?: string
  mimeType?: string
}

/**
 * 图片块的 `src`。双端各走各的：
 *
 * - **桌面端**：后端把图片落到磁盘缓存并回 `path`，这里用 Tauri asset 协议
 *   读文件，base64 不再进 webview 堆；
 * - **Web**：后端回 `/api/images/<hash>`，浏览器按需请求并可长期缓存；
 * - 落盘失败或乐观渲染（本地 blob）时回退到原 URL / 内联 base64。
 */
export function imageSrc(block: ImageSourceBlock): string {
  if (isTauri && block.path) {
    try {
      return convertFileSrc(block.path)
    } catch {
      // 路径不可转换时继续走下面的兜底
    }
  }
  const url = block.url ?? ""
  if (url) {
    if (/^(https?:|data:|blob:)/.test(url)) return url
    return `${getApiBaseUrl()}${url}`
  }
  const data = block.data ?? ""
  if (!data) return ""
  return data.startsWith("data:") ? data : `data:${block.mimeType || "image/png"};base64,${data}`
}
