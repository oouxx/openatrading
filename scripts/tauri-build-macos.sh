#!/usr/bin/env bash
# CI 专用：macOS 上 `tauri build` 的 DMG 打包偶发 `hdiutil: create failed -
# Resource busy`——上一个架构（aarch64 → x86_64 串行构建）留下的
# /Volumes/openatrading 没卸载干净，下一个 DMG 就创建不了。
#
# 这里失败后卸载残留卷再重试；target/ 已有编译产物，重试只重跑打包，很便宜。
#
# 用法：scripts/tauri-build-macos.sh <target-triple> [尝试次数]
set -uo pipefail

target="${1:?用法: $0 <target-triple> [尝试次数]}"
attempts="${2:-3}"

detach_stale_volumes() {
  for vol in /Volumes/openatrading*; do
    [ -e "$vol" ] || continue
    echo "卸载残留 DMG 卷：$vol"
    hdiutil detach -force "$vol" >/dev/null 2>&1 || true
  done
}

detach_stale_volumes
for attempt in $(seq 1 "$attempts"); do
  if bunx @tauri-apps/cli@^2 build --target "$target"; then
    exit 0
  fi
  echo "::warning::tauri build ($target) 第 ${attempt}/${attempts} 次失败，清理残留 DMG 挂载后重试"
  detach_stale_volumes
  sleep 5
done

echo "::error::tauri build ($target) 重试 ${attempts} 次仍失败"
exit 1
