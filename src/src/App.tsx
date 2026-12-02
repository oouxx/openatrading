import { lazy, Suspense } from "react"
import { MotionConfig } from "motion/react"
import { isTauri } from "@/lib/env"
import { Routes, Route, Navigate } from "react-router-dom"
import { AppModeProvider } from "@/contexts/AppModeProvider"
import { Skeleton } from "@/components/ui/skeleton"
import AppGate from "@/components/AppGate"

const AppShell = lazy(() => import("@/components/AppShell"))
const LandingPage = lazy(() => import("./LandingPage"))

function PageFallback() {
  return (
    <div className="bg-canvas flex min-h-screen items-center justify-center p-8">
      <Skeleton className="h-8 w-48" />
    </div>
  )
}

export default function App() {
  return (
    // `reducedMotion="user"`：系统开了「减少动态效果」时，Motion 只保留
    // 透明度过渡，跳过位移/缩放。和 styles/animations.css 的媒体查询是同一
    // 套开关——CSS 侧的过渡早就关了，JS 侧的动画（弹窗、淡入）不能漏。
    <MotionConfig reducedMotion="user">
      <AppModeProvider>
        <div className="bg-canvas min-h-screen">
          <Suspense fallback={<PageFallback />}>
            <Routes>
              {isTauri ? (
                <Route path="/" element={<AppShell />} />
              ) : (
                <>
                  <Route path="/" element={<LandingPage />} />
                  {/* `/app` 默认不暴露：带对的 `?secret=` 才渲染，否则回落地页。 */}
                  <Route
                    path="/app"
                    element={
                      <AppGate>
                        <AppShell />
                      </AppGate>
                    }
                  />
                </>
              )}
              <Route path="*" element={<Navigate to="/" replace />} />
            </Routes>
          </Suspense>
        </div>
      </AppModeProvider>
    </MotionConfig>
  )
}
