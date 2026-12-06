//! P2-6.5 秘密键面：PATCH 白名单第五键 admin_token（write-only）。
//! 快照回显恒 "***"/null 二值（明文只进 require_admin 比对路径）；空串或显式
//! null=清除（DELETE 行而非写空值——空值行可被空 Bearer 穿透）；长度
//! 16..=256（字符数）闭区间外或非字符串→400 整体零写痕（校验先于取锁，INV09 同律）；
//! setting_change 审计该键 detail 只记 {"key","changed"} 无 old/new。INV12 守护
//! =inv12_admin_token_never_echoed_or_audited。
use super::common::TestApp;
use serde_json::{json, Value};

/// 合法示例 token：23 字符，含可 grep 的独特子串做「明文不外泄」取证锚点。
const TOK: &str = "s3cret-long-enough-1234";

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

/// 一组一成员（PATCH settings 须 MemberCtx）+ 群 id。
fn setup(app: &TestApp) -> (String, (i64, String)) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": "secrets-g"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let a = join(app, &gid, &inv, "alice");
    (gid, a)
}

fn patch(app: &TestApp, gid: &str, body: Value, mem: &(i64, String)) -> (u16, Value) {
    app.req("PATCH", &format!("/v1/groups/{gid}/settings"), Some(body), Some(mem.clone()))
}

fn reset(app: &TestApp, gid: &str, bearer: Option<&str>) -> (u16, Value) {
    app.req_bearer_post(&format!("/v1/groups/{gid}/invite/reset"), bearer)
}

fn audit(app: &TestApp, gid: &str, bearer: &str) -> (u16, Value) {
    app.req_bearer(&format!("/v1/audit?gid={gid}&limit=100"), Some(bearer))
}

/// INV12 守护（docs/INVARIANTS.md 钉死函数名，勿改名）。
#[test]
fn inv12_admin_token_never_echoed_or_audited() {
    let app = TestApp::start();
    let (gid, a) = setup(&app);
    let (s, v) = patch(&app, &gid, json!({"admin_token": TOK}), &a);
    assert_eq!(s, 200);
    assert_eq!(v["admin_token"], "***", "已配置回显钉死为掩码串");
    assert!(
        !serde_json::to_string(&v).unwrap().contains("s3cret"),
        "PATCH 响应全文禁含明文: {v}"
    );
    // 其余读面顺带扫毒：status 响应也不得出现该键明文。
    let (ss, sv) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(a.clone()));
    assert_eq!(ss, 200);
    assert!(!serde_json::to_string(&sv).unwrap().contains("s3cret"), "status 禁含明文");
    // audit：setting_change 行 detail 无 old/new；响应全文禁含明文。
    let (sa, av) = audit(&app, &gid, TOK);
    assert_eq!(sa, 200);
    let rows: Vec<&Value> = av["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "setting_change" && e["detail"]["key"] == "admin_token")
        .collect();
    assert_eq!(rows.len(), 1, "仅成功 PATCH 一行");
    assert_eq!(rows[0]["detail"], json!({"key": "admin_token", "changed": true}));
    assert!(
        !serde_json::to_string(&av).unwrap().contains("s3cret"),
        "audit 响应全文禁含明文: {av}"
    );
}

#[test]
fn admin_token_enables_invite_reset_and_rejects_wrong_bearer() {
    let app = TestApp::start();
    let (gid, a) = setup(&app);
    assert_eq!(reset(&app, &gid, Some(TOK)).0, 503, "基线未配置");
    assert_eq!(patch(&app, &gid, json!({"admin_token": TOK}), &a).0, 200);
    let (s, v) = reset(&app, &gid, Some(TOK));
    assert_eq!(s, 200, "正确 Bearer 放行");
    assert!(v["invite_token"].as_str().is_some_and(|t| !t.is_empty()));
    let (s2, v2) = reset(&app, &gid, Some("wrong-token-wrong-wrong"));
    assert_eq!(s2, 401);
    assert_eq!(v2["error"], "admin_unauthorized");
}

#[test]
fn clear_admin_token_via_empty_or_null_restores_503() {
    let app = TestApp::start();
    let (gid, a) = setup(&app);
    // 空串清除路。
    assert_eq!(patch(&app, &gid, json!({"admin_token": TOK}), &a).0, 200);
    let (s, v) = patch(&app, &gid, json!({"admin_token": ""}), &a);
    assert_eq!(s, 200);
    assert_eq!(v["admin_token"], Value::Null, "清除后快照=null");
    let (s2, v2) = reset(&app, &gid, Some(TOK));
    assert_eq!(s2, 503, "清除生效（行已 DELETE，空值行穿透口不存在）");
    assert_eq!(v2["error"], "admin_not_configured");
    // 显式 null 清除路。
    assert_eq!(patch(&app, &gid, json!({"admin_token": TOK}), &a).0, 200);
    assert_eq!(patch(&app, &gid, json!({"admin_token": Value::Null}), &a).1["admin_token"], Value::Null);
    assert_eq!(reset(&app, &gid, Some(TOK)).0, 503, "null 清除生效");
    // 末次重设仅为取得读审计的 Bearer；含清除行在内全部审计行禁含明文。
    assert_eq!(patch(&app, &gid, json!({"admin_token": TOK}), &a).0, 200);
    let (_, av) = audit(&app, &gid, TOK);
    let text = serde_json::to_string(&av).unwrap();
    assert!(!text.contains("s3cret"), "含清除行在内全部审计行禁含明文");
    let n = av["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "setting_change" && e["detail"]["key"] == "admin_token")
        .count();
    assert_eq!(n, 5, "设/空清/设/null清/设 五行，清与设同权落审计");
}

#[test]
fn bad_admin_token_values_rejected_400_zero_write() {
    let app = TestApp::start();
    let (gid, a) = setup(&app);
    let bad = [
        json!({"admin_token": "abc"}), // 短于 16
        json!({"admin_token": "a".repeat(257)}), // 长于 256
        json!({"admin_token": 123}), // 非字符串非 null
        json!({"admin_token": {"k": 1}}), // 非字符串非 null
        json!({"admin_token": "short", "rate_limit_per_min": 0}), // 混键任一非法整体拒
        json!({"admin_token": "short", "hack": 1}), // 未知键+非法值
    ];
    for b in bad {
        let (s, v) = patch(&app, &gid, b.clone(), &a);
        assert_eq!(s, 400, "必拒: {b}");
        assert_eq!(v["error"], "bad_request");
    }
    // 零写痕取证①：全程未配置 → reset 仍 503。
    assert_eq!(reset(&app, &gid, Some(TOK)).0, 503);
    // 零写痕取证②：已设原值不被被拒请求覆盖（长度边界含端点：16/256 合法）。
    let t16 = "0123456789abcdef";
    assert_eq!(patch(&app, &gid, json!({"admin_token": t16}), &a).0, 200);
    assert_eq!(patch(&app, &gid, json!({"admin_token": "z".repeat(256)}), &a).0, 200);
    assert_eq!(patch(&app, &gid, json!({"admin_token": "no"}), &a).0, 400);
    assert_eq!(reset(&app, &gid, Some(&"z".repeat(256))).0, 200, "末次成功写=256 长值，被拒请求零覆盖");
    assert_eq!(reset(&app, &gid, Some(t16)).0, 401, "更早原值已被 256 长值正常替换（非被拒请求所为）");
}
