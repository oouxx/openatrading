# OpenATrading

A 股短线行情与舆情工作台。聚合选股宝、韭研公社、财联社等五个数据源，agent 在对话里做行情与舆情分析，模拟盘交易由你在 Web / 桌面端手动记账。

## Features

- 多源数据聚合：选股宝（涨停跌停/板块涨跌榜/大盘异动/K 线/分时）、东方财富（全市场个股涨跌排行/龙虎榜）、财联社电报、新浪集合竞价
- 多模态输入：图片经 pi-rs 归一化后作为图片块；非图片文件只把**绝对路径**交给 agent，由 pi-rs 内置的 `read` 工具按需分页读取（≤64KB 的 UTF-8 文本内联省一次往返）。文件附件不设字节上限
- 项目 Skill：韭研板块异动与市场情报由 agent 按需获取，动态 token 和浏览器侧凭证不进入 Rust 运行链路
- 模拟盘手动记账：在 Web / 桌面端按角色记录买卖，你填成交价与股数，系统只记账不撮合、不计手续费、按 T+1 限制当日买入的卖出，持仓按实时行情估值，并提供区间收益曲线与日历
- 原生桌面端（GPUI）：工作台、对话、行情、自选、模拟盘、系统托盘常驻与应用内自动更新；不依赖系统 WebView
- 定时自动化：内置 cron 调度器，盘中采集数据、推送财联社 A/B 级电报
- 多平台通知：Telegram / Discord / Slack / Lark 单向推送，双向对话仅 Telegram / Discord
- MCP 双向：作为客户端连接外部数据源，也作为 server 对外暴露行情工具

## Project Skills

仓库内置两个按需执行的韭研公社 Skill：

- `/skill:jiuyan-sector-movements`：盘中板块异动、题材轮动与资金主线
- `/skill:jiuyan-market-intelligence`：社区文章、热点股票与讨论情绪

Skill 的源文件放在 `.agents/skills`，可被 pi-rs 以及其他支持 Agent Skills 的工具直接读取。OpenATrading 只把标准路径交给 pi-rs，Skill 的发现、解析、系统提示注入和 `/skill:` 展开均由 pi-rs 完成。

Skill 在运行时自行处理 `timestamp/token` 和 `SESSION`，Rust Gateway 不再提供这两个模块的数据接口。动态 token 通常约 10 分钟失效，执行 Skill 时应按需刷新。

## Architecture

```
crates/
├── protocol/    跨 native / wasm 共享的轻量协议类型
├── api/         第三方数据源客户端（选股宝 / 韭研公社 / 财联社 / 东财 / 新浪）
├── core/        核心业务：配置、交易、记忆、角色、技能、自动化
├── extension/   行情工具扩展（注册进 pi-rs 扩展系统）
├── agent/       pi-rs 会话生命周期与事件协议
├── web/         Axum REST + SSE + WebSocket，同时托管 wasm 前端
├── channels/    通知渠道（Telegram / Discord / Slack / Lark）
├── desktop/     GPUI 原生桌面端 + wasm32 Web 前端（同一套 UI 代码）
└── cli/         CLI 入口与 gateway 生命周期
```

所有交付方式（CLI / Web / Desktop）都是对 `core` 的薄封装层。LLM 调用、会话管理、MCP 客户端、技能加载等能力复用 [pi-rs](https://github.com/oouxx/pi-rs)。

## Quick Start

### 安装

CLI 与服务端二进制从 [GitHub Releases](https://github.com/oouxx/openatrading/releases/latest) 分发。

一行安装（Linux）：

```bash
curl -fsSL https://raw.githubusercontent.com/oouxx/openatrading/main/install.sh | bash
```

不想走管道就先看脚本再执行（更稳妥）：

```bash
curl -fsSLO https://raw.githubusercontent.com/oouxx/openatrading/main/install.sh
less install.sh && bash install.sh

INSTALL_DIR=~/.local/bin bash install.sh   # 指定安装目录
```

脚本默认从 Releases 取对应平台的二进制；要改用自建镜像源时
`DL_SERVER=https://<your-domain> bash install.sh`。

也可以直接下载二进制放进 `PATH`：

| 平台 | 资产名 |
|------|--------|
| Linux x86_64 | `openatrading-x86_64-unknown-linux-gnu` |

macOS 不提供 CLI / gateway，桌面客户端见下方安装说明；Linux 预编译 CLI/桌面端目前仅支持 x86_64。

升级：`openatrading update`（同样走 Releases；`OPENATRADING_DL_SERVER` 可覆盖下载源）。

### 初始化

```bash
openatrading init      # 创建 ~/.atrading/ 与默认配置
```

LLM 配置不在 `config.toml`：在 `~/.atrading/agent/settings.json` 设置 `defaultProvider` / `defaultModel`，在 `auth.json` 填 API Key。

### CLI

```bash
openatrading doctor                  # 诊断环境与服务状态
openatrading gateway run             # 前台启动 Web + Cron + MCP
openatrading gateway run --web-only  # 仅 Web
openatrading gateway run --cron-only # 仅定时任务
openatrading gateway run --no-mcp    # 不启动 MCP server
openatrading gateway install         # 安装 systemd 服务
openatrading skills list             # 已安装技能
openatrading skills install --name my-skill ./SKILL.md
openatrading mcp list                # 列出 MCP 端点上的工具
openatrading mcp serve               # 对外暴露行情工具（MCP server）
openatrading tools doc               # 生成工具参考文档
openatrading config show             # 查看配置
openatrading channels list           # 通知渠道编译状态
openatrading update                  # 从 GitHub Releases 自更新
```

### 模拟盘

交易在 Web / 桌面端面板里手动记录。agent 只提供行情与舆情分析，不参与下单，也读不到持仓。

- 每个角色一个独立账户，初始资金在建角色时设定（默认 100 万），之后不可修改：它决定现金与权益曲线的起点，改它等于改写全部历史。要换本金请新建角色。
- 账户只有重置一条重来路径：清空全部持仓与成交流水，历史不可恢复（初始资金不变）
- 买卖由你填写成交价与股数，系统只记账：不做撮合（没有滑点，也不生成模拟成交价），不计手续费和印花税
- 按 T+1 交易：当日买入的股份当日不可卖出，持仓里会单独给出可卖股数；卖出所得资金当日即可再买入
- 同一标的多次买入合并为一行，按加权平均成本计；卖出支持部分卖出
- 持仓按实时行情估值，行情拿不到时估值留空并提示，不会用成本价冒充现价
- 现金由成交流水推导，不单独落库，因此不会与流水对不上

### Web 面板

Web 前端不是独立项目，而是 `crates/desktop` 的 GPUI UI 编译成 `wasm32` 的产物，由 gateway 在 `/app` 同源托管：

- `/` 跳转到 `/app`；桌面端与 Web 端共用同一套 UI 与 HTTP / SSE / WebSocket 契约。
- 要不要门槛由 `~/.atrading/config.toml` 的 `[service] app_secret` 决定（留空 = 不做门槛）。配了之后访问 `/app?secret=<密码>` 才进得去，带对一次本标签页会记住；改密码只需改配置并重启网关，不用重新构建前端。
- 这是**入口隐藏**，不是鉴权：`/api/*` 不校验，知道接口的人仍能取数据。要真正的访问控制请在反向代理（nginx basic auth / Cloudflare Access）上做。

本地构建 wasm 前端（产物写入 `dist/web/`，可用 `OPENATRADING_WEB_DIR` 指定托管目录）：

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130
make build-web
```

「设置 → 缓存」（Web 与桌面端设置页均提供）可以查看并手动清理四类可重新生成的临时数据：行情接口的内存缓存（moka）、`~/.atrading/attachments`（附件落盘）、`~/.atrading/tmp`（工具中间文件）与 `~/.atrading/image-cache`（历史图片缓存，删了下次加载历史会从会话文件重建）。会话记录、角色与模拟盘数据不受影响。

### Vercel（仅托管 wasm 前端）

Vercel 只负责静态托管 `crates/desktop` 编译出的 wasm 前端，gateway 仍需部署在有状态的服务端（例如 Docker / VPS）：

1. 在 Vercel 项目里设置环境变量 `OPENATRADING_API_BASE_URL=https://你的-gateway 域名`（结尾不要带 `/`）。
2. 构建命令由 `vercel.json` 指定为 `scripts/vercel-build.sh`：Vercel 构建环境会安装 Rust wasm 目标与 `wasm-bindgen-cli`，执行 `make build-web` 等价构建，并把带 API 地址的 `config.js` 写入 `dist/web/`。
3. 产物托管到 `/app`；`vercel.json` 已配置 `/` 跳转 `/app`，以及 `/app/*` 到静态文件的 rewrite。
4. gateway 的 CORS 已允许跨域请求；如果配置了 `[service].app_secret`，访问 `https://<vercel 域名>/app?secret=<密码>` 即可。

本地验证 Vercel 部署配置时可以执行：

```bash
OPENATRADING_API_BASE_URL=https://api.example.com bash scripts/vercel-build.sh
npx vercel --prod
```

### Docker

```bash
cp .env.example .env      # 填通知渠道、Agent 等所需变量
docker compose pull       # 从 GHCR 拉已发布镜像
docker compose up -d --no-build
```

本地改代码需要重新构建时用 `docker compose up -d --build`。

### 桌面端（GPUI）

基于 Rust + [`gpui-kit`](https://github.com/longbridge/gpui-kit) 的原生桌面客户端，不依赖系统 WebView。
macOS 桌面端只提供 **Apple Silicon（arm64）** 包；Intel Mac 自 v0.29 起不再发布。实现细节、Linux 构建依赖与代码结构见 [`crates/desktop/README.md`](crates/desktop/README.md)。

从 Homebrew 安装（推荐）：

```bash
brew tap oouxx/openatrading
brew install --cask openatrading
```

cask 安装时会自动清除 macOS 隔离属性，装完直接双击打开即可。

不用 Homebrew 的话，直接到
[Releases](https://github.com/oouxx/openatrading/releases/latest) 下载对应平台的
`openatrading-darwin-aarch64.dmg` / `openatrading-linux-x86_64.tar.gz` / `openatrading-windows-x86_64.zip`
（Linux 解压得到 `openatrading-desktop` 可执行文件；Windows 解压得到
`openatrading-desktop.exe`）。也可以运行 `bash install.sh --desktop` 自动安装到本机。

自行编译桌面端（需要 Rust 1.100+）：

```bash
cargo build --release -p openatrading-desktop
# macOS 打包 .app / DMG / 自动更新包（产物在 dist/）
VERSION=$(grep '^version' Cargo.toml | head -1 | sed -E 's/.*"([0-9.]+)".*/\1/')
bash scripts/package-macos.sh target/release/openatrading-desktop "$VERSION"
```

Linux 构建需要 GTK3 / AppIndicator、xkbcommon、Wayland、XCB、Fontconfig 与 FreeType 的开发包，完整列表见 [`.github/workflows/release.yml`](.github/workflows/release.yml)。

> **从网页下载 DMG 的用户注意**：安装包只做 ad-hoc 签名（未经 Apple 公证），首次打开需要手动授权（「系统设置 → 隐私与安全性 → 仍要打开」）。如果系统提示「应用已损坏」而没有授权入口，执行一次下面的命令清除下载隔离标记，之后启动不会再提示：
>
> ```bash
> xattr -dr com.apple.quarantine /Applications/openatrading.app
> ```

关闭窗口默认隐藏到系统托盘并保持后台运行（托盘菜单提供「显示主窗口 / 重启应用 / 退出」，点击 Dock 图标或系统通知也会唤回窗口），可在「设置 → 通知 → 桌面端行为」里关闭这个行为。

应用内更新：打开「设置 → 关于 → 应用更新」可以手动检查、下载、安装并重启；应用启动约 4 秒后也会自动检查一次，此后每 6 小时检查一次，发现新版本会自动下载安装并发送系统通知。更新包从 GitHub Releases 的 `latest.json` 获取（macOS 替换 `.app`、Linux 替换可执行文件、Windows 覆盖 `openatrading-desktop.exe`），安装完成后按提示重启客户端即可。更新包仅通过 HTTPS 传输，未做额外签名校验。

> **发版维护者**：`.github/workflows/release.yml` 负责构建各平台桌面产物、生成 `latest.json`、发布 GitHub Release 并同步 DMG 到 Homebrew tap；只需要 `TAP_GITHUB_TOKEN`（更新 cask），不再需要更新包签名密钥。

## Configuration

配置位于 `~/.atrading/config.toml`（`$OPENATRADING_HOME` 可整体改根目录）。`~/.atrading` 是唯一品牌根，pi-rs 的 agent 目录内嵌为 `agent/`，用户只需记一个目录：

```
~/.atrading/
├── config.toml      openatrading 配置
├── data.db          记忆 / 交易 / 自动化
├── roles/  watchlist.json  .env
├── workspace-layouts.json  desktop-ui.json  desktop-layout-shortcuts.json  桌面端与 Web 共用/本机偏好
├── attachments/  tmp/  image-cache/   临时缓存（设置 → 缓存 可清理）
└── agent/           pi-rs 的家
    ├── settings.json  auth.json      LLM provider / model / API Key
    ├── sessions/  skills/  mcp.json  会话 / 技能 / 外部 MCP server
```

```toml
[service]
db_path  = "data.db"
web_bind = "0.0.0.0:8080"

[cron]
enabled             = true
collection_schedule = "0 */30 9-15 * * 1-5"   # 6 字段：秒 分 时 日 月 周
news_schedule       = "0 */5 9-15 * * 1-5"

[social]
notify_channel = "telegram"    # telegram / discord / slack / lark

[social.telegram]
enabled   = true
bot_token = "${TELEGRAM_BOT_TOKEN}"
chat_id   = "${TELEGRAM_CHAT_ID}"

[mcp_server]                   # 本服务对外暴露的 MCP server
enabled = true
bind    = "0.0.0.0:8082"

[desktop]                      # 只对 GPUI 桌面端生效
close_to_tray = true           # 关闭窗口后隐藏到系统托盘，进程继续后台运行
mcp_server    = false          # 桌面端内置 MCP server（复用 [mcp_server].bind）
telegram_bot  = false          # 桌面端内置 Telegram 交互 bot（复用 [social.telegram]）
```

环境变量按 `~/.atrading/.env` → `{cwd}/.atrading/.env` 顺序加载（后者覆盖前者），`config.toml` 中用 `${VAR}` 引用：

| 变量 | 用途 |
|------|------|
| `OPENATRADING_HOME` | 自定义品牌根目录 |
| `JIUYAN_SESSION_TOKEN` | Skill 使用的韭研公社 `SESSION` token |
| `JIUYAN_TIMESTAMP` / `JIUYAN_TOKEN` | Skill 使用的动态请求签名 |
| `TELEGRAM_BOT_TOKEN` / `TELEGRAM_CHAT_ID` | Telegram |
| `DISCORD_BOT_TOKEN` / `DISCORD_CHANNEL_ID` | Discord |
| `SLACK_BOT_TOKEN` / `SLACK_CHANNEL` | Slack |
| `LARK_APP_ID` / `LARK_APP_SECRET` / `LARK_RECEIVE_ID` | Lark |
| `OPENATRADING_DL_SERVER` | 自建下载源（默认走 GitHub Releases） |

完整模板见 [`.env.example`](.env.example)，复制为 `.env` 后填写。

### 约定：仓库里不存个人/部署环境信息

下面这些一律走环境变量或本机配置，**不要写回仓库**：

| 项 | 怎么传 |
|----|--------|
| 部署 | 走 GitHub Actions，服务器路径用仓库变量 `ATRADING_*` 指定（见下） |
| 下载源 | 默认 GitHub Releases；自建镜像用 `DL_SERVER`（`install.sh`）或 `OPENATRADING_DL_SERVER`（CLI 自更新） |
| 对外域名 | 部署端 nginx/证书层决定，`nginx.conf` 默认 `server_name _` |

部署由 [`.github/workflows/deploy.yml`](.github/workflows/deploy.yml) 负责：

- **构建**跑在 GitHub 托管 runner 上，镜像推到 GHCR
- **部署**跑在 self-hosted runner（目标服务器）上，只做 `docker compose pull` + `up -d --no-build`
- 触发：push 到 `main` 自动部署；或 Actions → Deploy → Run workflow 选择 `all`/`gateway`/`web`
- 服务器侧状态放在 `/opt/openatrading/`（`.env`、`downloads/`、`atrading/`、`certs/`），
  路径可用仓库变量 `ATRADING_ENV_FILE` / `ATRADING_HOST_HOME` /
  `ATRADING_DOWNLOADS_DIR` / `ATRADING_CERTS_DIR` 覆盖

## Data Sources

| 数据源 | 内容 |
|--------|------|
| 选股宝 | 涨停 / 跌停 / 强势股、市场概览与涨跌分布、大盘/板块异动、板块涨跌榜与成分股、板块摘要/指数、实时行情、K 线、分时走势、个股所属板块、批量资金流 |
| 韭研公社 | 板块异动和市场情报由 `.agents/skills` 中的项目 Skill 完成，Rust 不直接请求 |
| 财联社 | 电报快讯（A/B 级自动推送） |
| 东方财富 | 龙虎榜席位与活跃营业部、研报、全市场个股涨幅/跌幅排行（备用源） |
| 新浪 | 集合竞价快照、全市场个股涨幅/跌幅排行（主源） |

个股排行优先请求新浪；新浪超时、返回错误或数据不合法时自动回退东方财富，两个源都失败时返回最近成功缓存。

## MCP

**客户端** — 连接外部 MCP server 的能力由 pi-rs 提供，配置为标准的 `mcpServers` 形状，同名时项目级覆盖全局：

| 作用域 | 路径 |
|--------|------|
| 全局 | `~/.atrading/agent/mcp.json`（Web / 桌面端「设置 → MCP 服务器」写入） |
| 项目 | `{cwd}/.pi-rs/mcp.json`（界面中只读，需直接编辑） |

```json
{
  "mcpServers": {
    "akshare": { "url": "http://localhost:8081/mcp" },
    "legacy":  { "type": "sse", "url": "https://example.com/sse" },
    "fs":      { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "."] },
    "off":     { "command": "some-server", "enabled": false }
  }
}
```

省略 `type` 或写 `"http"` = streamable HTTP，`"sse"` = 旧版 HTTP+SSE，有 `command` = stdio。鉴权写 `headers`（值支持 `${VAR}` 与 `!命令`），`enabled: false` 保留配置但不连接。配置在每次创建会话时读取，改动后新建会话即生效。设置页每张服务器卡片可以「测试连接」：走 pi-rs 的同一套客户端完成握手并显示工具数与耗时，不修改配置。

pi-rs 原生支持的进阶字段同样可用：`exposure`（`direct` / `deferred` / `codemode` / `hidden`，默认 `codemode`）、`toolExposure`、`timeout`、`oauth`、`auth`。MCP 工具在会话里以 `mcp__<server>__<tool>` 命名；`deferred` / `codemode` 条目由 `tool_search` 按需加载。设置页新建的条目默认 `exposure: "direct"`，编辑时可切换「直接可用 / 按需搜索 / 隐藏」；旧条目若未设置 `exposure`，卡片会提示当前处于按需加载状态。

外部 server 在运行时新增/移除工具（`tools/list_changed`）会同步到会话。MCP resources 由 pi-rs 的三个工具（`list_mcp_resources` / `list_mcp_resource_templates` / `read_mcp_resource`）消费。

**Server** — 把 40 个行情工具按 MCP 标准对外暴露，可被 Claude Desktop / Cursor 等 MCP 客户端消费：

```bash
openatrading mcp serve --transport stdio                     # 本地客户端
openatrading mcp serve --transport http --bind 0.0.0.0:8082  # 远程调用
```

随 gateway 启动由 `[mcp_server] enabled` 控制。

## 内置扩展

pi-rs 内置的扩展可以在 Web / 桌面端「设置 → 扩展」里逐个开关，开关写入 pi-rs 的 `$PI_RS_HOME/agent/settings.json`（字段 `extensionsEnabled`）：

| 扩展 | id | 提供的能力 |
|------|----|-----------|
| 子代理 | `subagent` | `subagent` 工具（独立上下文的子任务） |
| 网页搜索 | `web_search` | `web_search` / `web_fetch` 工具 |

```json
{
  "extensionsEnabled": { "subagent": false, "web_search": true }
}
```

省略的 id 视为启用；本应用不管理的扩展 key 会原样保留。停用后 Agent 立即失去该扩展的工具；已打开的会话不需要重启，下一轮就按新的工具集工作。

`subagent` 没有 `settings.json` 配置项（它的配置就是 `$PI_RS_HOME/agent/agents/*.md`）。
`web_search` 与 `web_fetch` 的后端在扩展设置里各配各的，写入同一份
`settings.json` 的 `webSearch` / `webFetch` 两段（pi-rs v1.87.17 起拆分）：

| 设置 | settings.json | 默认 |
|------|---------------|------|
| 搜索后端 | `webSearch.provider` | `auto`：配了 SearXNG 地址走 SearXNG，有 DeepSeek 凭据走 DeepSeek，否则走本地 Ollama |
| SearXNG 地址 | `webSearch.searxng.baseUrl` | 无（实例需在 `search.formats` 里启用 `json`，否则 403） |
| SearXNG Token | `webSearch.searxng.apiKey` | 无（仅实例前置鉴权网关时需要） |
| DeepSeek 地址 | `webSearch.deepseek.baseUrl` | `https://api.deepseek.com` |
| Ollama 地址 | `webSearch.ollama.host` | `http://localhost:11434` |
| 抓取后端 | `webFetch.provider` | `auto`：配了 Crawl4AI 地址走 Crawl4AI，否则用搜索后端自带的抓取接口 |
| Crawl4AI 地址 | `webFetch.crawl4ai.baseUrl` | 无 |
| Crawl4AI 端点 | `webFetch.crawl4ai.endpoint` | `md`：`POST /md` 只取正文；`crawl`：`POST /crawl` 完整 JSON，带标题与内链（不过滤，也更慢） |
| Crawl4AI Token | `webFetch.crawl4ai.apiKey` | 无 |

留空即删除该键，回落到 pi-rs 的环境变量（`PI_WEB_SEARCH_PROVIDER`、`SEARXNG_BASE_URL` /
`SEARXNG_URL`、`DEEPSEEK_BASE_URL`、`OLLAMA_HOST` / `OLLAMA_BASE_URL`、`PI_WEB_FETCH_PROVIDER`、
`CRAWL4AI_BASE_URL`）与内置默认。DeepSeek 密钥不在这里配：显式设置 `webSearch.deepseek.apiKey`
（支持 `${ENV}` 模板）优先，否则用「Agent」页保存的 DeepSeek 凭据（pi-rs `auth.json`）或
`DEEPSEEK_API_KEY`（搜索走 SearXNG 时也用它兼作抓取后备）。SearXNG / Crawl4AI 的 Token 可以在
设置页直接填（密码框，落在 `settings.json`），留空则回落到 `SEARXNG_API_KEY` / `CRAWL4AI_TOKEN`
（也认 `CRAWL4AI_API_KEY`）。`webSearch.searxng` 的 `language` / `categories` / `safeSearch` 与
`webFetch.crawl4ai` 的 `filter` / `query` 只在 `settings.json` 里手写。扩展设置在建
会话时读取，因此对之后新建的会话生效。

## Automation

对话内让 agent 创建定时任务（工具 `create_automation` / `list_automations` / `update_automation`），也可用 REST `/api/automations` 管理。任务持久化在 `data.db`。

桌面端和 gateway 都可以作为调度宿主：桌面端关闭窗口后默认隐藏到系统托盘、进程继续运行（可在「设置 → 通知 → 桌面端行为」关闭）；与 gateway 共用同一份数据库时，由 `scheduler_lease` 租约保证同一时刻只有一个宿主执行，另一个待命并在租约释放/过期后自动接管。跨进程的增删改由调度器每 60s 指纹比对 reconcile。桌面端只执行用户自定义自动化，内置采集/新闻任务仅在 gateway 宿主上运行。

桌面端还可在「设置 → 通知 → 桌面端行为」按需开启 MCP 服务与 Telegram 交互 bot（默认关闭）：MCP 复用 `[mcp_server].bind`，Telegram 复用 `[social.telegram]` 凭据。两者都运行在桌面进程内，关闭开关立即停止。

Telegram 机器人保持一条持续对话：会话由 pi-rs 落盘到 `$PI_RS_HOME/agent/sessions`（Web 会话列表里能看到并续上），直接发消息即可对话，`/new` 开新对话（旧对话留在列表中），`/model` 切换模型（对当前对话立即生效，同时写进默认值）。答复默认**流式**刷新同一条消息（生成中用纯文本、结束后转 HTML 渲染），长答复自动拆成多条；`[social.telegram] streaming = false` 可关掉流式。

- **调度类型** — `daily` / `weekly` / `every_minutes` / `cron`（6 字段）
- **运行范围** — `new_thread`（独立会话，跑完即弃）或 `existing_thread`（复用指定会话）
- **可控项** — `cwd`、`read_only`（禁用 bash/edit/write）、`timeout_secs`（默认 600s）
- **收件箱** — 有产出 → 未读 + 通知；产出为空 → 自动归档不打扰；失败 → 未读；运行记录保留 30 天

内置任务（随 gateway 启动，不可删除）：

| 任务 | 计划 | 说明 |
|------|------|------|
| 数据采集 | 交易日按 `collection_schedule` | 选股宝大盘 / 涨停 / 强势股快照落库 |
| 新闻推送（盘中） | 交易日按 `news_schedule` | 财联社新增 A/B 级电报推送 |
| 新闻推送（盘后） | 每日 16:00–次日 8:59 每 30 分钟 | 同上 |

## Development

需要 Rust **1.100+**（`crates/desktop` 依赖的 `gpui-kit` 宏在旧工具链上会编译失败）。

```bash
cargo build
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test

make build-web                            # 构建 wasm Web 前端
```

常用 Makefile 目标：`make check`（fmt + lint + test）、`make run-web`、`make build-web`、`make run-desktop`。

## License

MIT

## Credits

- App icon: [Ram Profile](https://game-icons.net/1x1/delapouite/ram-profile.html) by Delapouite, [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/), from [Game Icons](https://game-icons.net/).
