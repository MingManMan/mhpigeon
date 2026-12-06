//! P2-2 场景测试（D-P2-b/c）：webhook 注册/注销、outbox 投递线格式、
//! 退避重试→死信、死信查询口、SSRF 字面 IP 闸开关。基建=TestApp+MockHook+
//! 真 worker（serve 线程 current_thread rt，tick 真实 1s；时钟=MockClock 冻结+advance）。
use super::common::TestApp;
use serde_json::json;
use std::time::{Duration, Instant};

fn setup3() -> (TestApp, String, Vec<(i64, String)>) {
    let app = TestApp::start();
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name":"s"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let mut ms = Vec::new();
    for n in ["a", "b", "c"] {
        let (_, v) = app.req(
            "POST",
            &format!("/v1/groups/{gid}/members"),
            Some(json!({"invite":&inv,"name":n,"kind":"agent"})),
            None,
        );
        ms.push((
            v["member_id"].as_i64().unwrap(),
            v["secret"].as_str().unwrap().to_string(),
        ));
    }
    (app, gid, ms)
}
/// 发消息并返回 message_id。
fn post_msg(app: &TestApp, gid: &str, from: (i64, String), body: &str) -> i64 {
    let (s, v) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/messages"),
        Some(json!({"body":body,"level":0})),
        Some(from),
    );
    assert_eq!(s, 200);
    v["message_id"].as_i64().unwrap()
}
fn register(app: &TestApp, gid: &str, m: (i64, String), url: &str) -> (u16, serde_json::Value) {
    app.req("POST", &format!("/v1/groups/{gid}/notify"), Some(json!({"url":url})), Some(m))
}
fn outbox(app: &TestApp, gid: &str, m: (i64, String), q: &str) -> Vec<serde_json::Value> {
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/notify/outbox{q}"), None, Some(m));
    assert_eq!(s, 200);
    v["entries"].as_array().unwrap().clone()
}
/// 轮询直至 f 返回 Some，3s 封顶（worker tick=真实 1s，给足裕量）；0.1s 步进。
fn poll_until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let t0 = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(t0.elapsed() < Duration::from_secs(3), "超时 3s 未等到: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}
fn hdr<'a>(hs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    hs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

#[test]
fn send_then_webhook_delivered() {
    let (app, gid, ms) = setup3();
    let (a, b) = (ms[0].clone(), ms[1].clone());
    // 注册回显
    let (s, v) = register(&app, &gid, b.clone(), "https://hook.test/b");
    assert_eq!(s, 200);
    assert_eq!(v["notify_url"], "https://hook.test/b");
    let mid = post_msg(&app, &gid, a.clone(), "hello  world");
    // 3s 内 worker 投递成功 → outbox 行转 sent
    poll_until("outbox status=sent", || {
        let e = outbox(&app, &gid, b.clone(), "");
        e.first().filter(|x| x["status"] == "sent").cloned()
    });
    let posts = app.hook.posts.lock().unwrap();
    assert_eq!(posts.len(), 1, "恰一次投递");
    let p = &posts[0];
    assert_eq!(p.url, "https://hook.test/b");
    // 线格式逐字（D-P2-c）：群名=setup 实际名 "s"；双空白压缩为单空格
    assert_eq!(p.body, "mhpigeon[s]: a→all hello world");
    // 五头全查
    assert_eq!(hdr(&p.headers, "X-Pigeon-Event"), Some("message"));
    assert_eq!(hdr(&p.headers, "X-Pigeon-Group"), Some(gid.as_str()));
    assert_eq!(hdr(&p.headers, "X-Pigeon-Msg-Id"), Some(mid.to_string().as_str()));
    assert_eq!(hdr(&p.headers, "X-Pigeon-From"), Some(a.0.to_string().as_str()));
    assert_eq!(hdr(&p.headers, "X-Pigeon-Level"), Some("0"));
}

#[test]
fn webhook_retry_backoff_then_dead() {
    let (app, gid, ms) = setup3();
    let (a, b) = (ms[0].clone(), ms[1].clone());
    register(&app, &gid, b.clone(), "https://hook.test/b");
    app.hook.fail_times.store(i64::MAX / 2, std::sync::atomic::Ordering::SeqCst);
    post_msg(&app, &gid, a.clone(), "boom");
    let attempts = || outbox(&app, &gid, b.clone(), "")[0]["attempts"].as_i64().unwrap();
    // 第 1 投失败 → attempts=1，next_try=+5000（5000·2^0）
    poll_until("attempts=1", || (attempts() == 1).then_some(()));
    // 未到 next_try：拨 4999 再等 2.5s（跨 ≥2 个真实 tick）仍 1
    app.clock.advance(4_999);
    std::thread::sleep(Duration::from_millis(2_500));
    assert_eq!(attempts(), 1, "next_try 未到不得重投");
    // 拨满 5000 → 第 2 投 → attempts=2（下次退避 5000·2^1=10000）
    app.clock.advance(1);
    poll_until("attempts=2", || (attempts() == 2).then_some(()));
    app.clock.advance(10_000);
    poll_until("attempts=3", || (attempts() == 3).then_some(()));
    app.clock.advance(20_000);
    poll_until("attempts=4", || (attempts() == 4).then_some(()));
    // 第 5 投失败 → attempts>=5 → dead 终态
    app.clock.advance(40_000);
    poll_until("dead", || {
        let e = &outbox(&app, &gid, b.clone(), "")[0];
        (e["status"] == "dead" && e["attempts"] == 5).then(|| e.clone())
    });
    let e = &outbox(&app, &gid, b.clone(), "")[0];
    assert_eq!(e["status"], "dead");
    assert!(e["last_error"].as_str().is_some_and(|s| !s.is_empty()), "dead 行必留 last_error");
    // dead 不再扫：注入改成功、拨 600s、等 2.5s（≥2 tick）——attempts/投递数都不再动
    let posts_n = app.hook.posts.lock().unwrap().len();
    app.hook.fail_times.store(0, std::sync::atomic::Ordering::SeqCst);
    app.clock.advance(600_000);
    std::thread::sleep(Duration::from_millis(2_500));
    assert_eq!(attempts(), 5, "dead 终态不得再投（D-P2-b）");
    assert_eq!(app.hook.posts.lock().unwrap().len(), posts_n, "dead 后 hook 零新调用");
}

#[test]
fn notify_unregister_stops_new_enqueue() {
    let (app, gid, ms) = setup3();
    let (a, b) = (ms[0].clone(), ms[1].clone());
    register(&app, &gid, b.clone(), "https://hook.test/b");
    // 注销（显式 null）
    let (s, v) = app.req("POST", &format!("/v1/groups/{gid}/notify"), Some(json!({"url":null})), Some(b.clone()));
    assert_eq!(s, 200);
    assert_eq!(v["notify_url"], serde_json::Value::Null);
    let mid = post_msg(&app, &gid, a.clone(), "after-unreg");
    // 等 2s（跨 worker tick）——该 msg 不得有任何 outbox 行
    std::thread::sleep(Duration::from_millis(2_000));
    let e = outbox(&app, &gid, b.clone(), "");
    assert!(e.iter().all(|x| x["msg_id"] != mid), "注销后新消息不得入队");
    // GET 回显 null
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/notify"), None, Some(b.clone()));
    assert_eq!(s, 200);
    assert_eq!(v["notify_url"], serde_json::Value::Null);
}

#[test]
fn outbox_limit_param() {
    let (app, gid, ms) = setup3();
    let (a, b) = (ms[0].clone(), ms[1].clone());
    register(&app, &gid, b.clone(), "https://hook.test/b");
    for i in 0..3 {
        post_msg(&app, &gid, a.clone(), &format!("m{i}"));
    }
    // enqueue 与 send 同锁段 → send 返回即有行，无需等 worker
    assert_eq!(outbox(&app, &gid, b.clone(), "").len(), 3);
    // 非数字 400
    let (s, _) = app.req("GET", &format!("/v1/groups/{gid}/notify/outbox?limit=abc"), None, Some(b.clone()));
    assert_eq!(s, 400);
    // 999 → clamp 100 → 全量 3 条（≤100）
    let e = outbox(&app, &gid, b.clone(), "?limit=999");
    assert!(e.len() <= 100 && e.len() == 3);
    // 2 → 恰 2 条
    assert_eq!(outbox(&app, &gid, b.clone(), "?limit=2").len(), 2);
}

#[test]
fn notify_outbox_only_own_rows() {
    let (app, gid, ms) = setup3();
    let (a, b) = (ms[0].clone(), ms[1].clone());
    register(&app, &gid, a.clone(), "https://hook.test/a");
    register(&app, &gid, b.clone(), "https://hook.test/b");
    let mid = post_msg(&app, &gid, a.clone(), "fanout");
    // fan-out 命中 b（a 是发件人自排除——即便 a 自己注册了 hook）
    let eb = outbox(&app, &gid, b.clone(), "");
    assert_eq!(eb.len(), 1);
    assert_eq!(eb[0]["msg_id"], mid);
    let ea = outbox(&app, &gid, a.clone(), "");
    assert!(ea.is_empty(), "发件人永不在自己消息的 fan-out 里（INV02 自排除）");
}

#[test]
fn notify_set_rejects_bad_url_with_400() {
    let (app, gid, ms) = setup3();
    let b = ms[1].clone();
    let (s, _) = register(&app, &gid, b.clone(), "ftp://x");
    assert_eq!(s, 400);
    // 零写痕
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/notify"), None, Some(b.clone()));
    assert_eq!(s, 200);
    assert_eq!(v["notify_url"], serde_json::Value::Null);
    // 缺 url 键也 400
    let (s, _) = app.req("POST", &format!("/v1/groups/{gid}/notify"), Some(json!({})), Some(b.clone()));
    assert_eq!(s, 400);
}

#[test]
fn webhook_allow_private_off_rejects_loopback() {
    let (app, gid, ms) = setup3();
    let (a, b) = (ms[0].clone(), ms[1].clone());
    // 关闸（a 有权改——P1-7 任何成员律沿用）
    let (s, v) = app.req(
        "PATCH",
        &format!("/v1/groups/{gid}/settings"),
        Some(json!({"webhook_allow_private": "0"})),
        Some(a.clone()),
    );
    assert_eq!(s, 200);
    assert_eq!(v["webhook_allow_private"], "0");
    // 字面回环被拒、零写痕
    let (s, _) = register(&app, &gid, b.clone(), "http://127.0.0.1/h");
    assert_eq!(s, 400);
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/notify"), None, Some(b.clone()));
    assert_eq!(s, 200);
    assert_eq!(v["notify_url"], serde_json::Value::Null);
    // 开闸恢复
    let (s, _) = app.req(
        "PATCH",
        &format!("/v1/groups/{gid}/settings"),
        Some(json!({"webhook_allow_private": "1"})),
        Some(a.clone()),
    );
    assert_eq!(s, 200);
    let (s, v) = register(&app, &gid, b.clone(), "http://127.0.0.1/h");
    assert_eq!(s, 200);
    assert_eq!(v["notify_url"], "http://127.0.0.1/h");
}
