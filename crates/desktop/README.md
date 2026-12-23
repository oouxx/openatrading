# openatrading-desktop（GPUI Kit 原生桌面端）

基于 [`gpui-kit`](https://github.com/longbridge/gpui-kit) 重写的 OpenATrading 原生桌面端。
进程内启动与 Web 网关同一份 Axum Router（仅绑定 `127.0.0.1` 随机端口），通过
HTTP / SSE / WebSocket 复用现有 `crates/web` 接口协议，不重复实现业务逻辑。

## 运行

需要 Rust **1.100+**（`gpui-kit` 的 `gpui-macros` 在 debug 构建下使用了较新的标准库能力）。

```bash
cargo run -p openatrading-desktop
```

## 功能

- 工作台：按布局树渲染可拖拽分割的多面板工作区；面板支持任意拆分（左右 / 上下）、删除、切换内容、最大化 / 还原；看盘面板可跟随当前股票或固定标的；面板宽度本机持久化
- 布局管理：内置布局（复盘 / 记账）、新建空白布局、克隆内置布局并编辑、重命名、删除、恢复默认内容；导入 / 导出 JSON 支持粘贴、选择文件、复制与保存为文件；与 Web 共用 `workspace-layouts.json` 快照
- 布局快捷键：默认 ⌘1–9 切换布局，支持在设置里点击快捷键录制自定义组合（Esc 取消、Backspace 清除、可恢复默认）；⌘E 编辑当前布局、⌘S 完成编辑、⌘↵ 放大/还原当前面板、⌘, 打开设置（非 macOS 使用 Ctrl）
- 对话：会话列表（搜索 / 新建 / 删除）、虚拟滚动消息列表（Markdown、思考过程、工具调用、系统提示、权限请求）、斜杠命令补全、停止生成、附件（文件选择 / 拖拽 / 粘贴图片，支持图片与任意文件）
- 行情：市场总览（涨跌家数 / 涨停跌停 / 炸板率 / 情绪温度 / 风险等级），11 个行情视图（强势股、晋级分析、板块排行、板块资金、个股排行、个股资金、龙虎榜、时间线、情绪筹码、资讯、行情回放）
- 个股详情：实时行情、K 线（分时 / 日 / 周 / 月，蜡烛 + 成交量副图 + MA5/10/20/30 + 十字光标图例，支持滚轮缩放与拖拽平移）、五档盘口、所属板块、主力资金
- 自选：实时行情列表、搜索添加（List 组件）、删除、点击查看个股详情
- 模拟盘：角色切换 / 新建 / 重置 / 删除，账户概览、持仓、成交流水、平仓记录、手动买卖下单（T+1 由后端校验）
- 设置：外观（浅色 / 深色主题）、布局管理、Agent（默认模型 / 思考级别 / Provider API Key）、技能 CRUD、内置扩展开关与设置、通知（Telegram / Discord / 桌面服务）、MCP 服务器管理（添加 / 启停 / 测试 / 删除）、缓存统计与清理、关于与应用更新检查
- 窗口：自定义 TitleBar、底部 StatusBar（版本 / 会话数 / 当前会话 / 快捷操作）

## 代码结构

| 文件 | 职责 |
|------|------|
| `src/main.rs` | 应用引导、主题初始化、主窗口 |
| `src/backend.rs` | Tokio runtime、进程内网关、HTTP / SSE / WebSocket 客户端、桌面配置与可选服务 |
| `src/chat_model.rs` | 会话转写数据模型与事件 reducer |
| `src/chat_store.rs` | 会话状态中心（会话列表、流式订阅、发送 / 停止 / 删除） |
| `src/layout.rs` | 工作区布局模型、预设、分割树编辑、快照持久化与导入导出 |
| `src/ui/workspace.rs` | 工作台：按布局树渲染 `Resizable` 多面板、面板工具条与编辑操作 |
| `src/theme.rs` / `src/format.rs` / `src/prefs.rs` / `src/state.rs` | 暖灰极简主题、格式化、界面偏好、共享当前股票状态 |
| `src/ui/shell.rs` | 应用外壳与侧栏导航 |
| `src/ui/chat.rs` | 对话页 |
| `src/ui/market.rs` / `src/ui/stock_detail.rs` / `src/ui/watchlist.rs` | 行情、个股详情、自选 |
| `src/ui/roles.rs` | 模拟盘 |
| `src/ui/settings.rs` | 设置 |

## 说明

- 旧 React 前端（`src/`）与 Tauri 外壳（`src-tauri/`）保留原样，Web 部署仍可使用；本 crate 是桌面端的原生替代实现。
- 复用 gpui-kit 组件：TitleBar、StatusBar、Sidebar、Tabs、Table、List、Form/Field、GroupBox、DescriptionList、MessageScroller、Bubble、Attachment、Alert、Tag、Chart、Empty、ToggleGroup、Switch、Checkbox、Button/Input/Textarea、AlertDialog 等。
- 桌面托盘尚未迁移到 GPUI 版本（关闭到托盘配置仍保存在设置中）；应用更新目前提供检查与打开下载页，不自动替换安装包。
