#!/bin/bash
set -e

INSTALL_DIR="${INSTALL_DIR:-/usr/local/bin}"
RELEASES_LATEST="https://github.com/oouxx/openatrading/releases/latest"

# ── Usage ─────────────────────────────────────────────────

usage() {
  echo "Usage:"
  echo "  ./install.sh              安装 openatrading CLI"
  echo "  ./install.sh --desktop    下载桌面客户端 (GPUI)"
  echo "  ./install.sh --uninstall  卸载 openatrading"
  echo ""
  echo "环境变量:"
  echo "  DL_SERVER   自建下载服务器根地址（可选，例: https://dl.example.com）"
  echo "              不设置时 CLI 走 GitHub Releases"
  echo "  INSTALL_DIR CLI 安装目录 (默认: /usr/local/bin)"
  exit 0
}

MODE="cli"
case "${1:-}" in
  --desktop|-d)   MODE="desktop" ;;
  --uninstall|-u) MODE="uninstall" ;;
  --help|-h)      usage ;;
esac

# ── 下载基地址 ────────────────────────────────────────────
# CLI 与桌面端产物都使用固定文件名，可直接拼 GitHub Releases latest/download URL。
if [ -n "${DL_SERVER:-}" ]; then
  DL_BASE="${DL_SERVER%/}/downloads"
else
  DL_BASE="${RELEASES_LATEST}/download"
  [ "$MODE" = "uninstall" ] || echo "⬇ 未指定 DL_SERVER，从 GitHub Releases 下载"
fi

# ── Detect platform ────────────────────────────────────

UNAME_S=$(uname -s)
UNAME_M=$(uname -m)

detect_arch() {
  case "$UNAME_M" in
    x86_64|amd64)  echo "x86_64" ;;
    aarch64|arm64) echo "aarch64" ;;
    *)             echo "unsupported" ;;
  esac
}

ARCH=$(detect_arch)
if [ "$ARCH" = "unsupported" ]; then
  echo "❌ 不支持的架构: $UNAME_M"
  exit 1
fi

# ── Helpers ───────────────────────────────────────────────

download_file() {
  local filename="$1"
  local out="$2"
  local url="${DL_BASE}/${filename}"
  echo "⬇ 正在下载 ${filename}..."
  local http_code
  http_code=$(curl -fsSL -w "%{http_code}" -o "$out" "$url")
  if [ "$http_code" != "200" ]; then
    echo "❌ 下载失败 (HTTP $http_code): $filename"
    echo "   URL: $url"
    rm -f "$out"
    return 1
  fi
}

try_download() {
  local filename="$1"
  local out="$2"
  if ! download_file "$filename" "$out"; then
    return 1
  fi
  if [ ! -s "$out" ]; then
    echo "❌ 下载文件为空: $filename"
    rm -f "$out"
    return 1
  fi
  return 0
}

# ── Uninstall ─────────────────────────────────────────────

if [ "$MODE" = "uninstall" ]; then
  echo "🗑  正在卸载 openatrading..."

  if command -v systemctl &>/dev/null; then
    echo "  停止 systemd 服务..."
    systemctl --user stop openatrading 2>/dev/null || true
    systemctl --user disable openatrading 2>/dev/null || true
    rm -f "$HOME/.config/systemd/user/openatrading.service"
    systemctl --user daemon-reload 2>/dev/null || true
  fi

  if [ -f "$INSTALL_DIR/openatrading" ]; then
    if [ -w "$INSTALL_DIR" ]; then
      rm -f "$INSTALL_DIR/openatrading"
    else
      sudo rm -f "$INSTALL_DIR/openatrading"
    fi
    echo "  ✓ 已移除 $INSTALL_DIR/openatrading"
  fi

  if [ -d "$HOME/.atrading" ]; then
    read -rp "  是否删除用户配置 $HOME/.atrading ? [y/N] " yn
    case "$yn" in
      [yY]|[yY][eE][sS]) rm -rf "$HOME/.atrading"; echo "  ✓ 已删除 $HOME/.atrading" ;;
      *) echo "  跳过" ;;
    esac
  fi

  echo ""
  echo "✅ openatrading 已卸载"
  exit 0
fi

# ── Desktop install ───────────────────────────────────────

if [ "$MODE" = "desktop" ]; then
  TMP_DIR=$(mktemp -d)
  trap 'rm -rf "$TMP_DIR"' EXIT

  if [ "$UNAME_S" = "Darwin" ]; then
    if [ "$ARCH" != "aarch64" ]; then
      echo "❌ macOS 桌面端仅支持 Apple Silicon（arm64）"
      echo "   Intel Mac 自 v0.29 起不再发布；旧版本见 ${RELEASES_LATEST}"
      exit 1
    fi
    ASSET_NAME="openatrading-darwin-aarch64.dmg"

    if ! try_download "$ASSET_NAME" "$TMP_DIR/$ASSET_NAME"; then
      echo ""
      echo "❌ 未找到 macOS 桌面客户端 (${ARCH})"
      echo "   请访问 ${RELEASES_LATEST} 查看可用版本"
      exit 1
    fi

    echo "📦 挂载 DMG..."
    MOUNT_DIR="$TMP_DIR/mnt"
    mkdir -p "$MOUNT_DIR"
    hdiutil attach "$TMP_DIR/$ASSET_NAME" -nobrowse -mountpoint "$MOUNT_DIR" -quiet

    echo "📦 安装到 /Applications..."
    APP_SRC="$MOUNT_DIR/openatrading.app"
    [ -d "$APP_SRC" ] || APP_SRC=$(find "$MOUNT_DIR" -maxdepth 1 -name '*.app' -print -quit)
    if [ -n "$APP_SRC" ] && [ -d "$APP_SRC" ]; then
      if [ -w /Applications ]; then
        rm -rf "/Applications/openatrading.app"
        cp -R "$APP_SRC" "/Applications/openatrading.app"
      else
        sudo rm -rf "/Applications/openatrading.app"
        sudo cp -R "$APP_SRC" "/Applications/openatrading.app"
      fi
      xattr -dr com.apple.quarantine "/Applications/openatrading.app" 2>/dev/null || true
    else
      echo "❌ DMG 中未找到 openatrading.app"
      hdiutil detach "$MOUNT_DIR" -quiet 2>/dev/null || true
      exit 1
    fi
    hdiutil detach "$MOUNT_DIR" -quiet 2>/dev/null || true

    echo ""
    echo "✅ 桌面客户端已安装到 /Applications/openatrading.app"

  elif [ "$UNAME_S" = "Linux" ]; then
    if [ "$ARCH" != "x86_64" ]; then
      echo "❌ Linux 桌面端目前仅支持 x86_64"
      echo "   当前架构: ${ARCH}"
      exit 1
    fi
    ASSET_NAME="openatrading-linux-x86_64.tar.gz"
    if ! try_download "$ASSET_NAME" "$TMP_DIR/$ASSET_NAME"; then
      echo ""
      echo "❌ 未找到 Linux 桌面客户端 (${ARCH})"
      echo "   请访问 ${RELEASES_LATEST} 查看可用版本"
      exit 1
    fi
    tar -xzf "$TMP_DIR/$ASSET_NAME" -C "$TMP_DIR"
    BIN_PATH=$(find "$TMP_DIR" -type f -name 'openatrading-desktop' -print -quit)
    if [ -z "$BIN_PATH" ]; then
      echo "❌ 更新包中未找到 openatrading-desktop"
      exit 1
    fi
    mkdir -p "$HOME/.local/bin"
    install -m 755 "$BIN_PATH" "$HOME/.local/bin/openatrading-desktop"
    echo ""
    echo "✅ 桌面客户端已安装到 ~/.local/bin/openatrading-desktop"
    case ":$PATH:" in
      *":$HOME/.local/bin:"*) ;;
      *) echo "   请将 ~/.local/bin 加入 PATH 后运行 openatrading-desktop" ;;
    esac

  elif [[ "$UNAME_S" == MINGW* ]] || [[ "$UNAME_S" == MSYS* ]] || [[ "$UNAME_S" == CYGWIN* ]]; then
    ASSET_NAME="openatrading-windows-x86_64.zip"
    if try_download "$ASSET_NAME" "$PWD/$ASSET_NAME"; then
      echo ""
      echo "✅ 已下载到 $PWD/$ASSET_NAME"
      echo "   解压后运行 openatrading-desktop.exe"
    else
      echo ""
      echo "❌ 未找到 Windows 桌面客户端"
      echo "   请访问 ${RELEASES_LATEST} 查看可用版本"
      exit 1
    fi
  else
    echo "❌ 不支持的操作系统: $UNAME_S"
    exit 1
  fi

  exit 0
fi

# ── CLI install ───────────────────────────────────────────

# gateway / CLI 只部署在 Linux 服务器上；macOS 用户安装桌面客户端即可。
if [ "$UNAME_S" = "Linux" ]; then
  if [ "$ARCH" != "x86_64" ]; then
    echo "❌ Linux CLI 目前仅支持 x86_64"
    echo "   当前架构: ${ARCH}"
    exit 1
  fi
  CLI_ASSET="openatrading-x86_64-unknown-linux-gnu"
else
  echo "❌ CLI 仅支持 Linux；macOS 请安装桌面客户端"
  exit 1
fi

TMP_DIR=$(mktemp -d)
trap 'rm -rf "$TMP_DIR"' EXIT

if ! try_download "$CLI_ASSET" "$TMP_DIR/openatrading"; then
  echo ""
  echo "❌ 未找到 CLI 二进制: $CLI_ASSET"
  echo "   请访问 ${RELEASES_LATEST} 查看可用版本"
  exit 1
fi

echo "📦 平台: $CLI_ASSET"

if [ -w "$INSTALL_DIR" ]; then
  mv "$TMP_DIR/openatrading" "$INSTALL_DIR/openatrading"
else
  sudo mv "$TMP_DIR/openatrading" "$INSTALL_DIR/openatrading"
fi
chmod +x "$INSTALL_DIR/openatrading"

echo ""
echo "✅ openatrading CLI 已安装到 $INSTALL_DIR/openatrading"

# ── Init config ────────────────────────────────────────

echo ""
echo "⚙  正在初始化配置..."
"$INSTALL_DIR/openatrading" init

# ── Install systemd service (Linux only) ──────────────

if [ "$UNAME_S" = "Linux" ] && command -v systemctl &>/dev/null; then
  echo ""
  echo "⚙  正在安装 systemd 服务..."
  "$INSTALL_DIR/openatrading" gateway install

  echo ""
  echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
  echo "✅ 安装完成"
  echo ""
  echo "   openatrading gateway status   # 查看服务状态"
  echo "   openatrading gateway stop     # 停止服务"
  echo "   journalctl --user -u openatrading -f  # 查看日志"
  echo ""
  echo "   卸载: ./install.sh --uninstall"
  echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
else
  echo ""
  echo "✅ 安装完成"
  echo ""
  echo "   openatrading gateway run      # 启动网关服务"
  echo "   卸载: ./install.sh --uninstall"
fi