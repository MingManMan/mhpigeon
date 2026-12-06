//! P3-1 时间窗值守声明场景：/windows 三端点四面——set/同名更新（MockClock 推进
//! updated_at 钉死）、非法 spec_json 400 零写痕、仅本人可删（删他人 403/删无行 200
//! 幂等）、审计面（window_set/window_delete 成对，detail 不含 spec_json 正文）。
//! 窗口=成员值守声明，纯声明面零行为耦合（不做自动静音，spec R1 最小语义）。
use super::common::TestApp;
use serde_json::{json, Value};

type Mem = (i64, String);

/// 建组 + 两成员：alice(agent)/bob(human)——kind 带出面要两类别都对。
fn setup2(app: &TestApp) -> (String, Mem, Mem) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": "win-g"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let mk = |gid: &str, name: &str, kind: &str| {
        let (_, m) = app.req(
            "POST",
            &format!("/v1/groups/{gid}/members"),
            Some(json!({"invite": inv, "name": name, "kind": kind})),
            None,
        );
        (
            m["member_id"].as_i64().unwrap(),
            m["secret"].as_str().unwrap().to_string(),
        )
    };
    let a = mk(&gid, "alice", "agent");
    let b = mk(&gid, "bob", "human");
    (gid, a, b)
}

fn put(app: &TestApp, gid: &str, mem: &Mem, body: Value) -> (u16, Value) {
    app.req("PUT", &format!("/v1/groups/{gid}/windows"), Some(body), Some(mem.clone()))
}
fn list(app: &TestApp, gid: &str, mem: &Mem) -> (u16, Value) {
    app.req("GET", &format!("/v1/groups/{gid}/windows"), None, Some(mem.clone()))
}
fn del(app: &TestApp, gid: &str, mem: &Mem, name: &str) -> (u16, Value) {
    app.req("DELETE", &format!("/v1/groups/{gid}/windows/{name}"), None, Some(mem.clone()))
}

#[test]
fn p3_window_set_list_update_roundtrip() {
    let app = TestApp::start();
    let (gid, a, b) = setup2(&app);
    // alice 缺 name 声明本人窗 → 200 {"ok":true}（name 缺省=本人名，handler 解析）
    let (s, v) = put(&app, &gid, &a, json!({"spec_json": "{\"days\":[1,2,3]}"}));
    assert_eq!(s, 200);
    assert_eq!(v, json!({"ok": true}));
    // GET 见本人行：name=alice、kind=agent 带出、updated_at=冻结时钟起点
    let (s, v) = list(&app, &gid, &b);
    assert_eq!(s, 200);
    let arr = v["windows"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["name"], "alice");
    assert_eq!(arr[0]["kind"], "agent", "LEFT JOIN members 带出 kind");
    assert_eq!(arr[0]["spec_json"], "{\"days\":[1,2,3]}", "spec_json 原样回显");
    assert_eq!(arr[0]["updated_at"], 1_000_000);
    // PUT 同名=更新：拨表 → updated_at 必变（钉死）；行数不增（UPSERT）
    app.clock.advance(5_000);
    let (s, _) = put(&app, &gid, &a, json!({"name": "alice", "spec_json": "{\"days\":[5]}"}));
    assert_eq!(s, 200);
    let (_, v) = list(&app, &gid, &a);
    let arr = v["windows"].as_array().unwrap();
    assert_eq!(arr.len(), 1, "同名 UPSERT 不增行");
    assert_eq!(arr[0]["updated_at"], 1_005_000, "updated_at 随注入 Clock 推进");
    assert_eq!(arr[0]["spec_json"], "{\"days\":[5]}");
    // bob(human) 本人声明 → kind 面两类区分 + ORDER BY name 确定性
    put(&app, &gid, &b, json!({"spec_json": "{}"}));
    let (_, v) = list(&app, &gid, &a);
    let got: Vec<(&str, &str)> = v["windows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| (w["name"].as_str().unwrap(), w["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(got, vec![("alice", "agent"), ("bob", "human")]);
}

#[test]
fn p3_window_bad_spec_json_400_zero_write_trace() {
    let app = TestApp::start();
    let (gid, a, _) = setup2(&app);
    // spec_json 非法 JSON → 400（store 面 serde_json::from_str::<Value> 拒）
    let (s, v) = put(&app, &gid, &a, json!({"spec_json": "{oops"}));
    assert_eq!(s, 400);
    assert_eq!(v["error"], "bad_request");
    // spec_json 缺键 → 400（crate::http::json 统一包装）
    let (s, v) = put(&app, &gid, &a, json!({"name": "alice"}));
    assert_eq!(s, 400);
    assert_eq!(v["error"], "bad_request");
    // name 全空白 → 400（trim 非空校验）
    let (s, v) = put(&app, &gid, &a, json!({"spec_json": "{}", "name": "   "}));
    assert_eq!(s, 400);
    assert_eq!(v["error"], "bad_request");
    let (_, v) = list(&app, &gid, &a);
    assert_eq!(v["windows"].as_array().unwrap().len(), 0, "400 全零写痕");
    // 终审 M-3：名实相符——被拒请求零 window 审计行
    app.set_admin_token("p3-win400-admin-token-01");
    let (_, av) = app.req_bearer(&format!("/v1/audit?gid={gid}"), Some("p3-win400-admin-token-01"));
    let n = av["entries"].as_array().unwrap().iter().filter(|e| {
        let a = e["action"].as_str().unwrap_or("");
        a == "window_set" || a == "window_delete"
    }).count();
    assert_eq!(n, 0, "400 拒收不得产生任何 window 审计行");
}

#[test]
fn p3_window_delete_self_only_and_idempotent() {
    let app = TestApp::start();
    let (gid, a, b) = setup2(&app);
    put(&app, &gid, &a, json!({"spec_json": "{}"}));
    put(&app, &gid, &b, json!({"spec_json": "{}"}));
    // bob 删 alice 的窗 → 403 forbidden；两行原样
    let (s, v) = del(&app, &gid, &b, "alice");
    assert_eq!(s, 403, "resp={v}");
    assert_eq!(v["error"], "forbidden");
    let (_, v) = list(&app, &gid, &a);
    assert_eq!(v["windows"].as_array().unwrap().len(), 2, "被拒删除不得动行");
    // 本人删 → 200 {"ok":true}
    let (s, v) = del(&app, &gid, &a, "alice");
    assert_eq!(s, 200);
    assert_eq!(v, json!({"ok": true}));
    let (_, v) = list(&app, &gid, &b);
    assert_eq!(v["windows"].as_array().unwrap().len(), 1);
    // 删无行 → 200 幂等（与 lease release 同律），行数不变、不伤他人行
    let (s, v) = del(&app, &gid, &a, "alice");
    assert_eq!(s, 200);
    assert_eq!(v, json!({"ok": true}));
    let (_, v) = list(&app, &gid, &b);
    assert_eq!(v["windows"].as_array().unwrap().len(), 1, "幂等删除不伤他人行");
}

#[test]
fn p3_window_audit_pair_and_detail_no_spec_body() {
    let app = TestApp::start();
    let (gid, a, _) = setup2(&app);
    app.set_admin_token("p3-window-admin-token-0123");
    // spec_json 正文带哨兵串——audit 全文必须无该串（detail 只记 name，不入正文）
    let (s, _) = put(&app, &gid, &a, json!({"spec_json": "{\"secret\":\"SECRETJSONBODY\"}"}));
    assert_eq!(s, 200);
    let (s, _) = del(&app, &gid, &a, "alice");
    assert_eq!(s, 200);
    let (s, v) =
        app.req_bearer(&format!("/v1/audit?gid={gid}"), Some("p3-window-admin-token-0123"));
    assert_eq!(s, 200);
    let actions: Vec<&str> = v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert!(actions.contains(&"window_set"), "actions={actions:?}");
    assert!(actions.contains(&"window_delete"), "actions={actions:?}");
    for e in v["entries"].as_array().unwrap() {
        let act = e["action"].as_str().unwrap();
        if act == "window_set" || act == "window_delete" {
            assert_eq!(e["detail"], json!({"name": "alice"}), "{act} detail=仅 name");
        }
    }
    assert!(!v.to_string().contains("SECRETJSONBODY"), "audit 全文禁含 spec_json 正文");
}
