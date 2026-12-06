//! P3-3 backup/restore CLI 端到端：恢复演练大剧本 + 覆盖守卫 + 人话报错 + doctor 失败绝不静默。
//! 纪律：lib API 建库/写消息后先 drop 连接再跑 CLI（单实例纪律）。

fn bin() -> std::process::Command {
    std::process::Command::new(env!("CARGO_BIN_EXE_mhpigeon"))
}

fn run(args: &[&str]) -> std::process::Output {
    bin().args(args).output().unwrap()
}

fn s(p: &std::path::Path) -> &str {
    p.to_str().unwrap()
}

/// 建库（db::open 全链迁移）+ 1 群 1 成员 + n 条消息，返回 member id（供快照后续写）。
fn seed(path: &std::path::Path, n: usize) -> i64 {
    let conn = mhpigeon::db::open(path).unwrap();
    let clock = mhpigeon::clock::MockClock::new(1_000_000);
    let g = mhpigeon::store::groups::create_group(&conn, "drill", &clock).unwrap();
    let (m, _secret) =
        mhpigeon::store::members::join(&conn, &g.invite_token, "alice", "agent", &clock).unwrap();
    for i in 0..n {
        mhpigeon::store::messages::send(&conn, m.id, None, 0, format!("m{i}"), &clock).unwrap();
    }
    m.id
}

/// 对已建库续写 n 条消息（模拟"备份之后库继续被用"）。
fn append_msgs(path: &std::path::Path, mid: i64, n: usize) {
    let conn = mhpigeon::db::open(path).unwrap();
    let clock = mhpigeon::clock::MockClock::new(1_000_000);
    for i in 0..n {
        mhpigeon::store::messages::send(&conn, mid, None, 0, format!("late{i}"), &clock).unwrap();
    }
}

fn counts(path: &std::path::Path) -> (i64, i64) {
    let conn = mhpigeon::db::open(path).unwrap();
    let g: i64 = conn.query_row("SELECT COUNT(*) FROM groups", [], |r| r.get(0)).unwrap();
    let m: i64 = conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0)).unwrap();
    (g, m)
}

#[test]
fn backup_then_write_then_restore_snapshot_drill() {
    // 大剧本：seed(3)→backup→再写 2→restore 到新路径→doctor all_pass→快照点值不含后写。
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("live.sqlite");
    let bk = d.path().join("snap.sqlite");
    let rb = d.path().join("restored.sqlite");
    let mid = seed(&db, 3);

    let out = run(&["backup", "--db", s(&db), "--out", s(&bk)]);
    assert!(
        out.status.success(),
        "backup exit={:?} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    let so = String::from_utf8_lossy(&out.stdout);
    assert!(so.contains("bytes") && so.contains("snap.sqlite"), "stdout={so}");

    append_msgs(&db, mid, 2); // 快照之后的写，不该进恢复结果

    let out = run(&["restore", "--db", s(&bk), "--into", s(&rb)]);
    assert!(
        out.status.success(),
        "restore exit={:?} stderr={} stdout={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("doctor: ok"),
        "restore 成功行应含 doctor: ok"
    );

    let out = run(&["doctor", "--db", s(&rb), "--json"]);
    assert!(out.status.success(), "恢复出的库 doctor 应全绿");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["all_pass"], true);

    assert_eq!(
        counts(&rb),
        (1, 3),
        "恢复出的快照=快照点值（1 群 3 消息），不得含后写的 2 条"
    );
    // 现场库未被 restore 动过
    assert_eq!(counts(&db), (1, 5), "源库现场不受影响");
}

#[test]
fn backup_overwrite_guard_and_force() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("a.sqlite");
    let bk = d.path().join("b.sqlite");
    seed(&db, 1);
    assert!(run(&["backup", "--db", s(&db), "--out", s(&bk)]).status.success());
    // 已存在无 --force → exit 1 + 人话
    let out = run(&["backup", "--db", s(&db), "--out", s(&bk)]);
    assert_eq!(out.status.code(), Some(1), "无 --force 覆盖已存在目标必须 exit 1");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("already exists"),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    // 带 --force → 成功
    let out = run(&["backup", "--db", s(&db), "--out", s(&bk), "--force"]);
    assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn backup_missing_source_human_error() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("nope.sqlite");
    let out_path = d.path().join("out.sqlite");
    let out = run(&["backup", "--db", s(&missing), "--out", s(&out_path)]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no database"),
        "缺源须人话报错: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out_path.exists(), "源不存在时不得造出目标文件");
}

#[test]
fn restore_garbage_source_fails_loudly_via_doctor() {
    // 垃圾备份文件：copy 照做（备份动作本身成功），doctor 检查必须报 fail 且 exit 1——绝不静默。
    let d = tempfile::tempdir().unwrap();
    let bad = d.path().join("bad.sqlite");
    std::fs::write(&bad, b"not a database").unwrap();
    let into = d.path().join("target.sqlite");
    let out = run(&["restore", "--db", s(&bad), "--into", s(&into)]);
    assert_eq!(out.status.code(), Some(1), "doctor fail 必须 exit 1");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(combined.contains("fail"), "输出必须含 fail（绝不静默）: {combined}");
}
