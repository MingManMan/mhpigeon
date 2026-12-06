//! P1-7 限额动态化场景：PATCH /v1/groups/{gid}/settings 运行时改限额——
//! send 生效（rate/bytes）、越界矩阵钉死、校验先于写入（400 无半改动态）、
//! setting_change 全量审计（每改一键一行，被拒不落痕）。
//! MockClock 冻结=限流窗口永在当下，429 必现；setup 只建群/入群不发信，窗口基线=0
//! （P1 audit 场景 61 条基线教训：先数窗口内已有条数再断言）。
use super::common::TestApp;
use serde_json::{json, Value};

/// 建一组 + 一成员（p1_audit 同款手法；不发任何消息 → 限流窗口基线 0）。
fn setup1(app: &TestApp) -> (String, (i64, String)) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": "limit-g"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let (_, m) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": inv, "name": "tuner", "kind": "agent"})),
        None,
    );
    (
        gid,
        (
            m["member_id"].as_i64().unwrap(),
            m["secret"].as_str().unwrap().to_string(),
        ),
    )
}

fn patch(app: &TestApp, gid: &str, body: Value, mem: &(i64, String)) -> (u16, Value) {
    app.req(
        "PATCH",
        &format!("/v1/groups/{gid}/settings"),
        Some(body),
        Some(mem.clone()),
    )
}

fn send(app: &TestApp, gid: &str, body: String, mem: &(i64, String)) -> (u16, Value) {
    app.req(
        "POST",
        &format!("/v1/groups/{gid}/messages"),
        Some(json!({"body": body})),
        Some(mem.clone()),
    )
}

#[test]
fn patch_rate_limit_takes_effect_on_send_immediately() {
    let app = TestApp::start();
    let (gid, mem) = setup1(&app);
    let (s, v) = patch(&app, &gid, json!({"rate_limit_per_min": 2}), &mem);
    assert_eq!(s, 200);
    assert_eq!(v["rate_limit_per_min"], 2, "回显新值");
    assert_eq!(v["message_max_bytes"], 65536, "回显=生效快照，含未改键");
    // 冻结窗：同人第 1、2 条 200，第 3 条 429
    assert_eq!(send(&app, &gid, "m1".into(), &mem).0, 200);
    assert_eq!(send(&app, &gid, "m2".into(), &mem).0, 200);
    let (s3, v3) = send(&app, &gid, "m3".into(), &mem);
    assert_eq!(s3, 429, "rate=2 后同窗第 3 条必 429");
    assert_eq!(v3["error"], "rate_limited");
}

#[test]
fn patch_max_bytes_boundary_enforced() {
    let app = TestApp::start();
    let (gid, mem) = setup1(&app);
    let (s, v) = patch(&app, &gid, json!({"message_max_bytes": 1024}), &mem);
    assert_eq!(s, 200);
    assert_eq!(v["message_max_bytes"], 1024);
    assert_eq!(v["rate_limit_per_min"], 60, "未改键回显出厂生效值");
    let (so, vo) = send(&app, &gid, "x".repeat(1025), &mem);
    assert_eq!(so, 400, "1025 字节越界→400");
    assert_eq!(vo["error"], "message_too_large");
    assert_eq!(send(&app, &gid, "x".repeat(1024), &mem).0, 200, "边界 1024 放行");
}

#[test]
fn patch_range_matrix_rejects_out_of_bounds() {
    let app = TestApp::start();
    let (gid, mem) = setup1(&app);
    for body in [
        json!({"rate_limit_per_min": 0}),          // 下界外（闭区间 1..=10000）
        json!({"rate_limit_per_min": 10001}),      // 上界外
        json!({"message_max_bytes": 1023}),        // 下界外（闭区间 1024..=1048576）
        json!({"message_max_bytes": 1048577}),     // 上界外
        json!({}),                                 // 至少含一键，空 body 拒
        json!({"rate_limit_per_min": 5, "message_max_bytes": 1048577}), // 合法+非法=整体拒
    ] {
        let (s, v) = patch(&app, &gid, body.clone(), &mem);
        assert_eq!(s, 400, "越界/空 body 必 400: {body}");
        assert_eq!(v["error"], "bad_request");
    }
    // 合法侧闭区间边界放行——钉死 1/10000、1024/1048576 含端点
    let (sl, _) = patch(&app, &gid, json!({"rate_limit_per_min": 1, "message_max_bytes": 1024}), &mem);
    assert_eq!(sl, 200, "下边界 1/1024 合法");
    let (sh, _) = patch(&app, &gid, json!({"rate_limit_per_min": 10000, "message_max_bytes": 1048576}), &mem);
    assert_eq!(sh, 200, "上边界 10000/1048576 合法");
}

#[test]
fn patch_rejected_mixed_leaves_old_values_intact() {
    let app = TestApp::start();
    let (gid, mem) = setup1(&app);
    let (s1, _) = patch(&app, &gid, json!({"rate_limit_per_min": 3, "message_max_bytes": 4096}), &mem);
    assert_eq!(s1, 200, "基线：rate=3, bytes=4096");
    // mixed：合法 rate=7 + 非法 bytes → 400，rate 不得半改成 7
    let (s2, _) = patch(&app, &gid, json!({"rate_limit_per_min": 7, "message_max_bytes": 1048577}), &mem);
    assert_eq!(s2, 400);
    // 再 PATCH 合法键，快照回显 rate 仍 3 = 被拒请求一个键都没落库
    let (s3, v3) = patch(&app, &gid, json!({"message_max_bytes": 2048}), &mem);
    assert_eq!(s3, 200);
    assert_eq!(v3["rate_limit_per_min"], 3, "校验先于写入：被拒请求内的合法键也不得写");
    assert_eq!(v3["message_max_bytes"], 2048);
}

#[test]
fn patch_setting_change_audit_one_row_per_key() {
    let app = TestApp::start();
    app.set_admin_token("tk");
    let (gid, mem) = setup1(&app);
    assert_eq!(patch(&app, &gid, json!({"rate_limit_per_min": 2}), &mem).0, 200); // 60→2
    assert_eq!(patch(&app, &gid, json!({"message_max_bytes": 1024}), &mem).0, 200); // 65536→1024
    assert_eq!(
        patch(&app, &gid, json!({"rate_limit_per_min": 5, "message_max_bytes": 2048}), &mem).0,
        200
    ); // 2→5, 1024→2048
    assert_eq!(patch(&app, &gid, json!({"rate_limit_per_min": 0}), &mem).0, 400); // 被拒不留痕
    let (s, v) = app.req_bearer(&format!("/v1/audit?gid={gid}&limit=100"), Some("tk"));
    assert_eq!(s, 200);
    let sc: Vec<&Value> = v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "setting_change")
        .collect();
    assert_eq!(sc.len(), 4, "行数=成功 PATCH 的键数；越界被拒不落痕");
    // id 倒序最新在前；同一请求内写入序固定 rate 先 bytes 后 → desc 下 bytes 在前
    assert_eq!(sc[0]["detail"], json!({"key": "message_max_bytes", "old": 1024, "new": 2048}));
    assert_eq!(sc[1]["detail"], json!({"key": "rate_limit_per_min", "old": 2, "new": 5}));
    assert_eq!(sc[2]["detail"], json!({"key": "message_max_bytes", "old": 65536, "new": 1024}));
    assert_eq!(sc[3]["detail"], json!({"key": "rate_limit_per_min", "old": 60, "new": 2}));
    assert!(sc.iter().all(|e| e["gid"] == gid.as_str()), "审计行挂请求的 gid");
    assert!(
        sc.iter().all(|e| e["member_id"] == mem.0),
        "审计行记改动人 member_id"
    );
}
