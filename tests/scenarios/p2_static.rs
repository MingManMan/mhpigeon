use super::common::TestApp;

/// P2-4a/4b/6.5 契约 id 全清单——与 src/http/static/index.html 的 id 属性逐字对齐，一个不能少（只增不删）。
/// P3-6（终审 M-4）补录：secret-* 两枚 + pane-* 视图根六枚（实数=6，members tab 无
/// 独立 pane 挂 aside 常驻；终审"7 个"系按 7 个 tab 误记）。
/// 零终端建群补录：create-* 卡片三枚 + created-* 结果区两枚（HTML 实存、此前漏入册；
/// create-block/copy-invite 本已在列）。
const IDS: [&str; 42] = [
    "app",
    "server-url",
    "invite-input",
    "copy-invite",
    "create-block",
    "create-name",
    "create-btn",
    "create-result",
    "created-token",
    "created-link",
    "join-block",
    "known-groups",
    "tabs",
    "msg-stream",
    "send-input",
    "level-select",
    "to-select",
    "members-list",
    "progress-list",
    "prog-input",
    "prog-pct",
    "locks-table",
    "invite-view",
    "shown-once-note",
    "toast",
    "lang-btn",
    "admin-token-input",
    "audit-table",
    "notify-url-input",
    "notify-save-btn",
    "block-banner",
    "empty-note",
    "admin-token-save",
    "admin-token-state",
    "secret-line",
    "secret-copy",
    "pane-messages",
    "pane-progress",
    "pane-resources",
    "pane-invite",
    "pane-notify",
    "pane-admin",
];

/// 静态 GET：返回 (status, content-type, body, cache-control)。
/// 非 2xx 走 ureq::Error::Status 分支但响应体/头照样可读（404 断言用）。
fn get(app: &TestApp, path: &str) -> (u16, String, String, Option<String>) {
    let u = format!("{}{}", app.url, path);
    let r = match ureq::get(&u).call() {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => panic!("get {path}: {e}"),
    };
    let status = r.status();
    let ct = r.header("content-type").unwrap_or("").to_string();
    let cc = r.header("cache-control").map(str::to_string);
    (status, ct, r.into_string().unwrap_or_default(), cc)
}

#[test]
fn static_serves_index() {
    let app = TestApp::start();
    let (s, ct, body, _) = get(&app, "/");
    assert_eq!(s, 200);
    assert!(ct.contains("text/html"), "content-type={ct}");
    let missing: Vec<&str> = IDS
        .iter()
        .copied()
        .filter(|k| !body.contains(&format!("id=\"{k}\"")))
        .collect();
    assert!(missing.is_empty(), "missing contract ids: {missing:?}");
}

#[test]
fn static_no_store_and_index_alias() {
    let app = TestApp::start();
    let (s1, _, b1, cc1) = get(&app, "/");
    let (s2, _, b2, cc2) = get(&app, "/index.html");
    assert_eq!((s1, s2), (200, 200));
    assert_eq!(b1, b2, "/index.html 必须与 / 逐字相等");
    assert_eq!(cc1.as_deref(), Some("no-store"));
    assert_eq!(cc2.as_deref(), Some("no-store"));
}

#[test]
fn unknown_path_404() {
    let app = TestApp::start();
    let (s, _, _, _) = get(&app, "/nope");
    assert_eq!(s, 404);
}

/// F3/D-READ-e 防漏绑源码断言：成员页「对方未读」改绑 status 新字段 + stream 首轮
/// autoAck 豁免标志，两串缺一即红（IDS[37] 契约不动，无新 id）。
#[test]
fn static_has_reads_rebind_markers() {
    let app = TestApp::start();
    let (_, _, body, _) = get(&app, "/");
    assert!(body.contains("my_unread_by_them"), "「对方未读」未改绑 status 新字段");
    assert!(body.contains("firstRound"), "startStream 缺首轮 autoAck 豁免标志 firstRound");
}

#[test]
fn static_has_no_external_resources() {
    let app = TestApp::start();
    let (_, _, body, _) = get(&app, "/");
    assert!(!body.contains("src=\"http"), "禁止外部 src");
    assert!(!body.contains("href=\"http"), "禁止外部 href");
    assert!(!body.contains("<link"), "禁止 <link>");
    assert!(!body.contains("<script src"), "禁止外链脚本");
}

/// 零终端建群行为契约源码断言（不新增 id）：create-btn 处理器必须把新群凭证
/// **自动预填进既有 join 动线**（invite-input+join-gid+聚焦昵称）——删任一预填=造出
/// 第二条入群动线，红。join_url 三参形态与 CLI client.rs join_link 同源。
#[test]
fn static_has_create_group_flow_markers() {
    let app = TestApp::start();
    let (_, _, body, _) = get(&app, "/");
    assert!(body.contains("$('invite-input').value = v.invite_token"), "建群后未预填邀请码");
    assert!(body.contains("$('join-gid').value = v.group_id"), "建群后未预填 gid");
    assert!(body.contains("$('join-name').focus()"), "建群后未聚焦昵称输入");
    assert!(body.contains("'?invite='"), "邀请链接缺 invite= 参");
    assert!(body.contains("&server='"), "邀请链接缺 server= 参");
    assert!(body.contains("&gid='"), "邀请链接缺 gid= 参");
}
