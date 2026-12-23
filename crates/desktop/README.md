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

- 对话：会话列表（搜索 / 新建 / 删除）、实时流式转写（Markdown、思考过程、工具调用、系统提示、权限请求）、斜杠命令补全、停止生成；基于 WebSocket 自动重连与 seq 去重
- 行情：市场总览（涨跌家数 / 涨停跌停 / 炸板率 / 情绪温度 / 风险等级），11 个行情视图（强势股、晋级分析、板块排行、板块资金、个股排行、个股资金、龙虎榜、时间线、情绪筹码、资讯、行情回放）
- 个股详情：实时行情（SSE）、K 线蜡烛图（日 / 周 / 月）、五档盘口（SSE）、所属板块、主力资金
- 自选：实时行情列表（SSE）、搜索添加、删除、点击查看个股详情
- 模拟盘：角色切换 / 新建 / 重置 / 删除，账户概览、持仓、成交流水、平仓记录、手动买卖下单（T+1 由后端校验）
- 设置：外观（浅色 / 深色主题）、Agent（默认模型 / 思考级别 / Provider API Key）、技能 CRUD、内置扩展开关与设置、通知（Telegram / Discord / 桌面服务）、MCP 服务器管理（添加 / 启停 / 测试 / 删除）、缓存统计与清理、关于

## 代码结构

| 文件 | 职责 |
|------|------|
| `src/main.rs` | 应用引导、主题初始化、主窗口 |
| `src/backend.rs` | Tokio runtime、进程内网关、HTTP / SSE / WebSocket 客户端、桌面配置与可选服务 |
| `src/chat_model.rs` | 会话转写数据模型与事件 reducer |
| `src/chat_store.rs` | 会话状态中心（会话列表、流式订阅、发送 / 停止 / 删除） |
| `src/theme.rs` / `src/format.rs` / `src/prefs.rs` / `src/state.rs` | 暖灰极简主题、格式化、界面偏好、共享当前股票状态 |
| `src/ui/shell.rs` | 应用外壳与侧栏导航 |
| `src/ui/chat.rs` | 对话页 |
| `src/ui/market.rs` / `src/ui/stock_detail.rs` / `src/ui/watchlist.rs` | 行情、个股详情、自选 |
| `src/ui/roles.rs` | 模拟盘 |
| `src/ui/settings.rs` | 设置 |

## 说明

- 旧 React 前端（`src/`）与 Tauri 外壳（`src-tauri/`）保留原样，Web 部署仍可使用；本 crate 是桌面端的原生替代实现。
- 附件（图片 / 文件）上传与桌面托盘 / 自动更新尚未迁移到 GPUI 版本。
