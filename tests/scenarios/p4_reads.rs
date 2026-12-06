//! F3/D-READ-e：status members[] 他人元素新字段 my_unread_by_them（我发的、该成员尚无
//! msg_reads 行的消息数，DM+广播都算；本人行无此字段）。断言方向钉死=请求者 own sends。
use super::common::TestApp;
use serde_json::{json, Value};

type Mem = (i64, String);

fn setup(app: &TestApp, names: &[&str]) -> (String, String, Vec<Mem>) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name":"rd"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let mut ms = Vec::new();
    for n in names {
        let (_, v) = app.req(
            "POST",
            &format!("/v1/groups/{gid}/members"),
            Some(json!({"invite":&inv,"name":n,"kind":"agent"})),
            None,
        );
        assert!(v["member_id"].as_i64().is_some(), "join {n}: {v}");
        ms.push((v["member_id"].as_i64().unwrap(), v["secret"].as_str().unwrap().to_string()));
    }
    (gid, inv, ms)
}

/// 发消息返回 msg_id；to=None 广播。
fn send(app: &TestApp, gid: &str, from: &Mem, body: &str, to: Option<i64>) -> i64 {
    let b = match to {
        Some(t) => json!({"body":body,"to":t,"level":0}),
        None => json!({"body":body,"level":0}),
    };
    let (s, v) = app.req("POST", &format!("/v1/groups/{gid}/messages"), Some(b), Some(from.clone()));
    assert_eq!(s, 200, "send {body}");
    v["message_id"].as_i64().unwrap()
}

fn status(app: &TestApp, gid: &str, who: &Mem) -> Value {
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/status"), None, Some(who.clone()));
    assert_eq!(s, 200);
    v
}

fn member(st: &Value, id: i64) -> &Value {
    st["members"].as_array().unwrap().iter().find(|m| m["id"] == json!(id)).unwrap()
}

fn ack(app: &TestApp, gid: &str, who: &Mem, mid: i64) {
    let (s, v) = app.req("POST", &format!("/v1/groups/{gid}/acks"), Some(json!({"message_id":mid})), Some(who.clone()));
    assert_eq!(s, 200, "ack {mid}: {v}");
}

#[test]
fn status_my_unread_by_them_counts_others_reads() {
    let app = TestApp::start();
    let (gid, _, ms) = setup(&app, &["a", "b", "c"]);
    let (a, b, c) = (&ms[0], &ms[1], &ms[2]);
    let bc = send(&app, &gid, a, "bc1", None); // a 广播
    send(&app, &gid, a, "dm-to-b", Some(b.0)); // a→b DM（B 裁定：c 不可见→不计 c 账，死账根治）
    // a 视角：b 欠 2（广播+DM 都可见）、c 欠 1（仅广播；他人间 DM 不挂死账）
    let sa = status(&app, &gid, a);
    assert_eq!(member(&sa, b.0)["my_unread_by_them"], json!(2), "b 未读 a 的 2 条");
    assert_eq!(member(&sa, c.0)["my_unread_by_them"], json!(1), "c 只欠可见的广播（B 裁定）");
    // 方向钉死：以 b 身份请求——b 没发过任何消息 → a/c 元素恒 0，与 b 欠 a 的 2 条无关
    let sb = status(&app, &gid, b);
    assert_eq!(member(&sb, a.0)["my_unread_by_them"], json!(0), "请求者 own sends 口径");
    assert_eq!(member(&sb, c.0)["my_unread_by_them"], json!(0));
    // b ack 广播 1 条 → a 视角 b=1（DM 仍欠）、c 不受影响=1（per-成员账）
    ack(&app, &gid, b, bc);
    let sa2 = status(&app, &gid, a);
    assert_eq!(member(&sa2, b.0)["my_unread_by_them"], json!(1), "b 读了广播只剩 DM 欠账");
    assert_eq!(member(&sa2, c.0)["my_unread_by_them"], json!(1), "c 与 b 的 ack 无关（per-成员账）");
}

#[test]
fn status_new_member_history_not_counted() {
    let app = TestApp::start();
    let (gid, inv, ms) = setup(&app, &["a", "b"]);
    let a = &ms[0];
    // 历史=广播（D-READ-b 回填覆盖可见消息；入群前"他人间 DM"不在回填集、又按 D-READ-e
    // 无可见性谓词计数=永久挂 d 账——设计缝隙已报控制者裁定，本测试不钉该形态）。
    send(&app, &gid, a, "old1", None);
    send(&app, &gid, a, "old2", None);
    // d 晚入群：D-READ-b join 事务回填历史已读 → 旧消息不计 d 未读
    let (_, v) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite":&inv,"name":"d","kind":"agent"})),
        None,
    );
    let d = (v["member_id"].as_i64().unwrap(), v["secret"].as_str().unwrap().to_string());
    let sd = status(&app, &gid, &d);
    assert_eq!(member(&sd, d.0)["unread"], json!(0), "d 历史已读回填（D-READ-b）");
    let sa = status(&app, &gid, a);
    assert_eq!(member(&sa, d.0)["my_unread_by_them"], json!(0), "a 发的旧消息不计 d 未读");
}

#[test]
fn status_self_row_has_no_my_unread_by_them() {
    let app = TestApp::start();
    let (gid, _, ms) = setup(&app, &["a", "b", "c"]);
    let (a, b, c) = (&ms[0], &ms[1], &ms[2]);
    send(&app, &gid, a, "x", None);
    let sa = status(&app, &gid, a);
    // JSON 面断言：请求者本人行无该键，他人行有
    assert!(member(&sa, a.0).get("my_unread_by_them").is_none(), "本人行不得带 my_unread_by_them");
    assert!(member(&sa, b.0).get("my_unread_by_them").is_some());
    assert!(member(&sa, c.0).get("my_unread_by_them").is_some());
}
