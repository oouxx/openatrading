#!/usr/bin/env bash
# 汇总各平台的更新包，生成静态更新清单 latest.json。
#
# 用法：generate-latest-json.sh <dist 目录> <版本号> <owner/repo>
#
# dist 目录里应包含各平台的更新包：
#   openatrading-darwin-aarch64.app.tar.gz   # macOS 只发 Apple Silicon
#   openatrading-linux-aarch64.tar.gz
#   openatrading-linux-x86_64.tar.gz
#   openatrading-windows-x86_64.zip
#
# 只列出实际存在的平台。
set -euo pipefail

DIST_DIR="${1:?用法: generate-latest-json.sh <dist> <version> <owner/repo>}"
VERSION="${2:?缺少版本号}"
REPO="${3:?缺少仓库（owner/repo）}"

if [[ ! -d "$DIST_DIR" ]]; then
    echo "::error::dist 目录不存在：${DIST_DIR}"
    exit 1
fi

TAG="v${VERSION}"
BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"
platforms='{}'

add_platform() {
    local key="$1"
    local file="$2"
    local path="${DIST_DIR}/${file}"

    if [[ ! -f "$path" ]]; then
        return 0
    fi

    platforms="$(jq \
        --arg key "$key" \
        --arg url "${BASE_URL}/${file}" \
        '.[$key] = {url: $url}' <<<"$platforms")"
    echo "  + ${key}"
}

# macOS 只发 Apple Silicon。
add_platform darwin-aarch64 openatrading-darwin-aarch64.app.tar.gz
add_platform linux-aarch64 openatrading-linux-aarch64.tar.gz
add_platform linux-x86_64 openatrading-linux-x86_64.tar.gz
add_platform windows-x86_64 openatrading-windows-x86_64.zip

if [[ "$(jq 'length' <<<"$platforms")" -eq 0 ]]; then
    echo "::error::dist 中没有找到任何可发布的更新包"
    exit 1
fi

jq -n \
    --arg version "$VERSION" \
    --arg notes "" \
    --arg pub_date "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    --argjson platforms "$platforms" \
    '{version: $version, notes: $notes, pub_date: $pub_date, platforms: $platforms}' \
    > "${DIST_DIR}/latest.json"

echo "已生成 ${DIST_DIR}/latest.json（${VERSION}）"
