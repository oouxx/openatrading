#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

RELEASE_FLAG=""
BUILD_MODE="debug"
if [[ "${1:-}" == "--release" ]]; then
  RELEASE_FLAG="--release"
  BUILD_MODE="release"
fi

if ! command -v wasm-bindgen >/dev/null 2>&1; then
  echo "缺少 wasm-bindgen CLI，请先安装与 Cargo.lock 一致的版本：" >&2
  echo "  cargo install wasm-bindgen-cli --version 0.2.130" >&2
  exit 1
fi

echo "→ 编译 openatrading-desktop (wasm32)"
cargo rustc -p openatrading-desktop --lib --target wasm32-unknown-unknown $RELEASE_FLAG -- \
  -C link-arg=-zstack-size=8388608

WASM_PATH="target/wasm32-unknown-unknown/$BUILD_MODE/openatrading_desktop.wasm"
OUT_DIR="dist/web"
mkdir -p "$OUT_DIR/wasm" "$OUT_DIR/assets"
rm -f "$OUT_DIR/wasm"/*

echo "→ 生成 wasm-bindgen 绑定"
wasm-bindgen "$WASM_PATH" --out-dir "$OUT_DIR/wasm" --target web --no-typescript

cp crates/desktop/web/index.html "$OUT_DIR/index.html"
cp crates/desktop/web/app.js "$OUT_DIR/app.js"
API_BASE="${OPENATRADING_API_BASE_URL:-}"
API_BASE="${API_BASE%/}"
cat > "$OUT_DIR/config.js" <<EOF
window.__OPENATRADING_API_BASE__ = "${API_BASE}";
EOF

CARGO_HOME_DIR="${CARGO_HOME:-$HOME/.cargo}"
ICONS_DIR="$(find "$CARGO_HOME_DIR/registry/src" -maxdepth 5 -path '*/gpui-kit-assets-*/assets/icons' -type d 2>/dev/null | sort -V | tail -1 || true)"
if [[ -n "$ICONS_DIR" ]]; then
  rm -rf "$OUT_DIR/assets/icons"
  cp -R "$ICONS_DIR" "$OUT_DIR/assets/icons"
else
  echo "⚠ 未找到 gpui-kit-assets 图标目录，Web 图标将无法显示" >&2
fi

echo "✓ Web 产物已生成: $OUT_DIR"
