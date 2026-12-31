#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export PATH="$CARGO_HOME/bin:$PATH"

if ! command -v rustup >/dev/null 2>&1; then
  echo "→ 安装 Rust 工具链"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --profile minimal --default-toolchain 1.100.1
  # shellcheck disable=SC1091
  source "$CARGO_HOME/env"
fi

rustup target add wasm32-unknown-unknown
if ! command -v wasm-bindgen >/dev/null 2>&1; then
  echo "→ 安装 wasm-bindgen-cli"
  cargo install wasm-bindgen-cli --version 0.2.130 --locked
fi

api_base="${OPENATRADING_API_BASE_URL:-}"
if [[ -z "$api_base" ]]; then
  echo "::error::缺少 OPENATRADING_API_BASE_URL：请在 Vercel 项目 Environment Variables 中配置为 https://你的-gateway域名，然后重新部署" >&2
  exit 1
fi
case "$api_base" in
  https://*) ;;
  *)
    echo "::error::OPENATRADING_API_BASE_URL 必须以 https:// 开头（当前: $api_base）" >&2
    exit 1
    ;;
esac

bash scripts/build-web-wasm.sh --release
