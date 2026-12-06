//! CLI create-group 端到端（零终端建群 CLI 面）：--json 三键 + invite 往返自证 +
//! 人话三行 + url 尾斜杠归一。TestApp 用法承 cli_post.rs 先例。
#[path = "common/mod.rs"]
mod common;
use common::TestApp;
use serde_json::json;

fn bin() -> std::process::Command {
    std::process::Command::new(env!("CARGO_BIN_EXE_mhpigeon"))
}

/// --json 三键齐全，且返回的 invite_token 立即可 join（往返自证，不依赖任何抄录）。
#[test]
fn create_group_json_returns_three_keys_and_invite_roundtrips() {
    let app = TestApp::start();
    let out = bin()
        .args(["create-group", "--url", &app.url, "--name", "测试群", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "exit={:?} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("stdout not JSON");
    let gid = v["group_id"].as_str().unwrap_or_default();
    let tok = v["invite_token"].as_str().unwrap_or_default();
    let join_url = v["join_url"].as_str().unwrap_or_default();
    assert!(!gid.is_empty(), "v={v}");
    assert_eq!(tok.len(), 32, "invite 应为 32 位 hex，v={v}");
    // server= 参数值 percent 编码（与 GUI encodeURIComponent(base) 实形逐字一致）
    let enc = app.url.replace(':', "%3A").replace('/', "%2F");
    assert_eq!(
        join_url,
        format!("{}/?invite={}&server={}&gid={}", app.url, tok, enc, gid),
        "join_url 拼接形制=GUI 路由消费形态"
    );
    // 往返自证：CLI 刚返回的码直接 join 成功（member_id+secret 到手）
    let (s, m) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": tok, "name": "alice", "kind": "human"})),
        None,
    );
    assert_eq!(s, 200, "往返 join 失败: {m}");
    assert!(m["member_id"].is_i64() && m["secret"].is_string(), "m={m}");
}

/// 人话面三行：group_id:/invite_token:/join_url: 各一行且值与 JSON 面同源。
#[test]
fn create_group_human_output_prints_three_lines() {
    let app = TestApp::start();
    let out = bin()
        .args(["create-group", "--url", &app.url, "--name", "人话群"])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "text={text:?}");
    let gid = lines[0].strip_prefix("group_id: ").expect("line0").to_string();
    let tok = lines[1].strip_prefix("invite_token: ").expect("line1").to_string();
    let link = lines[2].strip_prefix("join_url: ").expect("line2").to_string();
    let enc = app.url.replace(':', "%3A").replace('/', "%2F");
    assert_eq!(link, format!("{}/?invite={}&server={}&gid={}", app.url, tok, enc, gid));
    // 人话行给出的码同样可 join（三行不是装饰，是可用凭证）
    let (s, _) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": tok, "name": "bob", "kind": "human"})),
        None,
    );
    assert_eq!(s, 200);
}

/// --url 尾斜杠归一：join_url 不出现 `//?` 或 `//v1` 双斜杠（人只点链接，串必须干净）。
#[test]
fn create_group_normalizes_trailing_slash_in_url() {
    let app = TestApp::start();
    let url_slash = format!("{}/", app.url);
    let out = bin()
        .args(["create-group", "--url", &url_slash, "--name", "斜杠群", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let link = v["join_url"].as_str().unwrap();
    assert!(!link.contains("//?"), "link={link}");
    assert!(link.starts_with(&format!("{}/?", app.url)), "link={link}");
    // server= 参数值同样归一（无尾斜杠），且 percent 编码后能被 URLSearchParams 还原
    assert!(link.contains(&format!("server={}", app.url.replace(':', "%3A").replace('/', "%2F"))), "link={link}");
}

/// 网络不可达走 req helper 人话错误面：exit 1 + `error: network`。
#[test]
fn create_group_unreachable_server_exits_1_with_hint() {
    let out = bin()
        .args(["create-group", "--url", "http://127.0.0.1:1/", "--name", "x"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("error: network"), "stderr={err}");
}
