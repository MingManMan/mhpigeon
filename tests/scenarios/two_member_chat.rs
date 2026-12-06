use super::common::TestApp;
use serde_json::{json, Value};

fn join(app: &TestApp, gid: &str, inv: &str, name: &str, kind: &str) -> (i64, String) {
    let (s, v) = app.req("POST", &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": inv, "name": name, "kind": kind})), None);
    assert_eq!(s, 200);
    (v["member_id"].as_i64().unwrap(), v["secret"].as_str().unwrap().to_string())
}
fn send(app: &TestApp, gid: &str, from: (i64, String), body: &str, to: Option<i64>, level: i64) -> Value {
    let (s, v) = app.req("POST", &format!("/v1/groups/{gid}/messages"),
        Some(json!({"body": body, "to": to, "level": level})), Some(from));
    assert_eq!(s, 200, "send failed: {v}");
    v
}
fn recv(app: &TestApp, gid: &str, who: (i64, String)) -> Vec<Value> {
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/messages"), None, Some(who));
    assert_eq!(s, 200);
    v["messages"].as_array().unwrap().clone()
}

#[test]
fn full_acceptance_scenario() {
    let app = TestApp::start();
    // 1 建群
    let (s, g) = app.req("POST", "/v1/groups", Some(json!({"name": "验收群"})), None);
    assert_eq!(s, 200);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    // 2 三成员入群（agent/human/agent）
    let a = join(&app, &gid, &inv, "alice", "agent");
    let b = join(&app, &gid, &inv, "bob", "human");
    let c = join(&app, &gid, &inv, "carol", "agent");
    // 3 错误邀请被拒
    let (s, _) = app.req("POST", &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": "wrong", "name": "eve", "kind": "agent"})), None);
    assert_eq!(s, 401);
    // 4 广播：b、c 都收到
    send(&app, &gid, a.clone(), "大家好", None, 0);
    assert_eq!(recv(&app, &gid, b.clone()).len(), 1);
    assert_eq!(recv(&app, &gid, c.clone()).len(), 1);
    // 5 DM 仅参与方可见：a→b 私聊，c 看不到，a 可见自己发的
    send(&app, &gid, a.clone(), "私密话", Some(b.0), 0);
    let got_b = recv(&app, &gid, b.clone());
    assert_eq!(got_b.len(), 1);
    assert_eq!(got_b[0]["body"], "私密话");
    assert!(recv(&app, &gid, c.clone()).is_empty(), "DM 泄漏给了 carol");
    let got_a = recv(&app, &gid, a.clone());
    assert_eq!(got_a.iter().filter(|m| m["body"] == "私密话").count(), 1);
    // 6 block 消息 + ack
    let blk = send(&app, &gid, a.clone(), "请回执", Some(b.0), 2);
    let mid = blk["message_id"].as_i64().unwrap();
    let (s, _) = app.req("POST", &format!("/v1/groups/{gid}/acks"),
        Some(json!({"message_id": mid})), Some(b.clone()));
    assert_eq!(s, 200);
    // b 拉取这条（先位点推进跳过已收？blk 是新消息 b 还没 poll 过）
    // 注：acks 不推进位点（回执≠消费），poll 应仍见；acked_at 列冻结恒 null（D-READ-d），
    // ack 事实在 msg_reads（per-成员账，D-READ-c①）。
    let (s2, v2) = app.req("GET", &format!("/v1/groups/{gid}/messages?ack=false"), None, Some(b.clone()));
    assert_eq!(s2, 200);
    let blk_seen = v2["messages"].as_array().unwrap().iter()
        .find(|m| m["id"] == mid).expect("ack 后消息应仍可拉取");
    assert!(blk_seen["acked_at"].is_null(), "acked_at 列冻结恒 null（D-READ-d）");
    // 7 鉴权负面：假 secret 401；缺头 401
    let (s, _) = app.req("GET", &format!("/v1/groups/{gid}/messages"), None, Some((a.0, "bogus".into())));
    assert_eq!(s, 401);
    let (s, _) = app.req("GET", &format!("/v1/groups/{gid}/messages"), None, None);
    assert_eq!(s, 401);
    // 8 status：3 成员全在线（心跳=任意鉴权请求），unread 数值合理
    let (s, st) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(a.clone()));
    assert_eq!(s, 200);
    let ms = st["members"].as_array().unwrap();
    assert_eq!(ms.len(), 3);
    assert!(ms.iter().all(|m| m["online"] == true));
    // 9 尺寸上限：>64KB 拒 400
    let big = "x".repeat(65537);
    let (s, _) = app.req("POST", &format!("/v1/groups/{gid}/messages"),
        Some(json!({"body": big})), Some(a.clone()));
    assert_eq!(s, 400);
    // 10 限流：推进时钟清空旧窗口后，一分钟窗口内第 61 条 429，再推进 61s 恢复
    app.clock.advance(120_000);
    for _ in 0..60 {
        let (s, _) = app.req("POST", &format!("/v1/groups/{gid}/messages"),
            Some(json!({"body": "m"})), Some(a.clone()));
        assert_eq!(s, 200);
    }
    let (s, _) = app.req("POST", &format!("/v1/groups/{gid}/messages"),
        Some(json!({"body": "m"})), Some(a.clone()));
    assert_eq!(s, 429);
    app.clock.advance(61_000);
    let (s, _) = app.req("POST", &format!("/v1/groups/{gid}/messages"),
        Some(json!({"body": "m"})), Some(a.clone()));
    assert_eq!(s, 200);
    // 10.5（剧本笔误修正，见报告"偏离"）：清账——步骤 10 的 61 条广播对 b/c 均可见，
    // 但 b/c 自步骤 5 后未 poll 过：b 位点=2（步骤 6 的 ack=false 变体不推进位点，
    // 其对 b 可见的 DM blk 仍在位点后），c 位点=1（步骤 5 拉空未写位点；两条 DM 对 c 不可见）。
    // 先 drain 建立基线，顺带验证"限流期广播消息全员可见、位点按成员独立推进"。
    assert_eq!(recv(&app, &gid, b.clone()).len(), 62, "b 应见 61 广播 + 1 条未消费 DM(blk)");
    assert_eq!(recv(&app, &gid, c.clone()).len(), 61, "c 应见 61 广播，DM 不可见");
    // 11 广播跨成员位点独立：新广播只有未读者可见
    app.clock.advance(120_000);
    send(&app, &gid, a.clone(), "第二轮", None, 0);
    assert_eq!(recv(&app, &gid, b.clone()).len(), 1);
    assert_eq!(recv(&app, &gid, c.clone()).len(), 1);
    assert_eq!(recv(&app, &gid, b.clone()).len(), 0, "位点独立且只进不退");
}

#[test]
fn ack_query_param_is_strictly_parsed() {
    let app = TestApp::start();
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": "g"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let a = join(&app, &gid, &inv, "a", "agent");
    let b = join(&app, &gid, &inv, "b", "agent");
    send(&app, &gid, a.clone(), "m", None, 0);
    // 乱值 → 400 bad_request，且绝不影响位点
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/messages?ack=banana"), None, Some(b.clone()));
    assert_eq!(s, 400);
    assert_eq!(v["error"], "bad_request");
    // false 合法不推进；true 合法且推进
    assert_eq!(recv(&app, &gid, b.clone()).len(), 1); // 默认 true 消费
    let (s2, v2) = app.req("GET", &format!("/v1/groups/{gid}/messages?ack=false"), None, Some(b.clone()));
    assert_eq!(s2, 200);
    assert!(v2["messages"].as_array().unwrap().is_empty());
    assert!(!recv(&app, &gid, a.clone()).is_empty(), "发送方 a 的位点不受 b 影响");
}
