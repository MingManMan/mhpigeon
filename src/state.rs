//! 应用共享状态：单写者 SQLite 连接（Mutex 串行化 by design）+ 注入时钟。

use std::sync::Arc;

use crate::clock::Clock;

pub struct AppState {
    pub db: Arc<tokio::sync::Mutex<rusqlite::Connection>>, // 单写者 by design
    pub clock: Arc<dyn Clock>,
}

impl AppState {
    pub fn new(conn: rusqlite::Connection, clock: Arc<dyn Clock>) -> Self {
        Self { db: Arc::new(tokio::sync::Mutex::new(conn)), clock }
    }
}
