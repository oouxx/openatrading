#!/usr/bin/env bash
# 把 GPUI 桌面二进制打包成 macOS .app、DMG 与自动更新用的 .app.tar.gz。
#
# 用法：scripts/package-macos.sh <desktop 二进制路径> <版本号>
# 输出目录默认是仓库根目录下的 dist/，可用 DIST_DIR 覆盖。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BINARY="${1:?用法: package-macos.sh <desktop 二进制路径> <版本号>}"
VERSION="${2:?缺少版本号}"
DIST_DIR="${DIST_DIR:-${ROOT}/dist}"
ICON="${ROOT}/crates/desktop/icons/icon.icns"

if [[ ! -f "$BINARY" ]]; then
    echo "::error::找不到桌面二进制：$BINARY"
    exit 1
fi
if [[ ! -f "$ICON" ]]; then
    echo "::error::找不到应用图标：$ICON"
    exit 1
fi

mkdir -p "$DIST_DIR"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

APP="${WORK}/openatrading.app"
mkdir -p "${APP}/Contents/MacOS" "${APP}/Contents/Resources"
cp "$BINARY" "${APP}/Contents/MacOS/openatrading-desktop"
chmod +x "${APP}/Contents/MacOS/openatrading-desktop"
cp "$ICON" "${APP}/Contents/Resources/AppIcon.icns"

cat > "${APP}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>zh_CN</string>
    <key>CFBundleExecutable</key>
    <string>openatrading-desktop</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>com.openatrading.app</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>openatrading</string>
    <key>CFBundleDisplayName</key>
    <string>OpenATrading</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

echo "✍️  ad-hoc 签名 openatrading.app"
codesign --force --deep --sign - "$APP"
bash "${ROOT}/scripts/verify-macos-signature.sh" "$APP"

echo "📦 生成自动更新包"
COPYFILE_DISABLE=1 tar -czf "${DIST_DIR}/openatrading-darwin-aarch64.app.tar.gz" \
    -C "$WORK" openatrading.app

echo "💿 生成 DMG"
DMG_ROOT="${WORK}/dmg"
mkdir -p "$DMG_ROOT"
cp -R "$APP" "$DMG_ROOT/openatrading.app"
ln -s /Applications "${DMG_ROOT}/Applications"

detach_stale_volumes() {
    for vol in /Volumes/openatrading*; do
        [[ -e "$vol" ]] || continue
        hdiutil detach -force "$vol" >/dev/null 2>&1 || true
    done
}

DMG="${DIST_DIR}/openatrading-darwin-aarch64.dmg"
detach_stale_volumes
created=false
for attempt in 1 2 3; do
    if hdiutil create -volname openatrading -srcfolder "$DMG_ROOT" -ov -format UDZO "$DMG"; then
        created=true
        break
    fi
    echo "::warning::hdiutil 第 ${attempt}/3 次失败，清理残留挂载后重试"
    detach_stale_volumes
    sleep 3
done
if [[ "$created" != true ]]; then
    echo "::error::DMG 创建失败：$DMG"
    exit 1
fi

ls -lh "${DIST_DIR}/openatrading-darwin-aarch64.dmg" \
    "${DIST_DIR}/openatrading-darwin-aarch64.app.tar.gz"
