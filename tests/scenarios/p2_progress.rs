//! P2-3（D-P2-d）：progress 上报/查询端点集成测试（GUI 进度视图数据源，不审计）。
use mhpigeon::clock::Clock;
use serde_json::json;

use super::common::TestApp;

fn setup2() -> (TestApp, String, Vec<(i64, String)>) {
    let app = TestApp::start();
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name":"p"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let mut ms = Vec::new();
    for n in ["a", "b"] {
        let (_, v) = app.req(
            "POST",
            &format!("/v1/groups/{gid}/members"),
            Some(json!({"invite":&inv,"name":n,"kind":"agent"})),
            None,
        );
        ms.push((
            v["member_id"].as_i64().unwrap(),
            v["secret"].as_str().unwrap().to_string(),
        ));
    }
    (app, gid, ms)
}
fn report(app: &TestApp, gid: &str, who: (i64, String), body: serde_json::Value) -> (u16, serde_json::Value) {
    app.req("POST", &format!("/v1/groups/{gid}/progress"), Some(body), Some(who))
}
fn entries(app: &TestApp, gid: &str, who: (i64, String)) -> Vec<serde_json::Value> {
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/progress"), None, Some(who));
    assert_eq!(s, 200);
    v["entries"].as_array().unwrap().clone()
}

#[test]
fn report_and_readback() {
    let (app, gid, ms) = setup2();
    let (s, v) = report(&app, &gid, ms[0].clone(), json!({"text":"done half","pct":50}));
    assert_eq!(s, 200);
    assert!(v["id"].as_i64().is_some(), "id 缺失: {v}");
    assert_eq!(v["gid"].as_str().unwrap(), gid.as_str());
    assert_eq!(v["member_id"].as_i64().unwrap(), ms[0].0);
    assert_eq!(v["text"], "done half");
    assert_eq!(v["pct"], 50);
    assert_eq!(v["created_at"].as_i64().unwrap(), app.clock.now_ms() as i64);
    let es = entries(&app, &gid, ms[0].clone());
    assert_eq!(es.len(), 1);
    assert_eq!(es[0]["id"], v["id"]);
    assert_eq!(es[0]["member_name"], "a");
    assert_eq!(es[0]["text"], "done half");
    assert_eq!(es[0]["pct"], 50);
}

#[test]
fn latest_per_member_only() {
    let (app, gid, ms) = setup2();
    report(&app, &gid, ms[0].clone(), json!({"text":"v1","pct":10}));
    let (_, v2) = report(&app, &gid, ms[0].clone(), json!({"text":"v2","pct":20}));
    report(&app, &gid, ms[1].clone(), json!({"text":"b1"}));
    let es = entries(&app, &gid, ms[0].clone());
    assert_eq!(es.len(), 2, "a 只回最新 + b 一条");
    // ORDER BY p.id：a 的最新行(id2) 在前、b 行(id3) 在后
    assert_eq!(es[0]["member_id"].as_i64().unwrap(), ms[0].0);
    assert_eq!(es[0]["id"], v2["id"], "a 须是最新一次上报");
    assert_eq!(es[0]["text"], "v2");
    assert_eq!(es[0]["pct"], 20);
    assert_eq!(es[1]["member_name"], "b");
    assert_eq!(es[1]["text"], "b1");
    assert!(es[1]["pct"].is_null());
}

#[test]
fn progress_validation() {
    let (app, gid, ms) = setup2();
    for bad in [
        json!({"text":"  "}),
        json!({"text":"x","pct":101}),
        json!({"text":"x","pct":-1}),
    ] {
        let (s, _) = report(&app, &gid, ms[0].clone(), bad.clone());
        assert_eq!(s, 400, "body={bad}");
    }
    // 0/100 边界收
    for ok in [json!({"text":"lo","pct":0}), json!({"text":"hi","pct":100})] {
        let (s, _) = report(&app, &gid, ms[0].clone(), ok.clone());
        assert_eq!(s, 200, "边界 body={ok} 应 200");
    }
    // pct 省略→200 且回读 null；text 存 trim 值
    let (s, v) = report(&app, &gid, ms[0].clone(), json!({"text":"  no pct  "}));
    assert_eq!(s, 200);
    assert!(v["pct"].is_null());
    assert_eq!(v["text"], "no pct", "存 text.trim()");
    let es = entries(&app, &gid, ms[0].clone());
    assert_eq!(es.len(), 1, "非法 POST 不得留行，a 最新只剩这一条");
    assert_eq!(es[0]["text"], "no pct");
    assert!(es[0]["pct"].is_null());
}

#[test]
fn progress_cross_group_isolation() {
    let (app, gid, ms) = setup2();
    let (s, _) = report(&app, &gid, ms[0].clone(), json!({"text":"in g1"}));
    assert_eq!(s, 200);
    // 第二组：同 invite 手法，成员 c 只属 gid2
    let (_, g2) = app.req("POST", "/v1/groups", Some(json!({"name":"q"})), None);
    let gid2 = g2["group_id"].as_str().unwrap().to_string();
    let inv2 = g2["invite_token"].as_str().unwrap().to_string();
    let (_, v) = app.req(
        "POST",
        &format!("/v1/groups/{gid2}/members"),
        Some(json!({"invite":&inv2,"name":"c","kind":"agent"})),
        None,
    );
    let c = (v["member_id"].as_i64().unwrap(), v["secret"].as_str().unwrap().to_string());
    // c 鉴权 GET gid/progress：成员不属于该群 → 404 member_not_found（MemberCtx 律）
    let (s, e) = app.req("GET", &format!("/v1/groups/{gid}/progress"), None, Some(c.clone()));
    assert_eq!(s, 404);
    assert_eq!(e["error"], "member_not_found");
    // c 也 POST 不进 gid（同 404，鉴权先于 store）
    let (s, _) = report(&app, &gid, c.clone(), json!({"text":"steal"}));
    assert_eq!(s, 404);
    // gid2 自己的 progress 为空——查不到 gid 的行
    let es = entries(&app, &gid2, c);
    assert!(es.is_empty(), "gid2 entries 须空: {es:?}");
}
