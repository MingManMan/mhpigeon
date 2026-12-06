mod common;
use common::TestApp;
use serde_json::json;
#[test]
fn two_member_chat_smoke() {
    let app = TestApp::start();
    let (s, g) = app.req("POST", "/v1/groups", Some(json!({"name":"demo"})), None);
    assert_eq!(s, 200);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let (s, ja) = app.req("POST", &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite":inv,"name":"alice","kind":"agent"})), None);
    assert_eq!(s, 200);
    let (s, jb) = app.req("POST", &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite":inv,"name":"bob","kind":"human"})), None);
    assert_eq!(s, 200);
    let a_id = ja["member_id"].as_i64().unwrap();
    let a_sec = ja["secret"].as_str().unwrap().to_string();
    let b_id = jb["member_id"].as_i64().unwrap();
    let b_sec = jb["secret"].as_str().unwrap().to_string();
    assert_eq!(ja["secret"].as_str().unwrap().len(), 64);
    let (s, m) = app.req("POST", &format!("/v1/groups/{gid}/messages"),
        Some(json!({"body":"你好","level":0})), Some((a_id, a_sec.clone())));
    assert_eq!(s, 200);
    let mid = m["message_id"].as_i64().unwrap();
    let (s, got) = app.req("GET", &format!("/v1/groups/{gid}/messages"), None, Some((b_id, b_sec.clone())));
    assert_eq!(s, 200);
    assert_eq!(got["messages"].as_array().unwrap().len(), 1);
    assert_eq!(got["messages"][0]["body"], "你好");
    let (s, got2) = app.req("GET", &format!("/v1/groups/{gid}/messages"), None, Some((b_id, b_sec.clone())));
    assert_eq!(s, 200);
    assert!(got2["messages"].as_array().unwrap().is_empty(), "位点默认推进");
    let (s, _) = app.req("POST", &format!("/v1/groups/{gid}/acks"),
        Some(json!({"message_id":mid})), Some((b_id, b_sec.clone())));
    assert_eq!(s, 200);
    let (s, st) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some((b_id, b_sec.clone())));
    assert_eq!(s, 200);
    assert_eq!(st["members"].as_array().unwrap().len(), 2);
    let bob = &st["members"][0]; // alice id=1 排前？——b 是 id2，取 members[1]
    assert_eq!(st["members"][0]["name"], "alice");
    assert_eq!(st["members"][1]["name"], "bob");
    assert_eq!(bob["online"], true);
    assert_eq!(bob["unread"], 0);
    let (s, _) = app.req("GET", &format!("/v1/groups/{gid}/messages"), None, None);
    assert_eq!(s, 401);
    let (s, h) = app.req("GET", "/healthz", None, None);
    assert_eq!(s, 200);
    assert_eq!(h, "ok");
}
