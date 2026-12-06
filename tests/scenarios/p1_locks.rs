//! P1-6 资源登记（INV06）场景：/locks 三端点全链（登记→抢位 409→列表→越权 403→
//! 本人释放→槽位重开）+ 严格参数（空白值/非数字路径参数 400，查无 404）
//! + 审计侧（成功留痕 resource_register/resource_release，被拒 409/403 不产审计行）。
use super::common::TestApp;
use serde_json::{json, Value};

type Mem = (i64, String);

/// 建一组 + 两成员 a/b。
fn setup2(app: &TestApp) -> (String, Mem, Mem) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": "locks-g"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let mk = |name: &str| {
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
    };
    let a = mk("alice");
    let b = mk("bob");
    (gid, a, b)
}

fn reg(app: &TestApp, gid: &str, mem: &Mem, body: Value) -> (u16, Value) {
    app.req("POST", &format!("/v1/groups/{gid}/locks"), Some(body), Some(mem.clone()))
}

fn rel(app: &TestApp, gid: &str, mem: &Mem, id: &str) -> (u16, Value) {
    app.req("POST", &format!("/v1/groups/{gid}/locks/{id}/release"), None, Some(mem.clone()))
}

fn locks(app: &TestApp, gid: &str, mem: &Mem) -> (u16, Value) {
    app.req("GET", &format!("/v1/groups/{gid}/locks"), None, Some(mem.clone()))
}

#[test]
fn inv06_locks_full_chain() {
    let app = TestApp::start();
    let (gid, a, b) = setup2(&app);
    // a 登记 → 200，响应 = Resource JSON（键名按表义列名）
    let (s1, v1) = reg(&app, &gid, &a, json!({"type": "device", "value": "macbook-01", "note": "front desk"}));
    assert_eq!(s1, 200);
    assert_eq!(v1["id"], 1);
    assert_eq!(v1["gid"], gid.as_str());
    assert_eq!(v1["member_id"], a.0);
    assert_eq!(v1["rtype"], "device");
    assert_eq!(v1["rvalue"], "macbook-01");
    assert_eq!(v1["note"], "front desk", "note 回显");
    // b 抢同三元组 → 409 slot_taken
    let (s2, v2) = reg(&app, &gid, &b, json!({"type": "device", "value": "macbook-01"}));
    assert_eq!(s2, 409);
    assert_eq!(v2["error"], "slot_taken");
    // 列表 len=1（任何成员可见）
    let (s3, v3) = locks(&app, &gid, &b);
    assert_eq!(s3, 200);
    assert_eq!(v3["resources"].as_array().unwrap().len(), 1);
    assert_eq!(v3["resources"][0]["id"], 1);
    // 非登记人释放 → 403 forbidden；槽位不受影响
    let (s4, v4) = rel(&app, &gid, &b, "1");
    assert_eq!(s4, 403);
    assert_eq!(v4["error"], "forbidden");
    // 登记人本人释放 → 200 {}
    let (s5, v5) = rel(&app, &gid, &a, "1");
    assert_eq!(s5, 200);
    assert_eq!(v5, json!({}));
    // 列表 len=0
    let (_, v6) = locks(&app, &gid, &a);
    assert_eq!(v6["resources"].as_array().unwrap().len(), 0);
    // 释放后 b 登记同三元组 → 200（槽位重开、新持有者）
    let (s7, v7) = reg(&app, &gid, &b, json!({"type": "device", "value": "macbook-01"}));
    assert_eq!(s7, 200);
    assert_eq!(v7["id"], 2, "新行新 id，历史行保留");
    assert_eq!(v7["member_id"], b.0);
    assert!(v7["note"].is_null(), "note 缺省=null");
}

#[test]
fn inv06_locks_bad_input_and_not_found() {
    let app = TestApp::start();
    let (gid, a, _b) = setup2(&app);
    // 空 type / 空白 value → 400 bad_request（store 校验面直通）
    let (s1, v1) = reg(&app, &gid, &a, json!({"type": "", "value": "x"}));
    assert_eq!(s1, 400);
    assert_eq!(v1["error"], "bad_request");
    let (s2, v2) = reg(&app, &gid, &a, json!({"type": "device", "value": "   "}));
    assert_eq!(s2, 400);
    assert_eq!(v2["error"], "bad_request");
    // 缺 type 字段 = JSON 反序列化失败——P2-5 起 422 旁路收编为 400 bad_request
    // （src/http/json.rs 统一包装，见 DECISIONS；原钉死 422 已按新契约改写）。
    // 400 面 = 字段在但空/空白（store 校验，上面已测）。
    let (s3, v3) = reg(&app, &gid, &a, json!({"value": "x"}));
    assert_eq!(s3, 400);
    assert_eq!(v3["error"], "bad_request");
    let (_, v4) = locks(&app, &gid, &a);
    assert_eq!(v4["resources"].as_array().unwrap().len(), 0, "400 全不落库");
    // 路径参数非数字 → 400 bad_request（Query 同款严格纪律）
    let (s5, v5) = rel(&app, &gid, &a, "abc");
    assert_eq!(s5, 400);
    assert_eq!(v5["error"], "bad_request");
    // 不存在 id → 404 resource_not_found
    let (s6, v6) = rel(&app, &gid, &a, "999");
    assert_eq!(s6, 404);
    assert_eq!(v6["error"], "resource_not_found");
    // 二次释放（已释放行）→ 404
    reg(&app, &gid, &a, json!({"type": "key", "value": "k1"}));
    assert_eq!(rel(&app, &gid, &a, "1").0, 200);
    let (s7, v7) = rel(&app, &gid, &a, "1");
    assert_eq!(s7, 404);
    assert_eq!(v7["error"], "resource_not_found");
}

#[test]
fn inv06_locks_audit_trail_and_rejected_leave_no_trace() {
    let app = TestApp::start();
    app.set_admin_token("tk");
    let (gid, a, b) = setup2(&app);
    // 序列：a 登记 200 → b 抢位 409 → b 越权释放 403 → a 释放 200 → b 登记 200
    assert_eq!(reg(&app, &gid, &a, json!({"type": "device", "value": "macbook-01"})).0, 200);
    assert_eq!(reg(&app, &gid, &b, json!({"type": "device", "value": "macbook-01"})).0, 409);
    assert_eq!(rel(&app, &gid, &b, "1").0, 403);
    assert_eq!(rel(&app, &gid, &a, "1").0, 200);
    assert_eq!(reg(&app, &gid, &b, json!({"type": "device", "value": "macbook-01"})).0, 200);
    let (s, v) = app.req_bearer(&format!("/v1/audit?gid={gid}&limit=100"), Some("tk"));
    assert_eq!(s, 200);
    let es = v["entries"].as_array().unwrap();
    let cnt = |a_: &str| es.iter().filter(|e| e["action"] == a_).count();
    assert_eq!(cnt("resource_register"), 2, "两次成功登记各留一痕");
    assert_eq!(cnt("resource_release"), 1, "一次成功释放留一痕");
    assert_eq!(
        cnt("resource_register") + cnt("resource_release"),
        3,
        "resource_* 痕总数=3：被拒的 409/403 不产审计行"
    );
    let by = |act: &str, id: i64| {
        es.iter()
            .find(|e| e["action"] == act && e["detail"]["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(
        by("resource_register", 1)["detail"],
        json!({"id": 1, "type": "device", "value": "macbook-01"}),
        "register 痕 detail={{id,type,value}}（value=资源标识符非消息正文，可入审计）"
    );
    assert_eq!(by("resource_register", 1)["member_id"], a.0, "痕挂操作者");
    assert_eq!(by("resource_release", 1)["detail"], json!({"id": 1}));
    assert_eq!(by("resource_register", 2)["member_id"], b.0);
}
