//! OpenATrading 桌面 / Web 共用 UI crate。
//!
//! 同一套 GPUI Kit 视图同时编译为 native 桌面端（经本地 HTTP gateway 取数）
//! 与 wasm Web 前端（经同源 HTTP/SSE/WS 取数）。

#![cfg_attr(target_family = "wasm", allow(clippy::incompatible_msrv))]

extern crate gpui_kit as gpui;

pub mod backend;
pub mod chat_model;
pub mod chat_store;
pub mod format;
pub mod http;
pub mod layout;
pub mod prefs;
pub mod state;
pub mod storage;
pub mod theme;
pub mod tray;
pub mod ui;
pub mod update_store;

#[cfg(not(target_family = "wasm"))]
pub mod server;

#[cfg(not(target_family = "wasm"))]
pub mod updater;

#[cfg(target_family = "wasm")]
pub mod web;
