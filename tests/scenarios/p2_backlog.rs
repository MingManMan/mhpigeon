//! P2-5 存量债收编场景：422 旁路→400 bad_request（src/http/json.rs 统一包装）、
//! PATCH settings 未知键 400 零写痕、online 窗口动态化（settings.online_window_s
//! 闭区间 5..=3600，缺键回退 90——窗内判据 `<=` 含端点承现实现，边界钉死于 90_000/90_001）。
use super::common::TestApp;
use serde_json::{json, Value};

fn join(app: &TestApp, gid: &str, inv: &str, name: &str) -> (i64, String) {
    let (_, m) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": inv, "name": name, "kind": "agent"})),
        None,
    );
    (
        m["member_id"].as_i64().unwrap(),
        m["secret"].as_str().unwrap().to_string(),
    )
}

/// 一组两成员（C 项须看非请求者的 last_seen——请求者自己被鉴权心跳永远推到 now）。
fn setup2(app: &TestApp) -> (String, (i64, String), (i64, String)) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": "backlog-g"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let a = join(app, &gid, &inv, "alice");
    let b = join(app, &gid, &inv, "bob");
    (gid, a, b)
}

fn patch(app: &TestApp, gid: &str, body: Value, mem: &(i64, String)) -> (u16, Value) {
    app.req("PATCH", &format!("/v1/groups/{gid}/settings"), Some(body), Some(mem.clone()))
}

fn st(app: &TestApp, gid: &str, mem: &(i64, String)) -> (u16, Value) {
    app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(mem.clone()))
}

fn member(v: &Value, id: i64) -> &Value {
    v["members"].as_array().unwrap().iter().find(|m| m["id"] == json!(id)).unwrap()
}

#[test]
fn json_deser_failure_field_missing_is_400_bad_request() {
    let app = TestApp::start();
    let (gid, a, _) = setup2(&app);
    // 合法 JSON 但缺 MsgReq 必填 body：原 422 {"detail"} 旁路收编为 400 {"error"}。
    let (s, v) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/messages"),
        Some(json!({"no_body": 1})),
        Some(a.clone()),
    );
    assert_eq!(s, 400, "字段级缺失=400 bad_request（不再是 422）");
    assert_eq!(v["error"], "bad_request");
    assert!(v.get("detail").is_none(), "错误响应单一形态：不得残留 detail 键");
}

#[test]
fn json_syntax_error_truncated_body_is_400_bad_request() {
    let app = TestApp::start();
    let (gid, a, _) = setup2(&app);
    // 截断的非法 JSON 语法（send_json 发不出，走 req_raw 原文体）。
    let (s, v) = app.req_raw(
        "POST",
        &format!("/v1/groups/{gid}/messages"),
        "{\"body\": \"hi",
        Some(a.clone()),
    );
    assert_eq!(s, 400, "语法错体=400 bad_request（不再是 422）");
    assert_eq!(v["error"], "bad_request");
    assert!(v.get("detail").is_none());
}

#[test]
fn patch_settings_unknown_key_rejected_400_zero_write() {
    let app = TestApp::start();
    let (gid, a, _) = setup2(&app);
    assert_eq!(patch(&app, &gid, json!({"rate_limit_per_min": 60}), &a).0, 200, "基线 rate=60");
    let (s, v) = patch(&app, &gid, json!({"rate_limit_per_min": 30, "hack": 1}), &a);
    assert_eq!(s, 400, "未知键不得静默忽略");
    assert_eq!(v["error"], "bad_request");
    // 零写痕取证：合法单键 PATCH 的生效快照回显 rate 仍 60（被拒请求里的 30 未写入）。
    let (s2, v2) = patch(&app, &gid, json!({"webhook_allow_private": "1"}), &a);
    assert_eq!(s2, 200);
    assert_eq!(v2["rate_limit_per_min"], 60, "未知键被拒=整体零写痕，含同请求内合法键");
}

#[test]
fn online_default_window_90s_boundary_pinned() {
    let app = TestApp::start();
    let (gid, a, b) = setup2(&app);
    // b 认证请求即心跳（MockClock 冻结）→ b.last_seen=now。
    assert_eq!(st(&app, &gid, &b).0, 200);
    app.clock.advance(89_000);
    let (_, v) = st(&app, &gid, &a);
    assert_eq!(member(&v, b.0)["online"], json!(true), "89s 窗内 online");
    app.clock.advance(1_000); // diff=90_000：`<=` 含端点（现实现语义钉死，未变更）
    let (_, v) = st(&app, &gid, &a);
    assert_eq!(member(&v, b.0)["online"], json!(true), "90s 整含端点 online（<= 语义）");
    app.clock.advance(1); // diff=90_001
    let (_, v) = st(&app, &gid, &a);
    assert_eq!(member(&v, b.0)["online"], json!(false), "90s+1ms 越窗 offline");
}

#[test]
fn online_window_tunable_via_settings_with_audit() {
    let app = TestApp::start();
    app.set_admin_token("tk");
    let (gid, a, b) = setup2(&app);
    // 闭区间 5..=3600 之外一律 400 且零写痕（校验先于取锁，承 INV09 律）。
    for bad in [json!({"online_window_s": 4}), json!({"online_window_s": 3601})] {
        let (s, v) = patch(&app, &gid, bad.clone(), &a);
        assert_eq!(s, 400, "越界必拒: {bad}");
        assert_eq!(v["error"], "bad_request");
    }
    let (s, v) = patch(&app, &gid, json!({"online_window_s": 10}), &a);
    assert_eq!(s, 200);
    assert_eq!(v["online_window_s"], 10, "回显=生效快照，含新键");
    assert_eq!(st(&app, &gid, &b).0, 200, "b 心跳定格 now");
    app.clock.advance(9_000);
    let (_, v) = st(&app, &gid, &a);
    assert_eq!(member(&v, b.0)["online"], json!(true), "窗=10s 时 9s 仍 online");
    app.clock.advance(2_000); // 累计 11s
    let (_, v) = st(&app, &gid, &a);
    assert_eq!(member(&v, b.0)["online"], json!(false), "窗=10s 时 11s offline");
    // audit：setting_change 照记；缺键 old=回退默认 90。
    let (_, av) = app.req_bearer(&format!("/v1/audit?gid={gid}&limit=100"), Some("tk"));
    let rows: Vec<&Value> = av["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "setting_change" && e["detail"]["key"] == "online_window_s")
        .collect();
    assert_eq!(rows.len(), 1, "两次被拒 400 不留痕，仅成功 PATCH 一行");
    assert_eq!(rows[0]["detail"], json!({"key": "online_window_s", "old": 90, "new": 10}));
}
