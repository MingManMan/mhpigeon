//! P2-7 全链大剧本：一条链跑完 P0+P1+P2 主能力——建群/双 join/webhook 注册/
//! INV07 block 双侧挂账/stream 秒收/ack 同清/progress/locks 空表/人回信触发
//! webhook 投递/PATCH settings 真实通路配 admin_token/admin Bearer invite reset/
//! 旧 invite 失效——收尾以 GET /v1/audit 的 action 序列相对顺序（子序列判定，
//! 允许穿插行）。progress 不审计不占序（D-P2-d）；第二条 send 为穿插行。
use super::common::TestApp;
use serde_json::{json, Value};
use std::thread::sleep;
use std::time::{Duration, Instant};

fn join(app: &TestApp, gid: &str, inv: &str, name: &str, kind: &str) -> (i64, String) {
    let (s, v) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": inv, "name": name, "kind": kind})),
        None,
    );
    assert_eq!(s, 200, "join {name} 应成功: {v}");
    (v["member_id"].as_i64().unwrap(), v["secret"].as_str().unwrap().to_string())
}

fn send(app: &TestApp, gid: &str, who: (i64, String), body: Value) -> i64 {
    let (s, v) = app.req("POST", &format!("/v1/groups/{gid}/messages"), Some(body), Some(who));
    assert_eq!(s, 200, "send 应成功: {v}");
    v["message_id"].as_i64().unwrap()
}

fn status(app: &TestApp, gid: &str, who: (i64, String)) -> Value {
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(who));
    assert_eq!(s, 200);
    v
}

fn member(st: &Value, id: i64) -> Value {
    st["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == json!(id))
        .cloned()
        .unwrap_or(Value::Null)
}

fn hdr<'a>(hs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    hs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn poll_until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let t0 = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "poll_until 超时: {what}");
        sleep(Duration::from_millis(100));
    }
}

/// actions 是否为 seq 的子序列（顺序保持、允许穿插）。
fn is_subsequence(seq: &[&str], actions: &[&str]) -> bool {
    let mut it = actions.iter();
    seq.iter().all(|w| it.any(|a| a == w))
}

#[test]
fn full_chain_p0_p1_p2_with_audit_order() {
    let app = TestApp::start();
    const TOK: &str = "full-chain-admin-token-0123"; // 16..=256 字符

    // ---- 建群 + 人/agent 双 join（人侧拿 secret）----
    let (s, g) = app.req("POST", "/v1/groups", Some(json!({"name": "full-chain"})), None);
    assert_eq!(s, 200);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let human = join(&app, &gid, &inv, "mh", "human");
    let agent = join(&app, &gid, &inv, "bot", "agent");
    assert!(!human.1.is_empty() && !agent.1.is_empty(), "join 必回发一次性 secret");

    // ---- agent 注册 webhook（MockHook 消费端）----
    let (s, v) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/notify"),
        Some(json!({"url": "https://hook.test/bot"})),
        Some(agent.clone()),
    );
    assert_eq!(s, 200, "notify 注册应成功: {v}");
    assert_eq!(v["notify_url"], "https://hook.test/bot");

    // ---- P1 block：agent→人 level=2 ----
    let mid = send(&app, &gid, agent.clone(), json!({"body": "please handle", "to": human.0, "level": 2}));

    // ---- 人 stream 秒收（不等满窗；INV02 谓词第四处 + INV11 不碰位点）----
    let t0 = Instant::now();
    let (s, v) = app.req(
        "GET",
        &format!("/v1/groups/{gid}/stream?after=0&timeout=3"),
        None,
        Some(human.clone()),
    );
    assert_eq!(s, 200);
    assert!(t0.elapsed() < Duration::from_secs(2), "stream 应立即投递新消息");
    let msgs = v["messages"].as_array().unwrap().clone();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0]["id"], json!(mid));
    assert_eq!(msgs[0]["level"], 2);

    // ---- 双侧挂账：收方 pending_blocks / 发方 awaiting_reply 同源（INV07）----
    let st = status(&app, &gid, human.clone());
    assert_eq!(member(&st, human.0)["pending_blocks"].as_array().unwrap().clone(), vec![json!(mid)]);
    let st = status(&app, &gid, agent.clone());
    assert_eq!(
        st["awaiting_reply"].as_array().unwrap().clone(),
        vec![json!({"msg_id": mid, "to": human.0})]
    );

    // ---- 人 ack → 双侧同清 ----
    let (s, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/acks"),
        Some(json!({"message_id": mid})),
        Some(human.clone()),
    );
    assert_eq!(s, 200);
    let st = status(&app, &gid, human.clone());
    assert!(member(&st, human.0)["pending_blocks"].as_array().unwrap().is_empty());
    let st = status(&app, &gid, agent.clone());
    assert!(st["awaiting_reply"].as_array().unwrap().is_empty(), "ack 后发方挂账同清");

    // ---- progress：人报、agent 读最新 ----
    let (s, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/progress"),
        Some(json!({"text": "block cleared", "pct": 100})),
        Some(human.clone()),
    );
    assert_eq!(s, 200);
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/progress"), None, Some(agent.clone()));
    assert_eq!(s, 200);
    let es = v["entries"].as_array().unwrap().clone();
    assert_eq!(es.len(), 1);
    assert_eq!(es[0]["member_name"], "mh");
    assert_eq!(es[0]["text"], "block cleared");
    assert_eq!(es[0]["pct"], 100);

    // ---- locks：无人占资源=空表 ----
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/locks"), None, Some(human.clone()));
    assert_eq!(s, 200);
    assert_eq!(v["resources"].as_array().unwrap().len(), 0);

    // ---- 人回信（第二条 send，广播）→ agent 的 webhook 收到投递（INV10 至少一次）----
    let mid2 = send(&app, &gid, human.clone(), json!({"body": "got it"}));
    let post = poll_until("hook 收到回信投递", || {
        let posts = app.hook.posts.lock().unwrap();
        posts.iter().find(|p| p.url == "https://hook.test/bot").cloned()
    });
    assert_eq!(post.body.trim(), "mhpigeon[full-chain]: mh→all got it");
    assert_eq!(hdr(&post.headers, "X-Pigeon-Event"), Some("message"));
    assert_eq!(hdr(&post.headers, "X-Pigeon-Group"), Some(gid.as_str()));
    assert_eq!(hdr(&post.headers, "X-Pigeon-Msg-Id"), Some(mid2.to_string().as_str()));
    assert_eq!(hdr(&post.headers, "X-Pigeon-From"), Some(human.0.to_string().as_str()));
    assert_eq!(hdr(&post.headers, "X-Pigeon-Level"), Some("0"));

    // ---- PATCH settings 走真实配置通路设 admin_token（INV12 write-only）----
    let (s, v) = app.req(
        "PATCH",
        &format!("/v1/groups/{gid}/settings"),
        Some(json!({"admin_token": TOK})),
        Some(human.clone()),
    );
    assert_eq!(s, 200);
    assert_eq!(v["admin_token"], "***", "已配置回显必为掩码");

    // ---- admin Bearer invite/reset → 旧 invite 失效 ----
    let (s, v) = app.req_bearer_post(&format!("/v1/groups/{gid}/invite/reset"), Some(TOK));
    assert_eq!(s, 200, "reset 应 200: {v}");
    let new_inv = v["invite_token"].as_str().unwrap().to_string();
    assert_eq!(new_inv.len(), 32);
    assert_ne!(new_inv, inv);
    let (s, v) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": inv, "name": "ghost", "kind": "agent"})),
        None,
    );
    assert_eq!(s, 401, "旧 invite 必失效");
    assert_eq!(v["error"], "invite_invalid");

    // ---- 收尾：audit action 序列相对顺序（子序列判定，允许穿插行）----
    let (s, v) = app.req_bearer(&format!("/v1/audit?gid={gid}&limit=500"), Some(TOK));
    assert_eq!(s, 200, "admin Bearer 审计读应 200: {v}");
    let mut entries = v["entries"].as_array().unwrap().clone();
    entries.reverse(); // 响应 id desc → 转正序
    let actions: Vec<&str> = entries.iter().map(|e| e["action"].as_str().unwrap()).collect();
    // progress 不审计不占序（D-P2-d）；第二条 send 是穿插行，不进目标序。
    // 红证据留档：首版曾把 "progress" 写入 want 跑红于本断言（2026-12-06）。
    let want = [
        "group_create", "join", "join", "notify_set", "send", "ack",
        "setting_change", "invite_reset",
    ];
    assert!(is_subsequence(&want, &actions), "audit 顺序应含目标子序列 {want:?}，实得 {actions:?}");
    assert_eq!(actions.iter().filter(|a| **a == "send").count(), 2, "block+回信两条 send");
    assert!(!actions.contains(&"audit_read"), "首查不应含自身 audit_read（读后写入）");

    // 载荷抽查：send/ack/setting_change/invite_reset 各行 detail 形状
    let row = |act: &str, nth: usize| -> Value {
        entries.iter().filter(|e| e["action"] == act).nth(nth).cloned().unwrap()
    };
    assert_eq!(row("send", 0)["detail"], json!({"msg_id": mid, "to": human.0, "level": 2, "size": 13}));
    assert_eq!(row("send", 1)["detail"]["level"], 0);
    assert_eq!(row("send", 1)["detail"]["to"], Value::Null);
    assert_eq!(row("ack", 0)["detail"], json!({"msg_ids": [mid], "mode": "one"}));
    assert_eq!(row("notify_set", 0)["detail"], json!({"url": "https://hook.test/bot"}));
    let sc = row("setting_change", 0);
    assert_eq!(sc["detail"], json!({"key": "admin_token", "changed": true}));
    assert!(!v.to_string().contains(TOK), "INV12：审计响应全文不得含 admin_token 明文");
    let ir = row("invite_reset", 0);
    assert_eq!(ir["detail"], json!({"by": "admin"}));
    assert_eq!(ir["member_id"], Value::Null);
}
