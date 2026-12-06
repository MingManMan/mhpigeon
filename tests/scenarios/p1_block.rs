//! INV07 block 回执链的 HTTP 面：status.awaiting_reply（发方挂账）与
//! 每成员 pending_blocks（收方欠账）同源单点（msg_reads per-成员账，D-READ-c），
//! DM 场景 b ack 后两侧同时清空（收件人读=发方账结+收方账结）。
use super::common::TestApp;
use serde_json::{json, Value};

/// 从 status 响应里按成员 id 取成员对象（不依赖 members 数组下标）。
fn member(st: &Value, id: i64) -> &Value {
    st["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"].as_i64() == Some(id))
        .unwrap_or_else(|| panic!("status 无成员 {id}"))
}

#[test]
fn block_chain_visible_in_status_and_closes_on_ack() {
    let app = TestApp::start();
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": "blk"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let join = |app: &TestApp, n: &str| {
        let (_, v) = app.req(
            "POST",
            &format!("/v1/groups/{gid}/members"),
            Some(json!({"invite": &inv, "name": n, "kind": "agent"})),
            None,
        );
        (
            v["member_id"].as_i64().unwrap(),
            v["secret"].as_str().unwrap().to_string(),
        )
    };
    let a = join(&app, "a");
    let b = join(&app, "b");
    let c = join(&app, "c");
    // a → b 发 level=2（block）
    let (_, m) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/messages"),
        Some(json!({"body": "block you", "to": b.0, "level": 2})),
        Some(a.clone()),
    );
    let mid = m["message_id"].as_i64().unwrap();

    // 发方 a 视角：awaiting_reply 一条 to=b；b 的欠账=[mid]；a 自己不欠；局外人 c 不欠
    let (_, st) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(a.clone()));
    let ar = st["awaiting_reply"].as_array().unwrap().clone();
    assert_eq!(ar.len(), 1, "awaiting_reply 应恰 1 条");
    assert_eq!(ar[0]["msg_id"], mid);
    assert_eq!(ar[0]["to"], b.0);
    assert_eq!(member(&st, b.0)["pending_blocks"].as_array().unwrap().clone(), vec![json!(mid)]);
    assert!(member(&st, a.0)["pending_blocks"].as_array().unwrap().is_empty(), "自发不挂账");
    assert!(member(&st, c.0)["pending_blocks"].as_array().unwrap().is_empty(), "DM block 对局外人不可见不挂账");

    // 收方 b 自己的视角：同一事实源——b 在任何人视角的 pending_blocks 都是 [mid]，b 没发过所以 awaiting_reply 空
    let (_, stb) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(b.clone()));
    assert!(stb["awaiting_reply"].as_array().unwrap().is_empty(), "b 未发消息，无挂账");
    assert_eq!(member(&stb, b.0)["pending_blocks"].as_array().unwrap().clone(), vec![json!(mid)]);

    // b ack → 两侧同时清空（DM：msg_reads 收件人行一条事实源，D-READ-c③④ 两面同读）
    let (s2, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/acks"),
        Some(json!({"message_id": mid})),
        Some(b.clone()),
    );
    assert_eq!(s2, 200);
    let (_, st2) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(a.clone()));
    assert!(st2["awaiting_reply"].as_array().unwrap().is_empty(), "ack 后发方挂账清空");
    assert!(member(&st2, b.0)["pending_blocks"].as_array().unwrap().is_empty(), "ack 后收方欠账清空");
    let (_, stb2) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(b.clone()));
    assert!(member(&stb2, b.0)["pending_blocks"].as_array().unwrap().is_empty());
}
