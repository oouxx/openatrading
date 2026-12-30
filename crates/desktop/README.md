# openatrading-desktop（GPUI Kit 桌面端 + wasm Web 前端）

基于 Rust + [`gpui-kit`](https://github.com/longbridge/gpui-kit) 的单一 UI 代码库：

- **native**：原生桌面客户端（不依赖系统 WebView），进程内启动本地 gateway（`127.0.0.1` 随机端口），UI 通过 HTTP / SSE / WebSocket 访问它；
- **wasm32**：同一套 GPUI UI 编译成 Web 前端，由服务端 gateway 在 `/app` 同源托管。

不再维护 React 前端，也不保留桌面端进程内直接调用数据层的第二套路径。

## 运行与构建

需要 Rust **1.100+**（`gpui-kit` 的 `gpui-macros` 在当前版本使用了较新的标准库能力）。

```bash
cargo run -p openatrading-desktop
cargo test -p openatrading-desktop

# Web wasm 前端（产物在仓库根 dist/web）
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130
make build-web
```

平台说明：

- **macOS**：发布物只提供 Apple Silicon（arm64）包；本地打包见下方「打包与发版」。
- **Linux**：构建需要 GTK3 / AppIndicator、xkbcommon、Wayland、XCB、Fontconfig 与 FreeType
  的开发包（完整 apt 列表见 [`.github/workflows/release.yml`](../../.github/workflows/release.yml)）。
- **Windows**：发布物为包含 `openatrading-desktop.exe` 的 zip 压缩包。

## 功能

- 工作台：按布局树渲染可拖拽分割的多面板工作区；面板支持任意拆分（左右 / 上下）、删除、切换内容、最大化 / 还原；看盘面板可跟随当前股票或固定标的；面板宽度本机持久化
- 布局管理：内置布局（复盘 / 记账）、新建空白布局、克隆内置布局并编辑、重命名、删除、恢复默认内容；导入 / 导出 JSON 支持粘贴、选择文件、复制与保存为文件；与 Web 共用 `workspace-layouts.json` 快照
- 布局快捷键：默认 ⌘1–9 切换布局，支持在设置里点击快捷键录制自定义组合（Esc 取消、Backspace 清除、可恢复默认）；⌘E 编辑当前布局、⌘S 完成编辑、⌘↵ 放大/还原当前面板、⌘, 打开设置（非 macOS 使用 Ctrl）
- 对话：会话列表（搜索 / 新建 / 删除）、虚拟滚动消息列表（Markdown、思考过程、工具调用卡片、系统提示、权限请求）、斜杠命令补全、停止生成、附件（文件选择 / 拖拽 / 粘贴图片）；支持活动时间线折叠与复制
- 行情：市场总览（涨跌家数 / 涨停跌停 / 炸板率 / 情绪温度 / 风险等级）与 11 个行情视图（强势股、晋级分析、板块排行与成分下钻、板块资金、个股排行、个股资金与详情、龙虎榜与席位详情、时间线、情绪筹码、资讯、行情回放）；各视图按周期自动轮询刷新，支持缓存数据与失败重试
- 个股详情：实时行情、K 线（分时 / 日 / 周 / 月，蜡烛 + 成交量副图 + MA5/10/20/30 + 十字光标图例，支持滚轮缩放与拖拽平移）、五档盘口、所属板块、主力资金；指数标的跳过盘口与交易入口
- 自选：实时行情列表、搜索添加、删除、排序与搜索、点击查看个股详情
- 模拟盘：角色切换 / 新建 / 重置 / 删除，账户概览、持仓（含可卖股数）、成交流水、平仓记录、区间收益曲线与日历、手动买卖下单（快捷仓位、可用资金 / 可卖数量校验、T+1 由后端校验）
- 设置：外观（浅色 / 深色主题）、布局与快捷键、Agent（默认模型 / 思考级别 / Provider API Key）、技能 CRUD、内置扩展开关与设置、通知（Telegram / Discord / 桌面端行为）、MCP 服务器管理（添加 / 编辑 / 启停 / 测试 / 删除）、缓存统计与清理、关于与应用更新
- 系统托盘与后台常驻：关闭窗口默认隐藏到系统托盘并保持进程运行（`[desktop].close_to_tray`，设置页可切换）；托盘左键唤回主窗口，右键菜单提供「显示主窗口 / 重启应用 / 退出」；点击 Dock 图标或系统通知也可唤回窗口
- 应用内更新：检查 GitHub Releases 的 `latest.json`，后台在启动约 4 秒后检查一次、此后每 6 小时检查一次；发现新版本自动下载并安装，完成后发送系统通知，可在设置或托盘重启应用。macOS 替换 `.app`，Linux 替换可执行文件，Windows 使用自带脚本替换 exe 并重启

## 代码结构

| 文件 | 职责 |
|------|------|
| `src/main.rs` | native 应用引导、主题初始化、主窗口与托盘 / 更新控制器启动 |
| `src/lib.rs` | 跨 native / wasm 的库入口与模块划分 |
| `src/backend.rs` | 唯一数据访问层：HTTP / SSE / WebSocket 客户端 + native 专属本地服务/更新 |
| `src/http.rs` | 跨端 HTTP 请求、multipart 上传与 SSE 读取 |
| `src/server.rs` | native 内嵌本地 gateway（`127.0.0.1:0`）与 AppState 启动 |
| `src/web.rs` | wasm 入口：WebPlatform 初始化、字体、`run_embedded` |
| `src/storage.rs` | 跨端本地存储：native 写 `~/.atrading` 文件，wasm 用 localStorage |
| `src/chat_model.rs` | 会话转写数据模型与事件 reducer |
| `src/chat_store.rs` | 会话状态中心（会话列表、流式订阅、发送 / 停止 / 删除、断线重连） |
| `src/layout.rs` | 工作区布局模型、预设、分割树编辑、快照持久化与导入导出 |
| `src/tray/` | native 托盘/后台常驻（wasm 为 no-op 适配） |
| `src/updater.rs` | native 更新清单检查、下载、平台安装 |
| `src/update_store/` | 更新状态机与后台自动更新调度（wasm 仅提示不支持） |
| `src/theme.rs` / `src/format.rs` / `src/prefs.rs` / `src/state.rs` | 暖灰极简主题、格式化、界面偏好、共享当前股票状态 |
| `src/ui/shell.rs` | 应用外壳与侧栏导航 |
| `src/ui/workspace.rs` | 工作台：按布局树渲染 `Resizable` 多面板、面板工具条与编辑操作 |
| `src/ui/chat.rs` | 对话页、活动时间线与工具调用卡片 |
| `src/ui/market.rs` | 市场总览与 11 个行情视图（含回放、晋级分析、龙虎榜等） |
| `src/ui/stock_detail.rs` | 个股详情、盘口、所属板块与下单面板 |
| `src/ui/kline_chart.rs` | 自绘 K 线 / 分时图 |
| `src/ui/watchlist.rs` | 自选页 |
| `src/ui/roles.rs` | 模拟盘、持仓 / 流水 / 区间收益 |
| `src/ui/settings.rs` | 设置页（外观、布局、Agent、技能、扩展、通知、MCP、缓存、关于） |
| `src/ui/common.rs` / `src/ui/streams.rs` | 通用展示辅助与行情 SSE payload 解析 |
| `updater.json` | 更新清单地址（编译时内嵌，默认指向 GitHub Releases `latest.json`） |
| `icons/` | 托盘图标 `64x64.png`、macOS `icon.icns` 与源 SVG `app-icon.svg` |

## 持久化

- native 的共享布局快照：`~/.atrading/workspace-layouts.json`
- native 桌面偏好：`~/.atrading/desktop-ui.json`（主题、上次模式）
- native 布局快捷键：`~/.atrading/desktop-layout-shortcuts.json`
- wasm 端上述 UI 偏好使用浏览器 `localStorage`；配置读写走 gateway HTTP API
- 桌面行为配置：`~/.atrading/config.toml` 的 `[desktop]`（`close_to_tray` / `mcp_server` / `telegram_bot`）

## 打包与发版

macOS 本地打包（生成 `.app`、DMG 与自动更新包到 `dist/`）：

```bash
VERSION=$(grep '^version' Cargo.toml | head -1 | sed -E 's/.*"([0-9.]+)".*/\1/')
cargo build --release -p openatrading-desktop
bash scripts/package-macos.sh target/release/openatrading-desktop "$VERSION"
```

GitHub Actions 的 [`.github/workflows/release.yml`](../../.github/workflows/release.yml) 会：

- 构建 Linux x86_64（桌面端 tar.gz）、macOS aarch64（`.app.tar.gz` + DMG）、Windows x86_64（zip）；CLI 由独立的 `release-cli.yml` 只构建 Linux x86_64；
- 用 `scripts/generate-latest-json.sh` 生成 `latest.json` 并发布到 GitHub Release；
- 将 macOS DMG 同步到 Homebrew tap 并更新 cask（需要 `TAP_GITHUB_TOKEN`）。

更新包只通过 HTTPS 下载，**不做额外签名校验**，因此不需要配置签名密钥。

## 说明

- 桌面端与 Web 端共用 `crates/desktop` 里的同一套 GPUI Kit 视图；平台差异只保留在 `backend` / `storage` / `tray` / `updater` 等平台适配层。
- 复用 gpui-kit 组件：TitleBar、StatusBar、Sidebar、Tabs、Table、List、Form/Field、GroupBox、DescriptionList、MessageScroller、Bubble、Attachment、Alert、Tag、Chart、Empty、ToggleGroup、Switch、Checkbox、Button/Input/Textarea、AlertDialog、Progress 等。
