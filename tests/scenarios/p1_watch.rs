use super::common::TestApp;
use serde_json::json;

fn setup2() -> (TestApp, String, (i64, String), (i64, String)) {
    let app = TestApp::start();
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name":"w"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let join = |app: &TestApp, n: &str| {
        let (_, v) = app.req(
            "POST",
            &format!("/v1/groups/{gid}/members"),
            Some(json!({"invite":&inv,"name":n,"kind":"agent"})),
            None,
        );
        (
            v["member_id"].as_i64().unwrap(),
            v["secret"].as_str().unwrap().to_string(),
        )
    };
    // 任务书原样 `(app, gid, join(&app,..), join(&app,..))` 在元组内先移 app 再借用，E0505/E0382；
    // 机械修正为先求成员再组元组，语义不变。
    let ra = join(&app, "a");
    let rb = join(&app, "b");
    (app, gid, ra, rb)
}

#[test]
fn lease_http_roundtrip_and_conflict() {
    let (app, gid, a, _b) = setup2();
    let (s, v) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/lease"),
        Some(json!({"holder_id":"h1"})),
        Some(a.clone()),
    );
    assert_eq!(s, 200);
    assert!(v["expires_at"].is_i64());
    let (s2, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/lease"),
        Some(json!({"holder_id":"h2"})),
        Some(a.clone()),
    );
    assert_eq!(s2, 409); // 他人活跃租约
    let (s3, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/lease/release"),
        Some(json!({"holder_id":"h2"})),
        Some(a.clone()),
    );
    assert_eq!(s3, 409); // 非持有者不能释放
    let (s4, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/lease/release"),
        Some(json!({"holder_id":"h1"})),
        Some(a.clone()),
    );
    assert_eq!(s4, 200);
}

#[test]
fn watch_returns_pending_message_immediately() {
    let (app, gid, a, b) = setup2();
    let (_, m) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/messages"),
        Some(json!({"body":"喂","to":b.0})),
        Some(a.clone()),
    );
    let mid = m["message_id"].as_i64().unwrap();
    let t0 = std::time::Instant::now();
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/watch?holder=s1&timeout=5"), None, Some(b.clone()));
    assert_eq!(s, 200);
    let msgs = v["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0]["id"], mid);
    assert!(t0.elapsed().as_millis() < 900, "有待读消息应即时返回，实等 {:?}", t0.elapsed());
}

#[test]
fn watch_times_out_empty_when_no_messages() {
    let (app, gid, _a, b) = setup2();
    let t0 = std::time::Instant::now();
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/watch?holder=s1&timeout=0.4"), None, Some(b.clone()));
    assert_eq!(s, 200);
    assert!(v["messages"].as_array().unwrap().is_empty());
    let el = t0.elapsed();
    assert!(el.as_millis() >= 350 && el.as_secs() < 3, "应等满预算≈0.4s 再空手回，实际 {el:?}");
}

#[test]
fn watch_second_holder_is_bumped_409() {
    let (app, gid, _a, b) = setup2();
    // 先占：短 timeout watch 结束后租约仍活跃（MockClock 冻结，TTL 不过期）
    let (s0, _) = app.req("GET", &format!("/v1/groups/{gid}/watch?holder=s1&timeout=0.1"), None, Some(b.clone()));
    assert_eq!(s0, 200);
    let (s, e) = app.req("GET", &format!("/v1/groups/{gid}/watch?holder=s2&timeout=0.1"), None, Some(b.clone()));
    assert_eq!(s, 409);
    assert_eq!(e["error"], "lease_held");
    // holder 必填
    let (s2, _) = app.req("GET", &format!("/v1/groups/{gid}/watch?timeout=0.1"), None, Some(b.clone()));
    assert_eq!(s2, 400);
}

#[test]
fn status_shows_watching_and_last_seen() {
    let (app, gid, a, b) = setup2();
    let (_, st0) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(a.clone()));
    assert_eq!(st0["members"][1]["watching"], false);
    assert!(st0["members"][1]["last_seen"].is_i64(), "join 已算心跳");
    app.req("POST", &format!("/v1/groups/{gid}/lease"), Some(json!({"holder_id":"s1"})), Some(b.clone()));
    let (_, st1) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(a.clone()));
    assert_eq!(st1["members"][1]["watching"], true);
    assert_eq!(st1["members"][1]["watch_holder"], "s1");
    app.req("POST", &format!("/v1/groups/{gid}/lease/release"), Some(json!({"holder_id":"s1"})), Some(b.clone()));
    let (_, st2) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(a.clone()));
    assert_eq!(st2["members"][1]["watching"], false);
    assert!(st2["members"][1]["watch_holder"].is_null());
}
