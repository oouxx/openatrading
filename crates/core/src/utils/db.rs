//! SQLite 连接的共享初始化与锁中毒映射。

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::Connection;

/// 打开一个连接并套用统一的 PRAGMA（WAL + 5s busy_timeout）。
///
/// `memory` / `trade` / `automation` 各持一个连接写同一个库文件，
/// 没有 `busy_timeout` 时并发写会直接拿到 `SQLITE_BUSY`。
pub fn open_connection(db_path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(db_path)?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;")?;
    Ok(conn)
}

/// 取连接锁；锁中毒（持锁线程 panic）折叠成可读错误。
pub fn lock_conn(conn: &Mutex<Connection>) -> anyhow::Result<MutexGuard<'_, Connection>> {
    conn.lock()
        .map_err(|e| anyhow::anyhow!("数据库锁已中毒: {e}"))
}
