//! P1-8 post send/record-failure 端到端：镜像落盘格式、失败零残留、401 不写镜像。
//! 镜像落点 = 子进程 cwd 下 ./.mhpigeon/，用 current_dir(tempdir) 隔离。
#[path = "common/mod.rs"]
mod common;
use common::TestApp;
use serde_json::json;

fn bin() -> std::process::Command {
    std::process::Command::new(env!("CARGO_BIN_EXE_mhpigeon"))
}

fn mirror_path(dir: &std::path::Path, gid: &str) -> std::path::PathBuf {
    dir.join(".mhpigeon").join(format!("mirror-{gid}.md"))
}

/// 建组 + 入会，返回 (gid, member_id, secret)。
fn join_member(app: &TestApp) -> (String, i64, String) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": "cli-post-g"})), None);
    let gid = g["group_id"].as_str().unwrap().to_string();
    let inv = g["invite_token"].as_str().unwrap().to_string();
    let (_, m) = app.req(
        "POST",
        &format!("/v1/groups/{gid}/members"),
        Some(json!({"invite": inv, "name": "poster", "kind": "agent"})),
        None,
    );
    (gid, m["member_id"].as_i64().unwrap(), m["secret"].as_str().unwrap().to_string())
}

#[test]
fn post_send_success_writes_mirror_and_server_sees_message() {
    let app = TestApp::start();
    let (gid, mid, secret) = join_member(&app);
    let td = tempfile::tempdir().unwrap();
    let out = bin()
        .current_dir(td.path())
        .args([
            "post", "send",
            "--url", &app.url,
            "--group", &gid,
            "--member", &mid.to_string(),
            "--secret", &secret,
            "--body", "镜像测试",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "exit={:?} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );

    let text = std::fs::read_to_string(mirror_path(td.path(), &gid)).unwrap();
    assert_eq!(text.lines().count(), 1, "text={text:?}");
    let line = text.lines().next().unwrap();
    // ts=响应 created_at 值，缺则客户端 now_ms——现状响应无 created_at，故 ts 为客户端墙钟，
    // 只断言数字（别对墙钟硬编码），其余逐字断言。
    let rest = line.strip_prefix("- ts=").unwrap_or_else(|| panic!("bad line: {line}"));
    let (ts, tail) = rest.split_once(" from=").unwrap_or_else(|| panic!("bad line: {line}"));
    assert!(!ts.is_empty() && ts.bytes().all(|b| b.is_ascii_digit()), "ts not digits: {line}");
    assert_eq!(tail, format!("{mid} to=all level=0 body=镜像测试"));

    // 双向对上：服务端 poll 到同一条（body/from/level 一致）
    let (s, v) = app.req("GET", &format!("/v1/groups/{gid}/messages"), None, Some((mid, secret)));
    assert_eq!(s, 200);
    let msgs = v["messages"].as_array().unwrap();
    assert!(
        msgs.iter().any(|x| x["body"] == "镜像测试"
            && x["from_member_id"] == mid
            && x["level"] == 0),
        "server messages={msgs:?}"
    );
}

#[test]
fn post_send_transport_failure_exits_1_and_writes_nothing() {
    let td = tempfile::tempdir().unwrap();
    let out = bin()
        .current_dir(td.path())
        .args([
            "post", "send",
            "--url", "http://127.0.0.1:1/",
            "--group", "g0",
            "--member", "7",
            "--secret", "s",
            "--body", "dead port",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("post record-failure"), "stderr={err}");
    // 补录命令可整行复制：某行去前导空白后以命令原文开头
    assert!(
        err.lines().any(|l| l.trim_start().starts_with(
            "mhpigeon post record-failure --group g0 --member 7 --to all --level 0 --body 'dead port'"
        )),
        "stderr={err}"
    );
    // 失败零残留：镜像文件与目录都不存在
    assert!(!mirror_path(td.path(), "g0").exists());
    assert!(!td.path().join(".mhpigeon").exists());
}

#[test]
fn post_send_wrong_secret_401_exits_1_no_mirror() {
    let app = TestApp::start();
    let (gid, _, _secret) = join_member(&app);
    let td = tempfile::tempdir().unwrap();
    let out = bin()
        .current_dir(td.path())
        .args([
            "post", "send",
            "--url", &app.url,
            "--group", &gid,
            "--member", "99999",
            "--secret", "wrong",
            "--body", "x",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("post record-failure"), "stderr={err}");
    assert!(!mirror_path(td.path(), &gid).exists());
}

#[test]
fn record_failure_appends_send_failed_line() {
    let td = tempfile::tempdir().unwrap();
    let out = bin()
        .current_dir(td.path())
        .args([
            "post", "record-failure",
            "--group", "g9",
            "--member", "3",
            "--to", "all",
            "--level", "2",
            "--body", "offline retry",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "exit={:?} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    // 再补一条 DM（--to 5），验证追加与 to=id 分支
    let out2 = bin()
        .current_dir(td.path())
        .args([
            "post", "record-failure",
            "--group", "g9",
            "--member", "3",
            "--to", "5",
            "--level", "1",
            "--body", "dm retry",
        ])
        .output()
        .unwrap();
    assert!(out2.status.success());

    let text = std::fs::read_to_string(mirror_path(td.path(), "g9")).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "text={text:?}");
    assert!(lines[0].ends_with(" SEND-FAILED"), "line0={}", lines[0]);
    assert!(lines[0].contains("from=3 to=all level=2 body=offline retry"), "line0={}", lines[0]);
    assert!(lines[1].ends_with(" SEND-FAILED"), "line1={}", lines[1]);
    assert!(lines[1].contains("from=3 to=5 level=1 body=dm retry"), "line1={}", lines[1]);
    // ts 仍是行首字段
    assert!(lines[0].starts_with("- ts="), "line0={}", lines[0]);
}
