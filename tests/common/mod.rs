#![allow(dead_code)]
use std::sync::Arc;
use mhpigeon::{clock::MockClock, db, state::AppState};
use serde_json::Value;

/// P2-2：MockHook 记录的一次投递（url/body/headers 全量快照）。
#[derive(Clone)]
pub struct CapturedPost {
    pub url: String,
    pub body: String,
    pub headers: Vec<(String, String)>,
}

/// P2-2（D-P2-b）测试 Hook：记录全部投递；fail_times>0 时"本次失败并减 1"，
/// 用于驱动 worker 的退避/死信状态机（MockClock 冻结 + clock.advance 拨表）。
#[derive(Default)]
pub struct MockHook {
    pub posts: std::sync::Mutex<Vec<CapturedPost>>,
    pub fail_times: std::sync::atomic::AtomicI64,
}
impl MockHook {
    pub fn new() -> std::sync::Arc<Self> { Default::default() }
}
impl mhpigeon::store::notify::HttpHook for MockHook {
    fn post(&self, url: &str, body: &str, headers: &[(&str, &str)]) -> Result<(), String> {
        self.posts.lock().unwrap().push(CapturedPost {
            url: url.to_string(),
            body: body.to_string(),
            headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        });
        use std::sync::atomic::Ordering::SeqCst;
        if self.fail_times.load(SeqCst) > 0 {
            self.fail_times.fetch_sub(1, SeqCst);
            return Err("injected".into());
        }
        Ok(())
    }
}

pub struct TestApp {
    pub url: String,
    pub clock: Arc<MockClock>,
    /// P1-5：直连 DB 句柄，测试预置 settings（admin_token）等旁路写入用。
    pub db: Arc<tokio::sync::Mutex<rusqlite::Connection>>,
    /// P2-2：投递记录/注错句柄（断言 posts、设 fail_times 用）。
    pub hook: Arc<MockHook>,
    agent: ureq::Agent,
    _db: tempfile::TempDir,
    /// P2-2：worker 停机通道 + serve 停机通道（Drop 时双发；serve 不停则
    /// 每测试的 rt/listener/sqlite fd 全部泄漏到进程退出——VM soft fd=256 即爆点）。
    /// Option 包装供 Drop 里 take。
    _wtx: Option<tokio::sync::oneshot::Sender<()>>,
    _stx: Option<tokio::sync::oneshot::Sender<()>>,
}
impl Drop for TestApp {
    fn drop(&mut self) {
        if let Some(tx) = self._wtx.take() {
            let _ = tx.send(());
        }
        if let Some(tx) = self._stx.take() {
            let _ = tx.send(());
        }
        release_slot();
    }
}
/// VM soft fd=256 + libtest 8 线程并发：长驻 TestApp（P2-2 轮询/睡眠类）推高 fd 峰值，
/// 瞬态 EMFILE 会误伤并行测试。并发槽限 resident TestApp ≤4 + fd 步骤退避重试双保险。
static SLOTS: std::sync::Mutex<usize> = std::sync::Mutex::new(4);
static SLOT_CV: std::sync::Condvar = std::sync::Condvar::new();
fn acquire_slot() {
    let mut n = SLOTS.lock().unwrap();
    while *n == 0 {
        let (guard, _) = SLOT_CV.wait_timeout(n, std::time::Duration::from_secs(30)).unwrap();
        n = guard;
    }
    *n -= 1;
}
fn release_slot() {
    *SLOTS.lock().unwrap() += 1;
    SLOT_CV.notify_one();
}
/// fd 密集步骤退避重试：EMFILE 属瞬态（他人 Drop 释放），10s 封顶后照报。
fn fd_retry<T>(what: &str, mut f: impl FnMut() -> Result<T, String>) -> T {
    let t0 = std::time::Instant::now();
    loop {
        match f() {
            Ok(v) => return v,
            Err(e) => {
                assert!(t0.elapsed() < std::time::Duration::from_secs(10), "{what}: {e}");
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
}
impl TestApp {
    pub fn start() -> Self {
        acquire_slot();
        let _db = tempfile::tempdir().unwrap();
        let dbpath = _db.path().join("db.sqlite");
        let conn = fd_retry("db::open", || db::open(&dbpath).map_err(|e| e.to_string()));
        let clock = Arc::new(MockClock::new(1_000_000));
        let hook = MockHook::new();
        let state = Arc::new(AppState::new(conn, clock.clone(), hook.clone()));
        let db = state.db.clone();
        let listener = fd_retry("bind", || {
            std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())
        });
        let url = format!("http://{}", listener.local_addr().unwrap());
        // axum 0.8 的 serve::Listener 只给 tokio 版实现：转 nonblocking + from_std。
        listener.set_nonblocking(true).unwrap();
        let app = mhpigeon::http::router(state.clone());
        // 停机通道在 serve 线程的 async 块里诞生，经 std::sync::mpsc 同步回传主线程。
        type Tx = tokio::sync::oneshot::Sender<()>;
        let (ext_tx, ext_rx) = std::sync::mpsc::channel::<(Tx, Tx)>();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async {
                let (wtx, wrx) = tokio::sync::oneshot::channel();
                let (stx, srx) = tokio::sync::oneshot::channel();
                // worker 跑在 serve 同线程 rt（current_thread）：投递走
                // spawn_blocking（独立 blocking 池），不卡 rt；tick 用真实 tokio sleep。
                let _wh = mhpigeon::webhook::spawn_outbox_worker(state.clone(), wrx);
                ext_tx.send((wtx, stx)).unwrap();
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                tokio::select! {
                    r = axum::serve(listener, app) => r.unwrap(),
                    // Drop 发 stx→block_on 返回→rt drop→本线程侧 fd 释放
                    _ = srx => {}
                }
            });
        });
        let (_wtx, _stx) = ext_rx.recv().unwrap();
        Self { url, clock, db, hook, agent: ureq::Agent::new(), _db, _wtx: Some(_wtx), _stx: Some(_stx) }
    }
    /// P1-5：预置 admin_token（旁路 HTTP，直接 INSERT OR REPLACE settings）。
    /// 非 async 测试线程用 blocking_lock 无碍（无运行中的 runtime 上下文）。
    pub fn set_admin_token(&self, token: &str) {
        let c = self.db.blocking_lock();
        c.execute(
            "INSERT OR REPLACE INTO settings(key, value) VALUES('admin_token', ?1)",
            [token],
        )
        .unwrap();
    }
    /// GET 带/不带 `Authorization: Bearer` 头（admin 端点专用）。
    pub fn req_bearer(&self, path: &str, bearer: Option<&str>) -> (u16, Value) {
        let u = format!("{}{}", self.url, path);
        let mut r = self.agent.get(&u);
        if let Some(t) = bearer {
            r = r.set("Authorization", &format!("Bearer {t}"));
        }
        match r.call() {
            Ok(o) => { let s = o.status(); (s, o.into_json().unwrap_or(Value::Null)) }
            Err(e) => {
                let (s, resp) = match e {
                    ureq::Error::Status(code, r) => (code, Some(r)),
                    ureq::Error::Transport(_) => (599u16, None),
                };
                (s, resp.and_then(|r| r.into_json().ok()).unwrap_or(Value::Null))
            }
        }
    }
    /// P2-6：POST + 可选 Bearer（admin 写端点，无请求体）。
    pub fn req_bearer_post(&self, path: &str, bearer: Option<&str>) -> (u16, Value) {
        let u = format!("{}{}", self.url, path);
        let mut r = self.agent.post(&u);
        if let Some(t) = bearer {
            r = r.set("Authorization", &format!("Bearer {t}"));
        }
        match r.call() {
            Ok(o) => { let s = o.status(); (s, o.into_json().unwrap_or(Value::Null)) }
            Err(e) => {
                let (s, resp) = match e {
                    ureq::Error::Status(code, r) => (code, Some(r)),
                    ureq::Error::Transport(_) => (599u16, None),
                };
                (s, resp.and_then(|r| r.into_json().ok()).unwrap_or(Value::Null))
            }
        }
    }
    /// P2-5：原文体请求——非法 JSON/截断体测试用（send_json 只发得出合法 JSON）。
    pub fn req_raw(&self, m: &str, path: &str, body: &str,
                   auth: Option<(i64, String)>) -> (u16, Value) {
        let u = format!("{}{}", self.url, path);
        let mut r = match m {
            "POST" => self.agent.post(&u),
            "PATCH" => self.agent.patch(&u),
            _ => self.agent.get(&u),
        };
        if let Some((id, sec)) = &auth {
            r = r.set("X-Pigeon-Member", &id.to_string()).set("X-Pigeon-Secret", sec);
        }
        match r.set("Content-Type", "application/json").send_string(body) {
            Ok(o) => { let s = o.status(); (s, o.into_json().unwrap_or(Value::Null)) }
            Err(e) => {
                let (s, resp) = match e {
                    ureq::Error::Status(code, r) => (code, Some(r)),
                    ureq::Error::Transport(_) => (599u16, None),
                };
                (s, resp.and_then(|r| r.into_json().ok()).unwrap_or(Value::Null))
            }
        }
    }
    /// 返回 (status, JSON体或Null)。auth=Some((member_id, secret)) 时带鉴权头。
    pub fn req(&self, m: &str, path: &str, body: Option<Value>,
               auth: Option<(i64, String)>) -> (u16, Value) {
        let u = format!("{}{}", self.url, path);
        let mut r = match m {
            "POST" => self.agent.post(&u),
            // P1-7：PATCH 分支（ureq 2.12 Agent::patch）——最小扩展，GET/POST 路径不动。
            "PATCH" => self.agent.patch(&u),
            // P3-1：PUT/DELETE 分支（windows 端点），其余路径行为不动。
            "PUT" => self.agent.put(&u),
            "DELETE" => self.agent.delete(&u),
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
