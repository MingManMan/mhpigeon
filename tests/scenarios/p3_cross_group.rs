//! P3-2 跨群投递场景（同名即同实体）：只落 B 邮箱（A 零行/零游标/零未读）、
//! 双审计成对 A=forward/B=send（detail 无正文 INV08）、校验失败零留痕、
//! B 侧 fan-out 照常（INV10）、限额计 B 桶。基架=A 群(alice,bob)+B 群(alice,carol)。
use super::common::{TestApp, CapturedPost};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

type Mem = (i64, String);
const TOK: &str = "0123456789abcdef0123";

struct Cg {
    app: TestApp,
    a: String, // 源群 alpha
    b: String, // 目标群 beta（群名进 webhook 线格式，钉死）
    a_alice: Mem,
    a_bob: Mem,
    b_alice: Mem,
    b_carol: Mem,
}

fn create(app: &TestApp, name: &str) -> (String, String) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": name})), None);
    (
        g["group_id"].as_str().unwrap().to_string(),
        g["invite_token"].as_str().unwrap().to_string(),
    )
}

fn join(app: &TestApp, gid: &str, inv: &str, n: &str) -> Mem {
    let (_, m) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": inv, "name": n, "kind": "agent"})),
        None,
    );
    (
        m["member_id"].as_i64().unwrap(),
        m["secret"].as_str().unwrap().to_string(),
    )
}

fn setup() -> Cg {
    let app = TestApp::start();
    let (a, inv_a) = create(&app, "alpha");
    let (b, inv_b) = create(&app, "beta");
    let a_alice = join(&app, &a, &inv_a, "alice");
    let a_bob = join(&app, &a, &inv_a, "bob");
    let b_alice = join(&app, &b, &inv_b, "alice");
    let b_carol = join(&app, &b, &inv_b, "carol");
    Cg { app, a, b, a_alice, a_bob, b_alice, b_carol }
}

/// 跨群投递请求：源群鉴权 + body 带 target_group。
fn forward(g: &Cg, m: &Mem, dst: &str, body: &str, level: i64) -> (u16, Value) {
    g.app.req(
        "POST",
        &format!("/v1/groups/{}/messages", g.a),
        Some(json!({"body": body, "level": level, "target_group": dst})),
        Some(m.clone()),
    )
}

fn poll(g: &Cg, gid: &str, m: &Mem, ack: bool) -> Vec<Value> {
    let (s, v) = g.app.req(
        "GET",
        &format!("/v1/groups/{gid}/messages?ack={}", if ack { "true" } else { "false" }),
        None,
        Some(m.clone()),
    );
    assert_eq!(s, 200);
    v["messages"].as_array().unwrap().clone()
}

/// admin 读全量审计（audit_read 行由调用方按需过滤——读后写入语义见 P1-5）。
fn audit_all(g: &Cg) -> Vec<Value> {
    let (s, v) = g.app.req_bearer("/v1/audit?limit=500", Some(TOK));
    assert_eq!(s, 200);
    v["entries"].as_array().unwrap().clone()
}

fn business_rows(rows: &[Value]) -> Vec<Value> {
    rows.iter().filter(|e| e["action"] != "audit_read").cloned().collect()
}

#[test]
fn cg01_forward_lands_in_b_visible_to_b_members() {
    let g = setup();
    let (s, v) = forward(&g, &g.a_alice, &g.b, "ping", 1);
    assert_eq!(s, 200, "resp={v}");
    assert_eq!(v["forwarded_to"], g.b.as_str(), "响应面回 forwarded_to=B");
    let mid = v["message_id"].as_i64().unwrap();
    // carol 收到：id=响应 id、from=B 侧 alice 行 id（非 A 侧）、level/body 正确
    let got = poll(&g, &g.b, &g.b_carol, true);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0]["id"], mid);
    assert_eq!(got[0]["from_member_id"], g.b_alice.0);
    assert_ne!(g.b_alice.0, g.a_alice.0, "两侧是不同行 id（同名不同 member 行）");
    assert_eq!(got[0]["level"], 1);
    assert_eq!(got[0]["body"], "ping");
    assert_eq!(got[0]["group_id"], g.b.as_str());
    // B 的 alice poll 亦见（from=自己，INV02 谓词自发支原生适用）
    let self_seen = poll(&g, &g.b, &g.b_alice, false);
    assert_eq!(self_seen.len(), 1);
    assert_eq!(self_seen[0]["from_member_id"], g.b_alice.0);
    // 落地行 target_group=NULL=不再二次转发（任务契约 3，直连 SQL 钉列值）
    let tg: Option<String> = {
        let db = g.app.db.blocking_lock();
        db.query_row(
            "SELECT target_group FROM messages WHERE id = ?1",
            rusqlite::params![mid],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert!(tg.is_none(), "落地行 target_group 必为 NULL");
}

#[test]
fn cg02_source_group_untouched() {
    let g = setup();
    let (s, _) = forward(&g, &g.a_alice, &g.b, "gone", 0);
    assert_eq!(s, 200);
    // A 的 messages 表零新增行（TestApp 直连句柄，最直接的断言）
    let n: i64 = {
        let db = g.app.db.blocking_lock();
        db.query_row(
            "SELECT COUNT(*) FROM messages WHERE group_id = ?1",
            rusqlite::params![g.a.as_str()],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(n, 0, "A 不落消息行");
    // A 两成员 poll/stream 均不可见、unread 全 0（零游标零未读动作）
    for m in [&g.a_alice, &g.a_bob] {
        assert!(poll(&g, &g.a, m, false).is_empty(), "A 群不得见转发行");
    }
    let (s, st) = g.app.req("GET", &format!("/v1/groups/{}/status", g.a), None, Some(g.a_bob.clone()));
    assert_eq!(s, 200);
    for mem in st["members"].as_array().unwrap() {
        assert_eq!(mem["unread"].as_i64().unwrap(), 0, "A 群 unread 不动");
    }
    let (_, sv) = g.app.req(
        "GET",
        &format!("/v1/groups/{}/stream?after=0&timeout=0.05", g.a),
        None,
        Some(g.a_alice.clone()),
    );
    assert_eq!(sv["messages"].as_array().unwrap().len(), 0, "stream 同样无行");
}

#[test]
fn cg03_no_same_name_in_target_is_404_zero_audit() {
    let g = setup();
    g.app.set_admin_token(TOK);
    let before = business_rows(&audit_all(&g));
    // bob(A 成员) → B 无同名 bob：404 member_not_found，A/B 均零审计新增
    let (s, v) = forward(&g, &g.a_bob, &g.b, "ghost", 0);
    assert_eq!(s, 404);
    assert_eq!(v["error"], "member_not_found");
    assert_eq!(business_rows(&audit_all(&g)).len(), before.len(), "404 不留任何审计");
    // 目标群不存在：校验序第一关 404 group_not_found，同样零留痕
    let (s, v) = forward(&g, &g.a_alice, "no-such-gid", "x", 0);
    assert_eq!(s, 404);
    assert_eq!(v["error"], "group_not_found");
    assert_eq!(business_rows(&audit_all(&g)).len(), before.len(), "group_not_found 亦零留痕");
}

#[test]
fn cg04_audit_pair_exact() {
    let g = setup();
    g.app.set_admin_token(TOK);
    let (s, v) = forward(&g, &g.a_alice, &g.b, "TOPSECRET-BODY", 1);
    assert_eq!(s, 200);
    let mid = v["message_id"].as_i64().unwrap();
    let all = audit_all(&g);
    let fwd: Vec<&Value> = all.iter().filter(|e| e["action"] == "forward").collect();
    let snd: Vec<&Value> = all.iter().filter(|e| e["action"] == "send").collect();
    // 两行成对且仅这一对（join/group_create/notify 等不含 forward/send）
    assert_eq!(fwd.len(), 1);
    assert_eq!(snd.len(), 1, "跨群只留 B 侧一条 send，A 侧不产生 send 行");
    assert_eq!(fwd[0]["gid"], g.a.as_str(), "forward 行记 A 群");
    assert_eq!(fwd[0]["member_id"], g.a_alice.0);
    assert_eq!(fwd[0]["detail"]["target_group"], g.b.as_str());
    assert_eq!(fwd[0]["detail"]["msg_in_target"], mid, "成对锚点=响应 id");
    assert_eq!(snd[0]["gid"], g.b.as_str(), "send 行记 B 群");
    assert_eq!(snd[0]["member_id"], g.b_alice.0, "B 侧埋点主体=M_b");
    assert_eq!(snd[0]["detail"]["msg_id"], mid);
    assert_eq!(snd[0]["detail"]["level"], 1);
    assert_eq!(snd[0]["detail"]["size"], 14, "detail 记 size=字节数（send 同形制）");
    // INV08：两行 detail 均不含正文
    for e in fwd.iter().chain(snd.iter()) {
        assert!(!e["detail"].to_string().contains("TOPSECRET"), "正文禁入审计面");
    }
}

#[test]
fn cg05_webhook_fanout_in_target_only() {
    let g = setup();
    let (s, _) = g.app.req(
        "POST",
        &format!("/v1/groups/{}/notify", g.b),
        Some(json!({"url": "https://hook.test/carol"})),
        Some(g.b_carol.clone()),
    );
    assert_eq!(s, 200);
    let (s, _) = g.app.req(
        "POST",
        &format!("/v1/groups/{}/notify", g.a),
        Some(json!({"url": "https://hook.test/bob"})),
        Some(g.a_bob.clone()),
    );
    assert_eq!(s, 200);
    let (s, _) = forward(&g, &g.a_alice, &g.b, "yo cross", 0);
    assert_eq!(s, 200);
    // worker tick=真实 1s（MockClock 冻结不影响 tick），3s 封顶等首投
    let t0 = Instant::now();
    let posts: Vec<CapturedPost> = loop {
        let p = g.app.hook.posts.lock().unwrap().clone();
        if !p.is_empty() {
            break p;
        }
        assert!(t0.elapsed() < Duration::from_secs(3), "超时未收到 B 侧投递");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(posts.len(), 1, "仅 B 侧订阅者被 fan-out");
    assert_eq!(posts[0].url, "https://hook.test/carol");
    // 线格式 from=alice（B 侧同名实体）、群名=B 群名
    assert_eq!(posts[0].body, "mhpigeon[beta]: alice→all yo cross");
    let hdr = |n: &str| posts[0].headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
    assert_eq!(hdr("X-Pigeon-Group").as_deref(), Some(g.b.as_str()));
    assert_eq!(hdr("X-Pigeon-From").as_deref(), Some(g.b_alice.0.to_string().as_str()));
    assert!(posts.iter().all(|p| p.url != "https://hook.test/bob"), "A 侧订阅者不收");
}

#[test]
fn cg06_rate_limit_counts_b_bucket() {
    let g = setup();
    for i in 0..60 {
        let (s, v) = forward(&g, &g.a_alice, &g.b, &format!("m{i}"), 0);
        assert_eq!(s, 200, "第 {i} 条跨群应 200，实际 {v}");
    }
    let (s, v) = forward(&g, &g.a_alice, &g.b, "boom", 0);
    assert_eq!(s, 429, "B 桶打满第 61 条应 429，实际 {v}");
    assert_eq!(v["error"], "rate_limited");
    // 同刻 A 桶普通 send 不受影响（A 侧身份窗独立；429 也不留痕）
    let (s, v) = g.app.req(
        "POST",
        &format!("/v1/groups/{}/messages", g.a),
        Some(json!({"body": "normal", "level": 0})),
        Some(g.a_alice.clone()),
    );
    assert_eq!(s, 200, "A 桶正常 send 不得被 B 桶打满拖累，实际 {v}");
}
