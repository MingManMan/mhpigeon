//! P3-4 cleanup CLI 端到端：retention 清理（INV14：未回执 block 永不删、cursors 绝不触碰）。
//! 纪律：lib API 建库 seed（老消息=直写 SQL UPDATE created_at 造旧，承任务书）后
//! drop 连接再跑 CLI（单实例纪律）。seed 基准时刻=SystemClock.now_ms()——CLI 的
//! cutoff 走真实时钟，seed 的"现在"必须对齐真实 now 才不会被误判过期（测试专用锚）。

use mhpigeon::clock::Clock;

fn bin() -> std::process::Command {
    std::process::Command::new(env!("CARGO_BIN_EXE_mhpigeon"))
}

fn run(args: &[&str]) -> std::process::Output {
    bin().args(args).output().unwrap()
}

fn s(p: &std::path::Path) -> &str {
    p.to_str().unwrap()
}

const DAY_MS: i64 = 86_400_000;

fn now_ms() -> i64 {
    mhpigeon::clock::SystemClock.now_ms() as i64
}

/// 建库+一群一成员，返回 (gid, mid)。
fn seed_group(path: &std::path::Path, gname: &str, mname: &str) -> (String, i64) {
    let conn = mhpigeon::db::open(path).unwrap();
    let clock = mhpigeon::clock::MockClock::new(now_ms() as u64);
    let g = mhpigeon::store::groups::create_group(&conn, gname, &clock).unwrap();
    let (m, _sec) =
        mhpigeon::store::members::join(&conn, &g.invite_token, mname, "agent", &clock).unwrap();
    drop(conn);
    (g.id, m.id)
}

/// store::send 落一条消息（created_at=真实 now 基准），age_days>0 再直写 SQL 造旧。
/// 返回消息 id（ack/位点断言用）。
fn put_msg(path: &std::path::Path, mid: i64, body: &str, level: i64, age_days: i64) -> i64 {
    let conn = mhpigeon::db::open(path).unwrap();
    let clock = mhpigeon::clock::MockClock::new(now_ms() as u64);
    let m =
        mhpigeon::store::messages::send(&conn, mid, None, level, body.to_string(), &clock).unwrap();
    if age_days > 0 {
        conn.execute(
            "UPDATE messages SET created_at = created_at - ?1 WHERE id = ?2",
            rusqlite::params![age_days * DAY_MS, m.id],
        )
        .unwrap();
    }
    drop(conn);
    m.id
}

/// 定向/广播消息落库（D2 裁定测试面：per-成员回执账需要 to 参数）。
fn put_msg_to(path: &std::path::Path, mid: i64, to: Option<i64>, body: &str, level: i64, age_days: i64) -> i64 {
    let conn = mhpigeon::db::open(path).unwrap();
    let clock = mhpigeon::clock::MockClock::new(now_ms() as u64);
    let m = mhpigeon::store::messages::send(&conn, mid, to, level, body.to_string(), &clock).unwrap();
    if age_days > 0 {
        conn.execute(
            "UPDATE messages SET created_at = created_at - ?1 WHERE id = ?2",
            rusqlite::params![age_days * DAY_MS, m.id],
        )
        .unwrap();
    }
    drop(conn);
    m.id
}

/// store::plan 候选总数（D2 per-成员谓词红绿观察面）。
fn plan_total(path: &std::path::Path, days: i64) -> u64 {
    let conn = mhpigeon::db::open(path).unwrap();
    let p = mhpigeon::store::cleanup::plan(&conn, now_ms() - days * DAY_MS).unwrap();
    drop(conn);
    p.total
}

/// 三人同群 a/b/c（per-成员回执账场景；join 先于发消息，不受 D-READ-b 回填影响）。
fn seed_group3(path: &std::path::Path, gname: &str) -> (String, [i64; 3]) {
    let conn = mhpigeon::db::open(path).unwrap();
    let clock = mhpigeon::clock::MockClock::new(now_ms() as u64);
    let g = mhpigeon::store::groups::create_group(&conn, gname, &clock).unwrap();
    let mut ids = [0i64; 3];
    for (i, n) in ["aa", "bb", "cc"].iter().enumerate() {
        let (m, _) = mhpigeon::store::members::join(&conn, &g.invite_token, n, "agent", &clock).unwrap();
        ids[i] = m.id;
    }
    drop(conn);
    (g.id, ids)
}

fn ack_msg(path: &std::path::Path, gid: &str, mid: i64, msg_id: i64) {
    let conn = mhpigeon::db::open(path).unwrap();
    let clock = mhpigeon::clock::MockClock::new(now_ms() as u64);
    mhpigeon::store::messages::ack_one(&conn, gid, mid, msg_id, &clock).unwrap();
    drop(conn);
}

/// 群已删的孤儿消息行（messages.group_id 无 FK，直写 SQL 造）。
fn put_orphan(path: &std::path::Path, gid: &str, mid: i64, body: &str, age_days: i64) {
    let conn = mhpigeon::db::open(path).unwrap();
    conn.execute(
        "INSERT INTO messages(group_id, from_member_id, to_member_id, level, body, created_at) \
         VALUES(?1, ?2, NULL, 0, ?3, ?4)",
        rusqlite::params![gid, mid, body, now_ms() - age_days * DAY_MS],
    )
    .unwrap();
    drop(conn);
}

fn msg_count(path: &std::path::Path) -> i64 {
    let conn = mhpigeon::db::open(path).unwrap();
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0)).unwrap();
    drop(conn);
    n
}

fn bodies(path: &std::path::Path) -> Vec<String> {
    let conn = mhpigeon::db::open(path).unwrap();
    let v: Vec<String> = {
        let mut st = conn.prepare("SELECT body FROM messages ORDER BY id").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
    };
    v
}

/// cursors 全表逻辑 dump（逐字节对比面：member|gid|last 行串拼接）。
fn cursors_dump(path: &std::path::Path) -> String {
    let conn = mhpigeon::db::open(path).unwrap();
    let v: Vec<String> = {
        let mut st = conn
            .prepare("SELECT member_id, group_id, last_msg_id FROM cursors ORDER BY member_id, group_id")
            .unwrap();
        st.query_map([], |r| {
            Ok(format!("{}|{}|{}", r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    };
    v.join(";")
}

/// poll(ack=false)+unread 只读快照（删前删后一致性对比面）。
fn read_state(path: &std::path::Path, gid: &str, mid: i64) -> (Vec<String>, i64) {
    let conn = mhpigeon::db::open(path).unwrap();
    let clock = mhpigeon::clock::MockClock::new(now_ms() as u64);
    let got = mhpigeon::store::messages::poll(&conn, gid, mid, false, &clock).unwrap();
    let u = mhpigeon::store::messages::unread_count(&conn, gid, mid).unwrap();
    drop(conn);
    (got.iter().map(|m| m.body.clone()).collect(), u)
}

fn out_text(o: &std::process::Output) -> String {
    format!(
        "stdout={} stderr={}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn cleanup_dry_run_then_yes_mixed_groups_and_orphan() {
    // 任务 D①+D⑤ 孤儿面 + D2 裁定翻新：solo 群广播 block 目标集（非发送者成员）=空
    // →vacuous truth 可删（无人欠账=无保护对象）→ 四行三候选+ghost 一候选=合计 4。
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("live.sqlite");
    let (ga, ma) = seed_group(&db, "alpha", "alice");
    let old_normal = put_msg(&db, ma, "a-old", 0, 10);
    let _ = old_normal;
    let blk = put_msg(&db, ma, "a-blk-acked", 2, 10);
    put_msg(&db, ma, "a-blk-open", 2, 10);
    put_msg(&db, ma, "a-new", 0, 0);
    ack_msg(&db, &ga, ma, blk);
    put_orphan(&db, "ghost", ma, "g-old", 10);
    assert_eq!(msg_count(&db), 5, "seed 4+1 孤儿");

    // dry-run：A 候选 3（两旧 block 皆 solo 群空目标可删），ghost 候选 1，合计 4。
    let out = run(&["cleanup", "--db", s(&db), "--days", "9"]);
    assert!(out.status.success(), "dry-run exit: {}", out_text(&out));
    let so = String::from_utf8_lossy(&out.stdout).into_owned();
    let alpha_line = so.lines().find(|l| l.contains(&ga)).unwrap_or_else(|| panic!("无 A 行: {so}"));
    assert!(alpha_line.contains("候选 3"), "A 候选 3: {alpha_line}");
    assert!(alpha_line.contains("alpha"), "A 行带群名: {alpha_line}");
    let ghost_line = so.lines().find(|l| l.contains("ghost")).unwrap_or_else(|| panic!("无 ghost 行: {so}"));
    assert!(ghost_line.contains("候选 1"), "ghost 候选 1: {ghost_line}");
    assert!(!ghost_line.contains("alpha"), "孤儿群 gname 为空（LEFT JOIN 无匹配）: {ghost_line}");
    assert!(so.lines().any(|l| l.contains("合计") && l.contains('4')), "合计 4: {so}");
    assert!(so.contains("--yes"), "提示加 --yes: {so}");
    assert_eq!(msg_count(&db), 5, "dry-run 零删除");

    // --yes：删 4 行，幸存=新消息（solo 群 block 空目标=可删，D2 裁定）。
    let out = run(&["cleanup", "--db", s(&db), "--days", "9", "--yes"]);
    assert!(out.status.success(), "--yes exit: {}", out_text(&out));
    assert_eq!(msg_count(&db), 1, "5-4=1 幸存");
    assert_eq!(bodies(&db), vec!["a-new"], "幸存=新消息（solo 群 block 空目标不再受 INV14 保护）");
}

#[test]
fn inv14_cleanup_preserves_unacked_blocks_and_cursors() {
    // INV14 立牌守护：cursors 逐行 dump 前后全等（含位点指向已删行的场景）；
    // DM 未读 block（收件人 bob 未读，D2 裁定保护对象实名化）幸存；删后 poll/unread 不变。
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("live.sqlite");
    let (ga, [ma, mb, _mc]) = seed_group3(&db, "alpha");
    // 位点先推进到 old1（AUTOINCREMENT id=1），purge 删掉 old1 后 cursors.last=1 指已删行。
    let _old1 = put_msg(&db, ma, "old1", 0, 0);
    {
        let conn = mhpigeon::db::open(&db).unwrap();
        let clock = mhpigeon::clock::MockClock::new(now_ms() as u64);
        let got = mhpigeon::store::messages::poll(&conn, &ga, ma, true, &clock).unwrap();
        assert_eq!(got.len(), 1, "ack 轮取到 old1");
        drop(conn);
    }
    put_msg_to(&db, ma, Some(mb), "blk-open", 2, 10);
    put_msg(&db, ma, "fresh", 0, 0);
    {
        // old1 造旧（可删候选）——poll 位点已推进不受 UPDATE 影响。
        let conn = mhpigeon::db::open(&db).unwrap();
        conn.execute(
            "UPDATE messages SET created_at = created_at - ?1 WHERE body = 'old1'",
            rusqlite::params![10 * DAY_MS],
        )
        .unwrap();
        drop(conn);
    }

    let dump_before = cursors_dump(&db);
    assert_eq!(dump_before, format!("{ma}|{ga}|1"), "前置：位点=1（指向将删行）");
    let (poll_before, unread_before) = read_state(&db, &ga, ma);
    assert_eq!(poll_before, vec!["blk-open", "fresh"]);
    // 翻新（D-READ-c②）：solo 群两行皆 ma 自发→排自发 unread=0（原 2=自发计入的 bug2 口径）。
    assert_eq!(unread_before, 0);

    let out = run(&["cleanup", "--db", s(&db), "--days", "9", "--yes"]);
    assert!(out.status.success(), "--yes exit: {}", out_text(&out));

    assert_eq!(cursors_dump(&db), dump_before, "INV14：purge 前后 cursors 全表 dump 逐字节不变");
    let (poll_after, unread_after) = read_state(&db, &ga, ma);
    assert_eq!(poll_after, poll_before, "INV01 站点：删后 poll 行为不变（位点指已删行无害）");
    assert_eq!(unread_after, unread_before, "删后 unread 不变");
    assert_eq!(bodies(&db), vec!["blk-open", "fresh"], "未回执 level2 幸存+新消息幸存");
    let conn = mhpigeon::db::open(&db).unwrap();
    // 口径翻新（D2 裁定）：DM 未回执=收件人本人无 msg_reads 行（与 candidate_where ELSE 支同形）。
    let open_blocks: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM messages m WHERE m.level = 2 AND m.to_member_id IS NOT NULL AND NOT EXISTS \
             (SELECT 1 FROM msg_reads r WHERE r.message_id = m.id AND r.member_id = m.to_member_id)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    drop(conn);
    assert_eq!(open_blocks, 1, "INV14 谓词面：未回执 block 恰存 1");
}

#[test]
fn cleanup_retention_zero_default_and_missing_key_is_noop() {
    // 任务 D③：settings 默认 seed retention_days='0' → 无 --days 即永久 no-op exit 0；
    // 缺键回退同语义（setting_i64 缺键→默认 0）。
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("live.sqlite");
    let (_ga, ma) = seed_group(&db, "alpha", "alice");
    put_msg(&db, ma, "ancient", 0, 400);

    let out = run(&["cleanup", "--db", s(&db)]);
    assert!(out.status.success(), "retention=0 必须 exit 0: {}", out_text(&out));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("retention=0（永久保留策略），无事可做"),
        "永久保留文案: {}",
        out_text(&out)
    );
    assert_eq!(msg_count(&db), 1, "no-op 零删除");

    // 缺键 → 同默认永久语义
    {
        let conn = mhpigeon::db::open(&db).unwrap();
        conn.execute("DELETE FROM settings WHERE key = 'retention_days'", []).unwrap();
        drop(conn);
    }
    let out = run(&["cleanup", "--db", s(&db)]);
    assert!(out.status.success(), "缺键 exit 0: {}", out_text(&out));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("retention=0（永久保留策略），无事可做"),
        "缺键走同一永久文案: {}",
        out_text(&out)
    );
    assert_eq!(msg_count(&db), 1);
}

#[test]
fn cleanup_days_flag_override_zero_and_negative_and_too_large() {
    // 任务 D④：显式 --days 覆盖 settings(=0)；--days 0 同永久 no-op；负数 exit 1；>36500 exit 1。
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("live.sqlite");
    let (_ga, ma) = seed_group(&db, "alpha", "alice");
    put_msg(&db, ma, "old", 0, 10);

    let out = run(&["cleanup", "--db", s(&db), "--days", "9"]);
    assert!(out.status.success(), "覆盖 dry-run: {}", out_text(&out));
    let so = String::from_utf8_lossy(&out.stdout);
    assert!(so.contains("候选 1"), "--days 覆盖生效报 1 候选: {so}");
    assert!(!so.contains("永久保留"), "覆盖后不得走永久文案: {so}");
    assert_eq!(msg_count(&db), 1, "dry-run 不删");

    let out = run(&["cleanup", "--db", s(&db), "--days", "0"]);
    assert!(out.status.success(), "--days 0 exit 0: {}", out_text(&out));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("retention=0（永久保留策略），无事可做"),
        "--days 0=同永久 no-op: {}",
        out_text(&out)
    );
    assert_eq!(msg_count(&db), 1);

    let out = run(&["cleanup", "--db", s(&db), "--days", "-1"]);
    assert_eq!(out.status.code(), Some(1), "负数 exit 1: {}", out_text(&out));
    assert_eq!(msg_count(&db), 1);

    let out = run(&["cleanup", "--db", s(&db), "--days", "36501"]);
    assert_eq!(out.status.code(), Some(1), "溢出防护 >36500 exit 1: {}", out_text(&out));
    assert_eq!(msg_count(&db), 1);
}

#[test]
fn cleanup_audit_row_per_group_and_zero_skip() {
    // 任务 D⑤：--yes 后每删量>0 群一行 audit cleanup（detail.deleted/cutoff 正确），
    // 0 删群（B 全新鲜）无行；孤儿群 ghost 也记（gid=ghost）。
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("live.sqlite");
    let (ga, ma) = seed_group(&db, "alpha", "alice");
    let (gb, mb) = seed_group(&db, "beta", "bob");
    put_msg(&db, ma, "a-old-1", 0, 10);
    put_msg(&db, ma, "a-old-2", 0, 30);
    put_msg(&db, ma, "a-fresh", 0, 0);
    put_msg(&db, mb, "b-fresh", 0, 0);
    put_orphan(&db, "ghost", ma, "g-old", 10);
    let t_before = now_ms();

    let out = run(&["cleanup", "--db", s(&db), "--days", "9", "--yes"]);
    assert!(out.status.success(), "--yes exit: {}", out_text(&out));

    let conn = mhpigeon::db::open(&db).unwrap();
    let rows = mhpigeon::store::audit::list(&conn, None, 100, None).unwrap();
    drop(conn);
    let cleans: Vec<_> = rows.iter().filter(|r| r.action == "cleanup").collect();
    assert_eq!(cleans.len(), 2, "A+ghost 各一行，B 无行: {cleans:?}");
    for r in &cleans {
        assert!(r.member_id.is_none(), "cleanup 审计 member_id=NULL: {r:?}");
        let c = r.detail["cutoff"].as_i64().expect("cutoff 是数");
        assert!(c > 0 && c <= t_before, "cutoff=now-days*86400000: {c}");
    }
    let ra = cleans.iter().find(|r| r.gid == ga).expect("A 群行");
    assert_eq!(ra.detail["deleted"], serde_json::json!(2), "A 删 2: {:?}", ra.detail);
    let rg = cleans.iter().find(|r| r.gid == "ghost").expect("ghost 行");
    assert_eq!(rg.detail["deleted"], serde_json::json!(1), "ghost 删 1: {:?}", rg.detail);
    assert!(!cleans.iter().any(|r| r.gid == gb), "0 删群 B 不得有 cleanup 行");
}

#[test]
fn inv14_broadcast_deleteable_only_after_all_others_read() {
    // D2 裁定：广播 block 全员目标（非发送者）读过才可删——一人读不得殃及他人欠账。
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("live.sqlite");
    let (g, [a, b, c]) = seed_group3(&db, "tri");
    let blk = put_msg_to(&db, a, None, "tri-blk", 2, 10);
    assert_eq!(plan_total(&db, 9), 0, "b/c 皆未读→不可删");
    ack_msg(&db, &g, b, blk);
    assert_eq!(plan_total(&db, 9), 0, "仅 b 读、c 未读→仍不可删");
    ack_msg(&db, &g, a, blk);
    assert_eq!(plan_total(&db, 9), 0, "发送者自读不抵 c 的缺行");
    ack_msg(&db, &g, c, blk);
    assert_eq!(plan_total(&db, 9), 1, "非发送者全员读过→可删");
    let out = run(&["cleanup", "--db", s(&db), "--days", "9", "--yes"]);
    assert!(out.status.success(), "--yes exit: {}", out_text(&out));
    assert_eq!(msg_count(&db), 0, "--yes 实删");
}

#[test]
fn inv14_dm_deleteable_only_after_receiver_read() {
    // D2 裁定：DM block 仅收件人本人的读账算数（发送者自读/第三人皆不清，mini bug1 同源洞）。
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("live.sqlite");
    let (g, [a, b, _c]) = seed_group3(&db, "dm3");
    let dm = put_msg_to(&db, a, Some(b), "dm-blk", 2, 10);
    ack_msg(&db, &g, a, dm);
    assert_eq!(plan_total(&db, 9), 0, "发送者自读≠清账");
    ack_msg(&db, &g, b, dm);
    assert_eq!(plan_total(&db, 9), 1, "收件人读过→可删（第三人 c 无关）");
}
