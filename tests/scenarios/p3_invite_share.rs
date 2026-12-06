//! P3-6 allow_invite_share（settings 第六键）场景。键语义=策略闸门：值 "0" 时
//! 成员响应体任何路径不得出现 invite_token 明文；遮蔽非作废——持旧 token join 仍
//! 200（作废面不存在，诚实语义钉死）；admin invite_reset 回显不遮蔽（功能性前提，
//! DECISIONS 裁定）。实态=成员面本无 invite_token 回显面（BACKLOG 行26 终审错记已
//! 改述 close），本文件把"恒无回显面"钉成不变式：键 0/1 下各 GET 面响应体均无 token。
use super::common::TestApp;
use serde_json::{json, Value};

/// 建组+一成员，返回 (gid, 邀请码, member)。
fn setup1(app: &TestApp) -> (String, String, (i64, String)) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": "share-g"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let (_, m) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": inv, "name": "host", "kind": "agent"})),
        None,
    );
    (
        gid,
        inv,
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

fn join(app: &TestApp, gid: &str, invite: &str, name: &str) -> (u16, Value) {
    app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": invite, "name": name, "kind": "agent"})),
        None,
    )
}

/// 键仅收 "0"/"1"：其余值/类型 400 且零写痕（校验先于写入=INV09 同律）。
#[test]
fn p3_sh_patch_validation_rejects_bad_values() {
    let app = TestApp::start();
    let (gid, _, mem) = setup1(&app);
    for bad in [
        json!("2"),
        json!(""),
        json!("true"),
        json!(0),
        json!(1),
        json!(null),
        json!("01"),
    ] {
        let (s, v) = patch(&app, &gid, json!({"allow_invite_share": bad}), &mem);
        assert_eq!(s, 400, "值 {bad} 必须 400");
        assert_eq!(v["error"], "bad_request");
    }
    // 零写痕：被拒后再读快照仍回退默认 "1"（同 rate 键顺带快照面确认）。
    let (s, v) = patch(&app, &gid, json!({"rate_limit_per_min": 61}), &mem);
    assert_eq!(s, 200);
    assert_eq!(v["allow_invite_share"], "1", "被拒 400 不得留任何写痕");
}

/// 缺键回退 "1"=开（webhook_allow_private 缺键同形态）；PATCH 快照第六键恒回显生效值。
#[test]
fn p3_sh_default_on_and_snapshot_echo() {
    let app = TestApp::start();
    let (gid, _, mem) = setup1(&app);
    let (s, v) = patch(&app, &gid, json!({"rate_limit_per_min": 61}), &mem);
    assert_eq!(s, 200);
    assert_eq!(v["allow_invite_share"], "1", "缺键=缺省开，快照回显回退默认");
}

/// 开→关→开往返：快照值随行 + setting_change 审计两行（old/new 齐全，id desc 最新在前）。
#[test]
fn p3_sh_toggle_snapshot_and_audit_pair() {
    let app = TestApp::start();
    let (gid, _, mem) = setup1(&app);
    app.set_admin_token("tk");
    let (s, v) = patch(&app, &gid, json!({"allow_invite_share": "0"}), &mem);
    assert_eq!(s, 200);
    assert_eq!(v["allow_invite_share"], "0");
    let (s, v) = patch(&app, &gid, json!({"allow_invite_share": "1"}), &mem);
    assert_eq!(s, 200);
    assert_eq!(v["allow_invite_share"], "1");
    let (s, v) = app.req_bearer(&format!("/v1/audit?gid={gid}&limit=100"), Some("tk"));
    assert_eq!(s, 200);
    let sc: Vec<&Value> = v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            e["action"] == "setting_change" && e["detail"]["key"] == "allow_invite_share"
        })
        .collect();
    assert_eq!(sc.len(), 2, "两笔各一行 setting_change");
    // id DESC：最新（1←0）在前；缺键时 old=回退默认 "1"。
    assert_eq!(sc[0]["detail"], json!({"key": "allow_invite_share", "old": "0", "new": "1"}));
    assert_eq!(sc[1]["detail"], json!({"key": "allow_invite_share", "old": "1", "new": "0"}));
    assert!(sc.iter().all(|e| e["member_id"] == mem.0), "审计行记改动人");
}

/// 核心不变式（钉实态）：成员响应面恒无 invite_token 明文——键 "0" 与键 "1" 下
/// 各成员 GET 面响应体均不含 token（遮蔽点在 GET 详情/PATCH 快照"实存"的前提系
/// BACKLOG 错记；无回显面=不变式恒真，键为未来任何展示面的预留闸门）。
#[test]
fn p3_sh_no_member_echo_surface() {
    let app = TestApp::start();
    let (gid, inv, mem) = setup1(&app);
    for gate in ["0", "1"] {
        let (s, _) = patch(&app, &gid, json!({"allow_invite_share": gate}), &mem);
        assert_eq!(s, 200);
        for path in [
            format!("/v1/groups/{gid}/status"),
            format!("/v1/groups/{gid}/messages"),
            format!("/v1/groups/{gid}/stream?after=0&timeout=0.05"),
            format!("/v1/groups/{gid}/locks"),
            format!("/v1/groups/{gid}/windows"),
            format!("/v1/groups/{gid}/notify"),
        ] {
            let (s, v) = app.req("GET", &path, None, Some(mem.clone()));
            assert_eq!(s, 200, "GET {path}");
            assert!(
                !v.to_string().contains(&inv),
                "gate={gate} GET {path} 响应体泄 invite_token 明文"
            );
        }
    }
}

/// 遮蔽非作废：键 "0" 下持原 token join 仍 200——作废面不存在，封失效只能 invite_reset。
#[test]
fn p3_sh_key_zero_join_still_ok() {
    let app = TestApp::start();
    let (gid, inv, mem) = setup1(&app);
    let (s, _) = patch(&app, &gid, json!({"allow_invite_share": "0"}), &mem);
    assert_eq!(s, 200);
    let (s, v) = join(&app, &gid, &inv, "late-comer");
    assert_eq!(s, 200, "键 0 不得拦截持旧 token 入群（诚实语义）: {v}");
    assert!(v["member_id"].is_i64() && v["secret"].is_string());
}

/// admin invite_reset 面不遮蔽（裁定：admin 是换发功能的功能性前提，遮蔽=功能自杀）：
/// 键 "0" 下 reset 仍 200 回显新码，新码 join 可用、旧码照常失效（承 P2-6 契约零变化）。
#[test]
fn p3_sh_admin_reset_not_masked_under_zero() {
    let app = TestApp::start();
    let (gid, inv, mem) = setup1(&app);
    app.set_admin_token("tk");
    let (s, _) = patch(&app, &gid, json!({"allow_invite_share": "0"}), &mem);
    assert_eq!(s, 200);
    let (s, v) = app.req_bearer_post(&format!("/v1/groups/{gid}/invite/reset"), Some("tk"));
    assert_eq!(s, 200, "reset 不受键遮蔽: {v}");
    let new_inv = v["invite_token"].as_str().unwrap().to_string();
    assert_eq!(new_inv.len(), 32, "新码形制=建群同规格");
    assert_ne!(new_inv, inv);
    assert_eq!(join(&app, &gid, &new_inv, "fresh").0, 200);
    assert_eq!(join(&app, &gid, &inv, "stale").0, 401, "旧码失效律不因键 0 松动");
}
