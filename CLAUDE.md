# CLAUDE.md
## 注释规范

- 只写代码本身无法表达的「为什么」：非显而易见的约束、兼容性原因、边界条件、并发/安全风险、外部接口怪癖。
- 不写复述代码的注释、显而易见的操作说明、装饰性分隔注释、历史/调试叙述（如「以前」「原来」「修复了……」）或评审编号（如 `finding #...`、`§...`）。
- 不保留注释掉的代码；过期、误导或与当前实现不一致的注释应直接删除或改正。
- 公共 API 文档只保留必要的契约、单位、错误与 panic 条件，不写模板化废话。
- 测试只为不显然的测试数据、边界条件或断言意图添加注释。

---
## 测试规范

- 不写不必要的测试
- 避免微小改动全量测试
---
## 复用优先

- 必须复用pi-rs提供的能力，不要重复实现，基于pi-rs提供的能力做开发。
  > **依赖取舍的核心标准**：能力本身是否存在大量边界情况、已被广泛验证（应复用成熟库），还是仅为局部小封装（应自实现，避免引入依赖）。
---
## Frontend Architecture

- 前端只有一套代码：`crates/desktop` 的 GPUI Kit UI，同时编译为 native 桌面端和 wasm32 Web 前端。
- 所有数据与操作统一走 gateway 的 HTTP / SSE / WebSocket API；native 桌面端启动内嵌本地 gateway，Web 端同源访问同一套路由。
- 桌面端专属能力（托盘、更新器、桌面服务开关等）只保留在 native 壳，通过 `cfg(target_family = "wasm")` 做平台适配，不复制 UI。

---
## UI/UX Design Principles
- Avoid unnecessary secondary labels and descriptions. Let the layout do the explaining.
- Prefer clarity and simplicity over information density.
- Do not repeat information that is already clear from the page context, navigation, or surrounding components.
- Every label, icon, badge, card, and description must serve a clear user purpose.
- Prioritize essential information and use progressive disclosure for secondary details.
- Preserve visual consistency across existing screens, including typography, spacing, colors, and component styles.
- Avoid decorative UI elements, excessive borders, nested cards, and unnecessary status indicators.
- For industrial monitoring interfaces, make critical states immediately recognizable without adding visual noise.
- Show additional explanations only when they help users understand an abnormal state or take action.
- Before adding a new UI element, consider whether removing or simplifying an existing element would achieve the same goal.
