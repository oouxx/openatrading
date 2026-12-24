//! MCP 服务端：把 pi-rs 扩展注册表里的工具对外暴露为标准 MCP server。
//!
//! [`server::McpServerHandler`] 经 `HookRunner::dispatch_tool_call` 派发，
//! 由 `serve_http` / `serve_stdio` 提供 HTTP 或 stdio 传输。
//! MCP 客户端能力由 pi-rs 提供，经 `openatrading_core::llm` 复用。

pub mod server;

pub use server::{serve_http, serve_stdio, McpServerHandler};
