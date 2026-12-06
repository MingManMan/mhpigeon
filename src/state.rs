//! 应用共享状态：单写者 SQLite 连接（Mutex 串行化 by design）+ 注入时钟。

use std::sync::Arc;

use crate::clock::Clock;
use crate::store::notify::HttpHook;

pub struct AppState {
    pub db: Arc<tokio::sync::Mutex<rusqlite::Connection>>, // 单写者 by design
    pub clock: Arc<dyn Clock>,
    /// P2-2（D-P2-b）：webhook 投递端口。生产=UreqHook，测试=MockHook（记录+注错）。
    pub hook: Arc<dyn HttpHook>,
}

impl AppState {
    pub fn new(conn: rusqlite::Connection, clock: Arc<dyn Clock>, hook: Arc<dyn HttpHook>) -> Self {
        Self { db: Arc::new(tokio::sync::Mutex::new(conn)), clock, hook }
    }
}
