use anyhow::Result;
use rusqlite::Connection;
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::replay::ReplayStore;

pub struct MemoryStore {
    conn: Arc<Mutex<Connection>>,
    replay: ReplayStore,
}

impl MemoryStore {
    pub fn open(db_path: &Path) -> Result<Self> {
        let conn = Arc::new(Mutex::new(crate::utils::db::open_connection(db_path)?));
        {
            let guard = crate::utils::db::lock_conn(&conn)?;
            guard.execute_batch(
                "CREATE TABLE IF NOT EXISTS market_snapshots (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    captured_at TEXT NOT NULL DEFAULT (datetime('now','localtime')),
                    data_source TEXT NOT NULL,
                    raw_json TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_snapshots_date ON market_snapshots(captured_at);
                CREATE INDEX IF NOT EXISTS idx_snapshots_source ON market_snapshots(data_source);",
            )?;
        }
        let replay = ReplayStore::new(Arc::clone(&conn))?;
        Ok(Self { conn, replay })
    }

    /// 行情回放事件的持久化入口。
    pub fn replay(&self) -> &ReplayStore {
        &self.replay
    }

    pub fn save_snapshot(&self, source: &str, json: &str) -> Result<i64> {
        let conn = crate::utils::db::lock_conn(&self.conn)?;
        conn.execute(
            "INSERT INTO market_snapshots (data_source, raw_json) VALUES (?1, ?2)",
            rusqlite::params![source, json],
        )?;
        let id = conn.last_insert_rowid();
        drop(conn);
        self.cleanup_old()?;
        Ok(id)
    }

    pub fn cleanup_old(&self) -> Result<()> {
        let conn = crate::utils::db::lock_conn(&self.conn)?;
        conn.execute(
            "DELETE FROM market_snapshots WHERE captured_at < datetime('now', 'localtime', '-10 days')",
            [],
        )?;
        Ok(())
    }
}
