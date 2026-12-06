//! P2-6 场景：admin 邀请码重置——鉴权三态、新旧码换发、404 时序（先鉴权后查群）、审计落痕。
use super::common::TestApp;
use serde_json::json;

/// 建一组，返回 (gid, 旧 invite)。
fn setup_group(app: &TestApp) -> (String, String) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": "reset-g"})), None);
    (
        g["group_id"].as_str().unwrap().to_string(),
        g["invite_token"].as_str().unwrap().to_string(),
    )
}

fn join_with(app: &TestApp, gid: &str, invite: &str, name: &str) -> (u16, serde_json::Value) {
    app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": invite, "name": name, "kind": "agent"})),
        None,
    )
}

#[test]
fn invite_reset_503_when_admin_unconfigured() {
    let app = TestApp::start();
    let (gid, _) = setup_group(&app);
    let path = format!("/v1/groups/{gid}/invite/reset");
    let (s, v) = app.req_bearer_post(&path, None);
    assert_eq!(s, 503);
    assert_eq!(v["error"], "admin_not_configured");
    // 带任意 Bearer 仍 503：未配置=未就绪，先于鉴权判定（承 audit 律）。
    let (s2, v2) = app.req_bearer_post(&path, Some("whatever"));
    assert_eq!(s2, 503);
    assert_eq!(v2["error"], "admin_not_configured");
}

#[test]
fn invite_reset_401_on_wrong_bearer() {
    let app = TestApp::start();
    app.set_admin_token("s3cr3t-admin");
    let (gid, _) = setup_group(&app);
    let path = format!("/v1/groups/{gid}/invite/reset");
    let (s, v) = app.req_bearer_post(&path, None);
    assert_eq!(s, 401);
    assert_eq!(v["error"], "admin_unauthorized");
    let (s2, v2) = app.req_bearer_post(&path, Some("wrong-token"));
    assert_eq!(s2, 401);
    assert_eq!(v2["error"], "admin_unauthorized");
}

#[test]
fn invite_reset_rotates_token_and_invalidates_old() {
    let app = TestApp::start();
    app.set_admin_token("adm");
    let (gid, old_invite) = setup_group(&app);
    let (s, v) = app.req_bearer_post(&format!("/v1/groups/{gid}/invite/reset"), Some("adm"));
    assert_eq!(s, 200);
    let new_invite = v["invite_token"].as_str().unwrap().to_string();
    assert_eq!(new_invite.len(), 32, "同建群 invite 形制：16 字节 hex=32 字符");
    assert!(new_invite.chars().all(|h| h.is_ascii_hexdigit()));
    assert_ne!(new_invite, old_invite, "重置必须换发新码");
    // 旧码立即失效：同组再 join → 401 invite_invalid。
    let (s_old, v_old) = join_with(&app, &gid, &old_invite, "stale");
    assert_eq!(s_old, 401);
    assert_eq!(v_old["error"], "invite_invalid");
    // 新码可用：join 成功拿 secret。
    let (s_new, v_new) = join_with(&app, &gid, &new_invite, "fresh");
    assert_eq!(s_new, 200);
    assert!(v_new["secret"].is_string(), "新码入群须回发 secret");
}

#[test]
fn invite_reset_writes_audit_row() {
    let app = TestApp::start();
    app.set_admin_token("adm");
    let (gid, _) = setup_group(&app);
    app.req_bearer_post(&format!("/v1/groups/{gid}/invite/reset"), Some("adm"));
    let (s, v) = app.req_bearer("/v1/audit", Some("adm"));
    assert_eq!(s, 200);
    let hit = v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "invite_reset")
        .expect("invite_reset 必须落审计行");
    assert_eq!(hit["gid"], gid);
    assert!(hit["member_id"].is_null(), "admin 动作无成员主体");
    assert_eq!(hit["detail"]["by"], "admin");
}

#[test]
fn invite_reset_group_not_found_after_auth() {
    let app = TestApp::start();
    app.set_admin_token("adm");
    // 鉴权通过后群不存在 → 404（与 401 分离可测：错 Bearer 打不存在群仍 401）。
    let (s, v) = app.req_bearer_post("/v1/groups/nosuch/invite/reset", Some("adm"));
    assert_eq!(s, 404);
    assert_eq!(v["error"], "group_not_found");
    let (s2, _) = app.req_bearer_post("/v1/groups/nosuch/invite/reset", Some("bad"));
    assert_eq!(s2, 401, "鉴权先于存在性检查");
}
