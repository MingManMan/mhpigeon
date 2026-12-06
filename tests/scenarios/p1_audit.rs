//! P1-5 审计面场景：admin_token 鉴权、动作留痕集合/顺序、红线（detail 永不含消息正文）。
use super::common::TestApp;
use serde_json::json;

/// 建一组 + 一成员（group_create + join 两行审计已落）。
fn setup1(app: &TestApp) -> (String, (i64, String)) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": "audit-g"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let (_, m) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": inv, "name": "witness", "kind": "agent"})),
        None,
    );
    (gid, (m["member_id"].as_i64().unwrap(), m["secret"].as_str().unwrap().to_string()))
}

fn actions(v: &serde_json::Value) -> Vec<&str> {
    v["entries"].as_array().unwrap().iter().map(|e| e["action"].as_str().unwrap()).collect()
}

#[test]
fn audit_503_when_admin_token_unconfigured() {
    let app = TestApp::start();
    let (s, v) = app.req_bearer("/v1/audit", None);
    assert_eq!(s, 503);
    assert_eq!(v["error"], "admin_not_configured");
    // 带任意 Bearer 头同样 503：未配置=服务未就绪，先于鉴权判定。
    let (s2, v2) = app.req_bearer("/v1/audit", Some("whatever"));
    assert_eq!(s2, 503);
    assert_eq!(v2["error"], "admin_not_configured");
}

#[test]
fn audit_admin_token_auth_and_limit_param() {
    let app = TestApp::start();
    app.set_admin_token("s3cr3t-admin");
    let (s, v) = app.req_bearer("/v1/audit", None);
    assert_eq!(s, 401);
    assert_eq!(v["error"], "admin_unauthorized");
    let (s2, v2) = app.req_bearer("/v1/audit", Some("wrong-token"));
    assert_eq!(s2, 401);
    assert_eq!(v2["error"], "admin_unauthorized");
    let (s3, v3) = app.req_bearer("/v1/audit", Some("s3cr3t-admin"));
    assert_eq!(s3, 200);
    assert!(v3["entries"].is_array(), "响应形如 {{\"entries\":[...]}}");
    // limit 非法（<1 / 非数字）→400；>500 钳到 500 不报错。
    let (s4, _) = app.req_bearer("/v1/audit?limit=0", Some("s3cr3t-admin"));
    assert_eq!(s4, 400);
    let (s5, _) = app.req_bearer("/v1/audit?limit=abc", Some("s3cr3t-admin"));
    assert_eq!(s5, 400);
    let (s6, _) = app.req_bearer("/v1/audit?limit=-3", Some("s3cr3t-admin"));
    assert_eq!(s6, 400);
    let (s7, _) = app.req_bearer("/v1/audit?limit=99999", Some("s3cr3t-admin"));
    assert_eq!(s7, 200);
}

#[test]
fn audit_action_trail_order_and_self_read() {
    let app = TestApp::start();
    app.set_admin_token("tk");
    let (gid, mem) = setup1(&app);
    // 动作串：send（广播 level 0）→ ack → lease_acquire（不 release——本场景钉死
    // 首次查询 entries[0]=="lease_acquire"；release 埋点由 release 场景测）。
    let (_, m) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/messages"),
        Some(json!({"body": "hello", "level": 0})),
        Some(mem.clone()),
    );
    let mid = m["message_id"].as_i64().unwrap();
    let (sa, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/acks"),
        Some(json!({"message_id": mid})),
        Some(mem.clone()),
    );
    assert_eq!(sa, 200);
    let (sl, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/lease"),
        Some(json!({"holder_id": "h1"})),
        Some(mem.clone()),
    );
    assert_eq!(sl, 200);
    // —— 首次查询 ——
    let (s, v) = app.req_bearer("/v1/audit", Some("tk"));
    assert_eq!(s, 200);
    assert_eq!(
        actions(&v),
        vec!["lease_acquire", "ack", "send", "join", "group_create"],
        "desc 最新在前；首次查询返回里【不含】audit_read 自身（读后写入，钉死语义）"
    );
    let es = v["entries"].as_array().unwrap();
    // 各行 gid/member_id/detail 形状核对（action 集合的载荷证据）
    assert!(es.iter().all(|e| e["gid"] == gid.as_str()), "全部行挂本组 gid");
    assert!(es.iter().any(|e| e["member_id"].is_null()), "group_create 无操作者");
    let by = |a: &str| es.iter().find(|e| e["action"] == a).unwrap().clone();
    assert_eq!(by("group_create")["detail"], json!({"name": "audit-g"}));
    assert_eq!(by("join")["detail"], json!({"name": "witness", "kind": "agent"}));
    assert_eq!(by("join")["member_id"], mem.0);
    assert_eq!(
        by("send")["detail"],
        json!({"msg_id": mid, "to": null, "level": 0, "size": 5}),
        "send 红线载荷：msg_id/to/level/size，size=body 字节数"
    );
    assert_eq!(by("ack")["detail"], json!({"msg_ids": [mid], "mode": "one"}));
    assert_eq!(by("lease_acquire")["detail"], json!({"holder_id": "h1"}));
    // —— 第二次查询：首查自身的 audit_read 已落库，出现在最前 ——
    let (s2, v2) = app.req_bearer("/v1/audit", Some("tk"));
    assert_eq!(s2, 200);
    let e0 = &v2["entries"].as_array().unwrap()[0];
    assert_eq!(e0["action"], "audit_read", "audit_read 写入=上一次查询自身");
    assert_eq!(e0["gid"], "*", "全组查询的 audit_read 按约定记 gid=\"*\"（NOT NULL 特例）");
    assert_eq!(e0["detail"], json!({"limit": 50}), "detail 只含生效 limit");
    assert_eq!(v2["entries"].as_array().unwrap()[1]["action"], "lease_acquire");
}

#[test]
fn audit_lease_release_recorded_and_rejected_lease_not() {
    let app = TestApp::start();
    app.set_admin_token("tk");
    let (gid, mem) = setup1(&app);
    let (s1, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/lease"),
        Some(json!({"holder_id": "h1"})),
        Some(mem.clone()),
    );
    assert_eq!(s1, 200);
    let (s2, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/lease"),
        Some(json!({"holder_id": "h2"})),
        Some(mem.clone()),
    );
    assert_eq!(s2, 409, "他人活跃持有被拒");
    let (s3, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/lease/release"),
        Some(json!({"holder_id": "h2"})),
        Some(mem.clone()),
    );
    assert_eq!(s3, 409, "非持有者释放被拒");
    let (s4, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/lease/release"),
        Some(json!({"holder_id": "h1"})),
        Some(mem.clone()),
    );
    assert_eq!(s4, 200);
    let (_, v) = app.req_bearer(&format!("/v1/audit?gid={gid}"), Some("tk"));
    assert_eq!(
        actions(&v),
        vec!["lease_release", "lease_acquire", "join", "group_create"],
        "409 被拒的 acquire/release 不留动作痕（失败的操作不审计）；release 埋点在此守护"
    );
    // gid 过滤：不存在的组 → 空集
    let (s5, v5) = app.req_bearer("/v1/audit?gid=no-such-group", Some("tk"));
    assert_eq!(s5, 200);
    assert!(v5["entries"].as_array().unwrap().is_empty());
}

#[test]
fn audit_send_detail_excludes_body() {
    let app = TestApp::start();
    app.set_admin_token("tk");
    let (gid, mem) = setup1(&app);
    let secret_body = "机密正文XYZ";
    let (_, m) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/messages"),
        Some(json!({"body": secret_body, "to": mem.0, "level": 1})),
        Some(mem.clone()),
    );
    let mid = m["message_id"].as_i64().unwrap();
    let (_, v) = app.req_bearer("/v1/audit", Some("tk"));
    let serialized = v.to_string();
    assert!(!serialized.contains(secret_body), "红线：审计响应全量文本严禁含消息正文");
    assert!(serialized.contains("msg_id"), "send 留痕必须携 msg_id 供回查");
    let send = v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "send")
        .unwrap()
        .clone();
    assert_eq!(send["detail"]["msg_id"], mid);
    assert_eq!(send["detail"]["to"], mem.0, "DM 记收件人 id");
    assert_eq!(send["detail"]["level"], 1);
    assert_eq!(send["detail"]["size"], secret_body.len() as i64, "size=body 字节数");
    assert!(send["detail"].get("body").is_none(), "detail 不得含 body 键");
}
