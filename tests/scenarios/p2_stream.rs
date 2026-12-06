use super::common::TestApp;
use serde_json::json;
use std::time::Instant;

fn setup3() -> (TestApp, String, Vec<(i64, String)>) {
    let app = TestApp::start();
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name":"s"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let mut ms = Vec::new();
    for n in ["a", "b", "c"] {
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
fn send(app: &TestApp, gid: &str, from: (i64,String), body: &str, to: Option<i64>) {
    let b = match to { Some(t) => json!({"body":body,"to":t,"level":0}), None => json!({"body":body,"level":0}) };
    let (s, _) = app.req("POST", &format!("/v1/groups/{gid}/messages"), Some(b), Some(from));
    assert_eq!(s, 200);
}

#[test]
fn stream_delivers_new_message_quickly() {
    let (app, gid, ms) = setup3();
    send(&app, &gid, ms[0].clone(), "s1", None);
    let t0 = Instant::now();
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/stream?after=0&timeout=3"), None, Some(ms[2].clone()));
    assert_eq!(s, 200);
    assert!(t0.elapsed().as_millis() < 1500, "elapsed {:?}", t0.elapsed());
    let msgs = v["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0]["body"], "s1");
}
#[test]
fn stream_does_not_advance_cursor() {
    let (app, gid, ms) = setup3();
    send(&app, &gid, ms[0].clone(), "keep", None);
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/stream?after=0&timeout=2"), None, Some(ms[1].clone()));
    assert_eq!(s, 200);
    assert_eq!(v["messages"].as_array().unwrap().len(), 1);
    // poll（默认 ack）仍能拿到同一条 = stream 未推位点（INV01 隔离）
    let (s2, v2) = app.req("GET", &format!("/v1/groups/{gid}/messages"), None, Some(ms[1].clone()));
    assert_eq!(s2, 200);
    assert_eq!(v2["messages"].as_array().unwrap().len(), 1);
}
#[test]
fn stream_respects_dm_visibility() {
    let (app, gid, ms) = setup3();
    send(&app, &gid, ms[2].clone(), "secret-to-a", Some(ms[0].0)); // c→a DM
    let (_, va) = app.req("GET", &format!("/v1/groups/{gid}/stream?after=0&timeout=0.4"), None, Some(ms[0].clone()));
    assert_eq!(va["messages"].as_array().unwrap().len(), 1);
    let (_, vb) = app.req("GET", &format!("/v1/groups/{gid}/stream?after=0&timeout=0.4"), None, Some(ms[1].clone()));
    assert_eq!(vb["messages"].as_array().unwrap().len(), 0); // b 看不见
}
#[test]
fn stream_after_filter() {
    let (app, gid, ms) = setup3();
    send(&app, &gid, ms[0].clone(), "m1", None);
    let (_, v) = app.req("GET", &format!("/v1/groups/{gid}/stream?after=0&timeout=0.4"), None, Some(ms[1].clone()));
    let id = v["messages"].as_array().unwrap()[0]["id"].as_i64().unwrap();
    let (_, v2) = app.req("GET", &format!("/v1/groups/{gid}/stream?after={id}&timeout=0.4"), None, Some(ms[1].clone()));
    assert_eq!(v2["messages"].as_array().unwrap().len(), 0);
}
#[test]
fn stream_bad_params() {
    let (app, gid, ms) = setup3();
    for q in ["", "?after=-1", "?after=abc", "?after=0&timeout=abc", "?after=0&timeout=NaN"] {
        let (s, _) = app.req("GET", &format!("/v1/groups/{gid}/stream{q}"), None, Some(ms[0].clone()));
        assert_eq!(s, 400, "query={q}");
    }
}
#[test]
fn stream_empty_waits_full_window() {
    let (app, gid, ms) = setup3();
    let t0 = Instant::now();
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/stream?after=0&timeout=0.3"), None, Some(ms[0].clone()));
    let dt = t0.elapsed();
    assert_eq!(s, 200);
    assert_eq!(v["messages"].as_array().unwrap().len(), 0);
    assert!(dt.as_millis() >= 250, "waited {dt:?}");
}
