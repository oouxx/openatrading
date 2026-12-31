-include .env
export
.PHONY: build run run-web watch-web test fmt lint check build-web run-desktop deploy deploy-gateway deploy-web clean help release release-patch release-minor release-major release-set version build-desktop

# ─── Debug ────────────────────────────────────────────

build:
	cargo build

run:
	cargo run -p openatrading-cli

doctor:
	cargo run -p openatrading-cli -- doctor

watch-web:
	@lsof -ti:8080 | xargs kill -9 2>/dev/null || true
	cargo watch -x "run -p openatrading-cli -- gateway run"

run-web:
	@lsof -ti:8080 | xargs kill -9 2>/dev/null || true
	@echo $(PI_RS_HOME)
	cargo run -p openatrading-cli -- gateway run

build-web:
	./scripts/build-web-wasm.sh --release

run-desktop:
	cargo run -p openatrading-desktop


# ─── Quality ──────────────────────────────────────────

test:
	cargo test -p openatrading-core -p openatrading-api

fmt:
	cargo fmt --all

lint:
	cargo clippy --workspace --all-targets --all-features -- -D warnings

check: fmt lint test
	@echo "✅ All checks passed"

# Clean build artifacts
clean:
	cargo clean

# ─── 本机安装（装当前工作区的桌面端，不走发版流程）────────────────
#
# 构建 GPUI 桌面端并打包，然后把 .app 复制到 /Applications/openatrading.app。
# 本地不会签名/公证：package-macos.sh 只做 ad-hoc 签名，更新包由发版流程生成。
CARGO ?= cargo
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
APP_PATH ?= /Applications/openatrading.app
BUNDLE_SRC := dist/openatrading-darwin-aarch64.app.tar.gz
SUDO := $(shell [ -w "/Applications" ] || echo sudo)

install:
	$(CARGO) build --release -p openatrading-desktop
	bash scripts/package-macos.sh target/release/openatrading-desktop "$(VERSION)"
	@if pgrep -f "/Applications/OpenATrading.app/Contents/MacOS" >/dev/null || pgrep -f "/Applications/openatrading.app/Contents/MacOS" >/dev/null; then \
		echo "→ 正在运行的 $(notdir $(APP_PATH)) 先退出"; \
		osascript -e 'quit app id "com.openatrading.app"' >/dev/null 2>&1 || true; \
		sleep 1; \
	fi
	rm -rf .install-app && mkdir -p .install-app
	tar -xzf "$(BUNDLE_SRC)" -C .install-app
	$(SUDO) rm -rf "$(APP_PATH)"
	$(SUDO) cp -R .install-app/openatrading.app "$(APP_PATH)"
	rm -rf .install-app
	@/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$(APP_PATH)/Contents/Info.plist" | sed 's/^/  /'
	@printf "  git: %s\n" "$$(git rev-parse --short HEAD 2>/dev/null || echo unknown)"
	@echo "✓ 已安装到 $(APP_PATH)"

# 卸掉桌面端和（如果还在的）CLI 二进制
uninstall:
	$(SUDO) rm -rf "$(APP_PATH)"
	$(SUDO) rm -f /usr/local/bin/openatrading
	@echo "✓ 已移除 $(APP_PATH) 与 /usr/local/bin/openatrading"

# ─── Deploy ──────────────────────────────────────────

# 部署已改为 GitHub Actions：build 在托管 runner 出镜像，self-hosted runner 只 pull+up。
# 这些 target 只是触发 workflow（需要 gh CLI 且已 gh auth login）。
deploy:
	@echo "🚀 Triggering deploy: all (gateway + nginx + akshare-mcp)..."
	@gh workflow run deploy.yml -f service=all
	@gh run list -w Deploy -L 1

deploy-gateway:
	@echo "🚀 Triggering deploy: gateway..."
	@gh workflow run deploy.yml -f service=gateway
	@gh run list -w Deploy -L 1

deploy-web:
	@echo "🚀 Triggering deploy: gateway + nginx frontend..."
	@gh workflow run deploy.yml -f service=web
	@gh run list -w Deploy -L 1

# ─── Release ──────────────────────────────────────────

version:
	@echo "Current: $$(grep '^version' Cargo.toml | head -1 | sed 's/.*= *\"\(.*\)\"/\1/')"

release-patch: check _bump-patch _release
release-minor: check _bump-minor _release
release-major: check _bump-major _release
release-set: check _bump-set _release
release: check _release

_bump-patch:
	@v=$$(grep '^version' Cargo.toml | head -1 | sed 's/.*= *"\(.*\)"/\1/'); \
	IFS='.' read -r major minor patch <<< "$$v"; \
	new="$${major}.$${minor}.$$((patch + 1))"; \
	echo "⬆  $$v → $$new (patch)"; \
	$(call _set_version,$$new)

_bump-minor:
	@v=$$(grep '^version' Cargo.toml | head -1 | sed 's/.*= *"\(.*\)"/\1/'); \
	IFS='.' read -r major minor patch <<< "$$v"; \
	new="$${major}.$$((minor + 1)).0"; \
	echo "⬆  $$v → $$new (minor)"; \
	$(call _set_version,$$new)

_bump-major:
	@v=$$(grep '^version' Cargo.toml | head -1 | sed 's/.*= *"\(.*\)"/\1/'); \
	IFS='.' read -r major minor patch <<< "$$v"; \
	new="$$((major + 1)).0.0"; \
	echo "⬆  $$v → $$new (major)"; \
	$(call _set_version,$$new)

_bump-set:
	@if [ -z "$(VERSION)" ]; then echo "❌ 用法: make release-set VERSION=0.6.0"; exit 1; fi
	@v=$$(grep '^version' Cargo.toml | head -1 | sed 's/.*= *"\(.*\)"/\1/'); \
	echo "⬆  $$v → $(VERSION) (set)"; \
	$(call _set_version,$(VERSION))

define _set_version
	new_ver="$(1)"; \
	sed -i '' '/^\[workspace\.package\]/,/^\[/{ s/^version = "[0-9][^"]*"/version = "'"$$new_ver"'"/; }' Cargo.toml; \
	echo "✓ version $$new_ver"
endef

# 发版只改工作区版本号，不重新解析第三方依赖。
# `cargo update --workspace` 只改 Cargo.lock 里工作区成员的版本号，其余依赖不动。
_release:
	@v=$$(grep '^version' Cargo.toml | head -1 | sed 's/.*= *"\(.*\)"/\1/'); \
	tag="v$$v"; \
	git tag -l "$$tag" | grep -q "$$tag" && { echo "❌ Tag $$tag 已存在"; exit 1; }; \
	echo "🚀 发版 $$tag"; \
	cargo update --workspace && \
	git add -A && git commit -m "release $$tag"; \
	git tag "$$tag"; \
	BRANCH=$$(git branch --show-current); \
	git push origin "$$BRANCH" --tags || { echo "❌ 推送失败：$$tag 已本地提交并打标，但未到远端"; exit 1; }; \
	echo "✅ 已推送 $$tag 到 $$BRANCH，等待 GitHub Actions 构建"


# ─── Desktop ─────────────────────────────────────────

build-desktop:
	cargo build --release -p openatrading-desktop

# ─── Help ────────────────────────────────────────────

help:
	@echo "Usage: make <target>"
	@echo ""
	@echo "Debug:"
	@echo "  build          dev build"
	@echo "  run            CLI run"
	@echo "  doctor         CLI doctor check"
	@echo "  run-web        Web server (gateway)"
	@echo "  watch-web      Web server with auto-reload"
	@echo "  build-web      build wasm web frontend"
	@echo "  run-desktop    GPUI desktop dev"
	@echo "  build-desktop  GPUI desktop release build"
	@echo ""
	@echo "Quality:"
	@echo "  test           cargo test (all crates)"
	@echo "  fmt            cargo fmt"
	@echo "  lint           cargo clippy"
	@echo "  check          fmt + lint + test"
	@echo ""
	@echo "Release:"
	@echo "  version        显示当前版本"
	@echo "  release-patch  发版 patch (0.1.0 -> 0.1.1)"
	@echo "  release-minor  发版 minor (0.1.0 -> 0.2.0)"
	@echo "  release-major  发版 major (0.1.0 -> 1.0.0)"
	@echo "  release-set    指定版本发版 (make release-set VERSION=0.6.0)"
	@echo "  release        用当前版本号发版 (不 bump)"
	@echo ""
	@echo "Deploy:"
	@echo "  deploy         deploy all (gateway + web)"
	@echo "  deploy-gateway deploy gateway only"
	@echo "  deploy-web     deploy gateway + nginx frontend"
	@echo ""
	@echo "Other:"
	@echo "  clean          cargo clean"
	@echo "  install        构建桌面端并装到 /Applications/openatrading.app"
	@echo "  uninstall      卸载桌面端（以及遗留的 /usr/local/bin CLI）"
