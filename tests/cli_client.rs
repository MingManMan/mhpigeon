//! P3-5 CLI 全客户端命令面 e2e：join/send/poll/watch/status/locks。
//! 子进程模式承 cli_post.rs（CARGO_BIN_EXE+TestApp）；send 镜像落点=cwd(tempdir) 隔离。
//! 行格式裁定见 DECISIONS：poll 响应实形无 name 字段 → 行列用 member id。
#[path = "common/mod.rs"]
mod common;
use common::TestApp;
use serde_json::json;

fn bin() -> std::process::Command {
    std::process::Command::new(env!("CARGO_BIN_EXE_mhpigeon"))
}

struct Member {
    gid: String,
    mid: i64,
    secret: String,
}

fn so(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stdout).to_string()
}
fn se(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stderr).to_string()
}
fn ok(o: &std::process::Output) {
    assert!(o.status.success(), "exit={:?} stderr={}", o.status.code(), se(o));
}

/// 建组（房主走 HTTP 直连——CLI 无建组命令），返回 (gid, invite)。
fn make_group(app: &TestApp, name: &str) -> (String, String) {
    let (_, g) = app.req("POST", "/v1/groups", Some(json!({"name": name})), None);
    (
        g["group_id"].as_str().unwrap().to_string(),
        g["invite_token"].as_str().unwrap().to_string(),
    )
}

/// CLI join 并从 stdout 解析 (member_id, secret)——join 打印契约由测试锁死。
fn cli_join(app: &TestApp, gid: &str, invite: &str, name: &str) -> (i64, String) {
    let o = bin()
        .args(["join", "--url", &app.url, "--group", gid, "--invite", invite, "--name", name])
        .output()
        .unwrap();
    ok(&o);
    let out = so(&o);
    let field = |p: &str| -> String {
        out.lines()
            .find(|l| l.starts_with(p))
            .unwrap_or_else(|| panic!("no '{p}' line in stdout={out:?}"))
            .strip_prefix(p)
            .unwrap()
            .trim()
            .to_string()
    };
    (field("member_id: ").parse::<i64>().unwrap(), field("secret: "))
}

/// 带公共四参跑一条 client 命令（cwd=tempdir 隔离镜像）。extra=完整子命令路径
/// （含两级如 ["lock","acquire"]）；公共四参恒置尾部——ClientOpts 全部定义在叶级。
fn run4(
    app: &TestApp,
    td: &std::path::Path,
    m: &Member,
    extra: &[&str],
) -> std::process::Output {
    let ms = m.mid.to_string();
    let mut args: Vec<&str> = extra.to_vec();
    args.extend_from_slice(&[
        "--url", &app.url, "--group", &m.gid, "--member", &ms, "--secret", &m.secret,
    ]);
    bin().current_dir(td).args(&args).output().unwrap()
}

#[test]
fn client_full_script_join_send_poll_status_locks_watch() {
    let app = TestApp::start();
    let (gid, inv) = make_group(&app, "cli-c");
    let td = tempfile::tempdir().unwrap();
    let (mid, secret) = cli_join(&app, &gid, &inv, "alice");
    let m = Member { gid: gid.clone(), mid, secret };

    // send：成功行 sent id= + 镜像落盘（同 post send 语义复用 mirror_line/write_mirror）
    let o = run4(&app, td.path(), &m, &["send", "--body", "hello"]);
    ok(&o);
    assert!(so(&o).contains("sent id="), "stdout={}", so(&o));
    let mirror =
        std::fs::read_to_string(td.path().join(".mhpigeon").join(format!("mirror-{gid}.md"))).unwrap();
    assert!(
        mirror.contains(&format!("from={mid} to=all level=0 body=hello")),
        "mirror={mirror}"
    );

    // poll 首批：一行 `L0  <mid>→all  hello`
    let o = run4(&app, td.path(), &m, &["poll"]);
    ok(&o);
    let p = so(&o);
    assert!(
        p.contains("L0") && p.contains(&format!("{mid}→all")) && p.contains("hello"),
        "poll={p}"
    );

    // 再 poll 空：位点已推进（INV01 面 CLI 侧可见）
    let o = run4(&app, td.path(), &m, &["poll"]);
    ok(&o);
    assert_eq!(so(&o).trim(), "(no new messages)");

    // status：alice online agent + last_seen 字段在行内
    let o = run4(&app, td.path(), &m, &["status"]);
    ok(&o);
    let st = so(&o);
    assert!(
        st.contains("alice  agent  online") && st.contains("last_seen="),
        "status={st}"
    );

    // lock acquire → locks 可见 k=v holder=mid → release → (no locks)
    let o = run4(&app, td.path(), &m, &["lock", "acquire", "--key", "printer", "--value", "p1"]);
    ok(&o);
    let ao = so(&o);
    assert!(ao.contains("acquired id=") && ao.contains("printer=p1"), "acquire={ao}");
    let o = run4(&app, td.path(), &m, &["locks"]);
    ok(&o);
    let lo = so(&o);
    assert!(
        lo.contains("printer=p1") && lo.contains(&format!("holder={mid}")),
        "locks={lo}"
    );
    let lock_id = lo.split_whitespace().next().unwrap().to_string();
    let o = run4(&app, td.path(), &m, &["lock", "release", "--id", &lock_id]);
    ok(&o);
    assert!(so(&o).contains("released"), "release={}", so(&o));
    let o = run4(&app, td.path(), &m, &["locks"]);
    ok(&o);
    assert_eq!(so(&o).trim(), "(no locks)");

    // watch：有信→首批即打印退出 0；窗尽空→(no messages in window) 退出 0
    // （同 holder 续租恒 Ok——换 holder 会被 MockClock 冻结的租约 409，勿改 holder）
    let o = run4(&app, td.path(), &m, &["send", "--body", "watch-me"]);
    ok(&o);
    let o = run4(&app, td.path(), &m, &["watch", "--holder", "w1", "--timeout", "3"]);
    ok(&o);
    assert!(so(&o).contains("watch-me"), "watch={}", so(&o));
    let o = run4(&app, td.path(), &m, &["watch", "--holder", "w1", "--timeout", "1"]);
    ok(&o);
    assert_eq!(so(&o).trim(), "(no messages in window)");
}

#[test]
fn cross_group_send_reports_forwarded_to() {
    let app = TestApp::start();
    let (g1, i1) = make_group(&app, "cg-a");
    let (g2, i2) = make_group(&app, "cg-b");
    let td = tempfile::tempdir().unwrap();
    let (a1, s1) = cli_join(&app, &g1, &i1, "bob");
    let (a2, s2) = cli_join(&app, &g2, &i2, "bob"); // 同名同实体：forward 校验前提
    let m = Member { gid: g1.clone(), mid: a1, secret: s1 };
    let o = run4(&app, td.path(), &m, &["send", "--body", "ping", "--target-group", &g2]);
    ok(&o);
    assert!(so(&o).contains(&format!("forwarded_to={g2}")), "stdout={}", so(&o));
    // B 侧真实收到（服务端效果核对，非仅 CLI 自说）
    let (_, v) = app.req("GET", &format!("/v1/groups/{g2}/messages"), None, Some((a2, s2)));
    let msgs = v["messages"].as_array().unwrap();
    assert!(msgs.iter().any(|x| x["body"] == "ping"), "B msgs={msgs:?}");
}

#[test]
fn poll_json_passthrough_is_valid_api_json_and_no_ack_keeps_cursor() {
    let app = TestApp::start();
    let (gid, inv) = make_group(&app, "json-g");
    let td = tempfile::tempdir().unwrap();
    let (mid, secret) = cli_join(&app, &gid, &inv, "cara");
    let m = Member { gid, mid, secret };
    let o = run4(&app, td.path(), &m, &["send", "--body", "jmsg"]);
    ok(&o);
    // --json：stdout 是单个合法 JSON 值且含 messages 数组（原始 API 体透传）
    let o = run4(&app, td.path(), &m, &["poll", "--json", "--no-ack"]);
    ok(&o);
    let v: serde_json::Value =
        serde_json::from_str(so(&o).trim()).expect("poll --json must be one JSON value");
    let arr = v["messages"].as_array().expect("messages array");
    assert!(arr.iter().any(|x| x["body"] == "jmsg" && x["level"] == 0), "v={v}");
    // --no-ack 不推位点：随后普通 poll 仍见该条
    let o = run4(&app, td.path(), &m, &["poll"]);
    ok(&o);
    assert!(so(&o).contains("jmsg"), "poll={}", so(&o));
}

#[test]
fn wrong_secret_exits_1_with_human_error_and_failure_cmd() {
    let app = TestApp::start();
    let (gid, inv) = make_group(&app, "err-g");
    let td = tempfile::tempdir().unwrap();
    let (mid, _secret) = cli_join(&app, &gid, &inv, "dave");
    let ms = mid.to_string();
    let o = bin()
        .current_dir(td.path())
        .args([
            "send", "--url", &app.url, "--group", &gid,
            "--member", &ms, "--secret", "wrong", "--body", "x",
        ])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    let e = se(&o);
    // 人话错误行 + 已知码 + 补录命令行（cmd_send 失败面语义）+ 镜像零残留
    assert!(e.contains("error:") && e.contains("member_secret_invalid") && e.contains("HTTP 401"), "stderr={e}");
    assert!(e.contains("post record-failure"), "stderr={e}");
    assert!(!td.path().join(".mhpigeon").exists());
}
