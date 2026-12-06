#![allow(dead_code)]
use std::sync::Arc;
use mhpigeon::{clock::MockClock, db, state::AppState};
use serde_json::Value;
pub struct TestApp {
    pub url: String,
    pub clock: Arc<MockClock>,
    agent: ureq::Agent,
    _db: tempfile::TempDir,
}
impl TestApp {
    pub fn start() -> Self {
        let _db = tempfile::tempdir().unwrap();
        let conn = db::open(&_db.path().join("db.sqlite")).unwrap();
        let clock = Arc::new(MockClock::new(1_000_000));
        let state = Arc::new(AppState::new(conn, clock.clone()));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        // axum 0.8 的 serve::Listener 只给 tokio 版实现：转 nonblocking + from_std。
        listener.set_nonblocking(true).unwrap();
        let app = mhpigeon::http::router(state);
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                axum::serve(listener, app).await.unwrap();
            });
        });
        Self { url, clock, agent: ureq::Agent::new(), _db }
    }
    /// 返回 (status, JSON体或Null)。auth=Some((member_id, secret)) 时带鉴权头。
    pub fn req(&self, m: &str, path: &str, body: Option<Value>,
               auth: Option<(i64, String)>) -> (u16, Value) {
        let u = format!("{}{}", self.url, path);
        let mut r = match m {
            "POST" => self.agent.post(&u),
            _ => self.agent.get(&u),
        };
        if let Some((id, sec)) = &auth {
            r = r.set("X-Pigeon-Member", &id.to_string()).set("X-Pigeon-Secret", sec);
        }
        let send = match body {
            Some(b) => r.send_json(b),
            None => r.call(),
        };
        match send {
            Ok(o) => { let s = o.status(); (s, o.into_json().unwrap_or(Value::Null)) }
            Err(e) => {
                // ureq 2.12: Error = Status(code, Response) | Transport(_)，无 status() 方法。
                let (s, resp) = match e {
                    ureq::Error::Status(code, r) => (code, Some(r)),
                    ureq::Error::Transport(_) => (599u16, None),
                };
                let v = resp.and_then(|r| r.into_json().ok());
                (s, v.unwrap_or(Value::Null))
            }
        }
    }
}
