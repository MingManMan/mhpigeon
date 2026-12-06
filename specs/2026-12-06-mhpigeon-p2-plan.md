# mhpigeon P2 实施计划——人侧里程碑（Web GUI / webhook 通知 / progress / BACKLOG 收编）

日期 2026-12-06 · 分支 `feat/p2`（自 main@a5508bd 之后的 P1-merge @2bf67c9 起）· 上位规格 `../../mhpigeon-spec.md`（D2/D4/R3/§7-P2/§5 L151+L154）· 前作 P0/P1 已 tag（v0.1.0-p0 / v0.2.0-p1，93 测试全绿）

## 执行纪律（每个任务书开头原样重申，违反=返工）

1. **本机（宿主）禁跑 `cargo test`**——一切测试经 `./vrun.sh --full`（rsync 到 pigeon-test VM 执行）。本机只允许 `cargo check` / `cargo clippy --all-targets -- -D warnings`。
2. clippy `-D warnings` 门禁；全量绿证据要求：vrun.sh 输出含每个 test target 的 `test result: ok` 行且失败数 0，`RC=0`。备用全量计数：`../pigeon-lab/vmsh test "cd pigeon && cargo test 2>&1 | grep -E 'Running|test result'"`。
3. 时间只走 `crate::clock::Clock`；HTTP 错误只走 `ApiError`；新 crate 依赖先记 `docs/DECISIONS.md`；契约/语义变更必记 DECISIONS。
4. INV02 谓词 `(to_member_id IS NULL OR to_member_id = ?N OR from_member_id = ?N)` P2 起新增两处复刻站（P2-1 stream、P2-2 enqueue fan-out），**逐字一致**，INVARIANTS.md INV02 行同步改站点清单。
5. TDD：先写红测试跑 `./vrun.sh --full` 记录红，再实现转绿；四态报告（DONE / DONE_WITH_CONCERNS / NEEDS_CONTEXT / BLOCKED）+红绿证据行。
6. 任务间串行，禁并行；只碰本任务文件清单。

## 设计决策（已裁死，实现者不再选）

- **D-P2-a stream 不碰位点**：`GET .../stream` 是"眼睛"不是"信箱"——只按 `after` 参数读，绝不读写 `cursors` 表（INV01 与 stream 互不干扰；GUI 刷新不吞 agent 未读）。
- **D-P2-b webhook at-least-once=outbox 表+后台 worker**：`webhook_outbox` 行状态机 pending→sent/dead；worker 每 1s 扫 `next_try_at<=now` 批量 20 条，失败指数退避 `min(5s·2^attempts,300s)`，5 次转 dead。发送与投递解耦=send 同锁段 enqueue（enqueue 失败=send 失败，账本一致优先）。worker 不写 audit（锁序+异步；死信可观测性=状态查询端点）。
- **D-P2-c webhook 线格式**：body=单行文本 `mhpigeon[<group_name>]: <from_name>→<to_name|all> <body空白压缩>`（ntfy 直接可读）；结构化进 headers：`X-Pigeon-Event: message` / `X-Pigeon-Group` / `X-Pigeon-Msg-Id` / `X-Pigeon-From` / `X-Pigeon-Level`。SSRF 第一道=仅 http/https；第二道=settings 键 `webhook_allow_private` 默认 `1`（放行内网，自托管主场景）；置 `0` 时拒 loopback/RFC1918/CGNAT(100.64.0.0/10，Tailscale 段)/link-local 字面 IP。域名解析类 SSRF=SECURITY.md 指引层。
- **D-P2-d progress 表在 003**（schema v3）：`progress` 与 `webhook_outbox` 同迁移文件 `003_p2.sql`；progress 不审计（高频低危，与 poll/watch 同律，DECISIONS）。
- **D-P2-e 422 收编用同名遮蔽**：新建 `src/http/json.rs` 定义 `pub struct Json<T>(pub T)`（FromRequestParts impl，失败→`ApiError::BadRequest(detail 截断 200 字符)`），routes.rs 的 `use axum::Json` 换成 `use crate::http::json::Json;`——全部 handler 签名零改动。响应仍 `{"error":"bad_request"}`；错误对象不加 detail 字段（契约不破）。
- **D-P2-f GUI 单文件**：`src/http/static/index.html`（HTML+CSS+JS 全内联，零构建链，M5）；`GET /` 与 `GET /index.html` 同响应 `text/html; charset=utf-8` + `Cache-Control: no-store`；hash 路由 `#/g/<gid>`；凭证 localStorage；双语 en/zh（浏览器语言自动+切换按钮持久化）；实时=循环 stream 长轮询（timeout=25s，返回即再挂，失败退避 2s）。
- **D-P2-g 邀请重置走 admin**：`POST /v1/groups/{g}/invite/reset`（Bearer admin_token，同 audit 手法）；新 token 32B hex，旧即时失效（UNIQUE 保证）；audit 动作 `invite_reset` 入 ALL。人不配 admin 时用 GUI"重新邀请"按钮=让 AI/管理员代办，D4 的 GUI 点选路径不受影响（入群仍只需旧邀请句）。

## 文件布局（P2 新增/改动总览）

```
src/store/notify.rs        P2-2  注册/查询/enqueue fan-out/validate_url
src/store/progress.rs      P2-3  上报/最新每成员一行动作
src/webhook.rs             P2-2  outbox worker（spawn_outbox_worker(state, shutdown)）
src/http/json.rs           P2-5  VJson 同名遮蔽 422 收编
src/http/static/index.html P2-4  GUI 单文件 SPA
src/db/migrations/003_p2.sql P2-2 webhook_outbox + progress 两表
src/state.rs               P2-2  增 hook: Arc<dyn HttpHook>（可注入发送器，测试用 mock）
tests/scenarios/p2_stream.rs / p2_webhook.rs / p2_progress.rs / p2_static.rs / p2_backlog.rs / p2_invite.rs
```

---

## 任务 P2-1：stream 端点（免租约长轮询，GUI 的实时底座）

**新建** `tests/scenarios/p2_stream.rs`；**改** `src/store/messages.rs`（加 `stream`）、`src/http/routes.rs`（加 handler+路由 `/v1/groups/{gid}/stream`）。

钉死签名：

```rust
// store/messages.rs —— 不读不写 cursors（D-P2-a）
pub fn stream(
    conn: &rusqlite::Connection,
    group_id: &str,
    member_id: i64,
    after_id: i64,
) -> ApiResult<Vec<Message>>
// HTTP GET /v1/groups/{gid}/stream?after=<i64>&timeout=<f64 缺省 25 clamp 0.05..=60>
// 鉴权 MemberCtx；循环同 watch：{lock→stream→drop}→非空即 200 {"messages":[...]}，空 sleep 200ms，墙钟 Instant 仅 deadline
```

红测试（scenarios，TestApp 复用 p1_watch 的 MockClock 冻结模式）：
1. `stream_delivers_new_message_quickly`——挂 stream（after=0），另一成员 send，断言 <1500ms 返回含该消息。
2. `stream_does_not_advance_cursor`——stream 收到后 `GET messages`（poll）仍见同一条（INV01 隔离）。
3. `stream_respects_dm_visibility`——c→a 的 DM，b 挂 stream 收不到；a 收得到。
4. `stream_after_filter`——after=<最后 id> 返回空数组。
5. `stream_bad_params`——after 缺省/负 →400 bad_request；timeout=abc →400。
6. `stream_empty_waits_full_window`——空 stream timeout=0.3 实测 ≥0.25s 返回 `{"messages":[]}`。

commit: `feat(http): cursor-free stream long-poll (INV02 site #4, D-P2-a)`

## 任务 P2-2：webhook 通知（003 迁移 + outbox worker + notify 端点）

**新建** `src/db/migrations/003_p2.sql`、`src/store/notify.rs`、`src/webhook.rs`、`tests/scenarios/p2_webhook.rs`；**改** `src/db/mod.rs`（SCHEMA_VERSION=3+MIG_3）、`src/state.rs`（`pub hook: Arc<dyn HttpHook>`）、`src/http/routes.rs`（notify 3 端点+send 埋 enqueue）、`src/http/mod.rs`（路由+注释）、`src/store/audit.rs`（action::ALL 增 `notify_set`/`notify_clear`）、`src/lib.rs`（`pub mod webhook;`）。

```sql
-- 003_p2.sql（D-P2-d）
CREATE TABLE webhook_outbox(id INTEGER PRIMARY KEY AUTOINCREMENT, member_id INTEGER NOT NULL,
  gid TEXT NOT NULL, msg_id INTEGER NOT NULL, url TEXT NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0, next_try_at INTEGER NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('pending','sent','dead')) NOT NULL DEFAULT 'pending',
  last_error TEXT, created_at INTEGER NOT NULL, UNIQUE(member_id, msg_id));
CREATE INDEX idx_outbox_pending ON webhook_outbox(next_try_at) WHERE status = 'pending';
CREATE TABLE progress(id INTEGER PRIMARY KEY AUTOINCREMENT, gid TEXT NOT NULL,
  member_id INTEGER NOT NULL, text TEXT NOT NULL, pct INTEGER, created_at INTEGER NOT NULL);
CREATE INDEX idx_progress_group ON progress(gid, id);
```

钉死签名：

```rust
// store/notify.rs
pub trait HttpHook: Send + Sync {
    /// 单行文本 body + headers；Ok(())=2xx，Err(描述)=可重试失败
    fn post(&self, url: &str, body: &str, headers: &[(&str, &str)]) -> Result<(), String>;
}
pub struct UreqHook;  // 生产实现：ureq blocking，timeout_connect 2s / timeout 5s
pub fn set_notify(conn, gid, member_id, url: Option<&str>, clock) -> ApiResult<Option<String>>
   // Some(u)：validate_url 不过→BadRequest；UPDATE members SET notify_url=u；audit notify_set
   // None/空串：置 NULL；audit notify_clear。gid 不符→MemberNotFound。返回存值（None→None）
pub fn validate_url(url: &str, allow_private: bool) -> Result<(), &'static str>
   // 仅 http/https；host 字面 IP 且 !allow_private 且落在 127/8, 10/8, 172.16/12, 192.168/16, 100.64/10, 169.254/16, ::1, fe80→拒 "private_address_blocked"
   // settings 键 webhook_allow_private（缺省 '1'，进 store/mod.rs Rust const + 001 seed 不改——读取端回退默认即可，不加 seed 行防迁移面扩大，记 DECISIONS）
pub struct FanoutRow { pub member_id: i64, pub url: String, pub msg_id: i64 }
pub fn enqueue_for_message(conn, gid, msg_id, from_id, to_id: Option<i64>, clock) -> ApiResult<Vec<FanoutRow>>
   // SELECT id, notify_url FROM members WHERE group_id=?1 AND id != ?from AND notify_url IS NOT NULL
   //   AND (to_member_id IS NULL OR to_member_id = id OR from_member_id = id)——不对：可见性看的是消息目标。正确=对每个候选 c：消息对 c 可见 ⇔ to_id IS NULL OR to_id = c.id OR c.id = from_id（from 排除后剩前两项）。SQL：
   //   `WHERE group_id = ?1 AND id != ?2 AND notify_url IS NOT NULL AND (?3 IS NULL OR id = ?3)`
   //   ?2=from_id ?3=to_id。INV02 语义复刻（服务端 fan-out 站，逐字注释指向 INVARIANTS）
   // 每候选 INSERT webhook_outbox(status pending, next_try_at=now) ON CONFLICT(member_id,msg_id) DO NOTHING
// webhook.rs
pub fn spawn_outbox_worker(state: Arc<AppState>, shutdown: tokio_util 或 watch::channel) -> tokio::task::JoinHandle
   // 循环 1s：lock→SELECT pending WHERE next_try_at<=clock.now() ORDER BY next_try_at LIMIT 20（拷出 (id,member_id,gid,url,msg_id,attempts) 后放锁）
   // →逐条：查 msg+from_name+group_name+to_name（再取锁一次，批前一次读齐亦可）→组 body 单行文本（D-P2-c）→state.hook.post→回锁 UPDATE：2xx→sent；Err→attempts+1,last_error,next_try=now+min(5000·2^attempts,300000)；attempts>=5→status=dead
   // tokio::task::spawn_blocking 包住 hook.post（blocking ureq）
```

HTTP 端点（全 MemberCtx 本人）：`POST .../notify` `{"url": "http|https|或 null 注销"}` → `{"notify_url":...}`；`GET .../notify` → `{"notify_url":...}`；`GET .../notify/outbox?limit=20`（clamp 1..=100）→ `{"entries":[{msg_id,status,attempts,last_error,next_try_at,url}]}`（本人行，created desc）。send handler 埋点：`store::messages::send` 成功后**同锁段** `enqueue_for_message`，失败整体 500（账本一致，D-P2-b）。

红测试（unit notify.rs + scenarios p2_webhook.rs，mock hook=Arc<Mutex<Vec<CapturedPost>>> 实现 HttpHook，可编程 Ok/Err）：
1. `validate_url_matrix`——http ok/https ok/ftp、file、//缺scheme、空→Err；内网 IP `http://127.0.0.1/x` allow=true ok、allow=false Err；`http://192.168.1.5`、`http://100.64.0.1`（Tailscale 段）、`http://[::1]` 各拒；`http://example.com` 私网判断不触碰（不做 DNS）。
2. `set_notify_roundtrip_and_unregister`——注册/覆盖/注销（null）+ GET 端点回显 + audit notify_set/clear 落痕。
3. `enqueue_fanout_excludes_sender_and_invisible`——a 注册、b 注册、c 未注册；a→b DM：enqueue 命中 b 不含 a/c；广播：命中 b、c 不含 a。
4. `send_then_webhook_delivered`（scenario）——注册 mock 成功 hook→send→轮询 GET /notify/outbox ≤3s 见 sent + hook 捕获 body 单行格式逐字断言（含 `[<group>]: <from>→all` 前缀）+ headers 五键。
5. `webhook_retry_backoff_then_dead`——hook 恒 Err：attempts 递增、next_try_at 按 5s·2^n 推进（MockClock advance 精确推）、第 5 次失败后 dead；GET outbox 可见 last_error。
6. `enqueue_failure_fails_send_atomically`——（可测性弱，用 mock hook 不参与；改用 SQL 断言：send+enqueue 同锁，构造 enqueue SQL 前置条件破坏=删 notify_url 列不可行）→ 替换为：`dead_not_requeued_after_resend`（dead 终态不再被 worker 扫）。
7. `outbox_limit_clamped`——limit=999→20 行封顶上限 100；limit=abc→400。
8. `notify_outbox_only_own_rows`——b 查 outbox 不见 a 的行。
9. worker 起停：TestApp 增 `worker` 字段（spawn+shutdown），Drop/stop 显式，防测试间泄漏（common.rs 改动记任务书）。

commit: `feat(webhook): notify registration + outbox worker at-least-once (003 migration, D-P2-b/c)`

## 任务 P2-3：progress 端点（表已在 003）

**新建** `src/store/progress.rs`、`tests/scenarios/p2_progress.rs`；**改** routes.rs+mod.rs（2 端点）。

```rust
pub fn report(conn, gid, member_id, text: &str, pct: Option<i64>, clock) -> ApiResult<ProgressRow>
   // text 空/纯空白→BadRequest；pct Some(n) 须 0..=100 否则 BadRequest；写 created_at=clock.now_ms()
pub fn latest_per_member(conn, gid) -> ApiResult<Vec<ProgressRow>>
   // WHERE id IN (SELECT MAX(id) FROM progress WHERE gid=? GROUP BY member_id) ORDER BY id
```

端点：`POST .../progress` `{"text","pct"?}` → 行 JSON；`GET .../progress` → `{"entries":[...]}`（每成员最新一条，含 member_name join）。测试 4 项：上报+回读、每成员只回最新（两次上报一条）、pct 越界/负→400、空 text→400、跨群隔离。
commit: `feat(store): progress report endpoints (D-P2-d)`

## 任务 P2-4a：GUI 骨架+核心视图（收发动线全通）

**新建** `src/http/static/index.html`、`tests/scenarios/p2_static.rs`；**改** `src/http/mod.rs`（GET / + GET /index.html → Html(include_str!)，no-store）、`src/lib.rs` 或 routes 加 static handler。

GUI 契约（实现者按此写全量单文件 HTML/CSS/JS；契约=DOM id + 行为，Rust 测试按 id 断言存在性）：

```
id=app 视图容器。hash 路由：#/home、#/g/<gid>。
id=server-url 输入（默认取 location.origin）；localStorage 键 pigeon.<server>.groups → [{gid,name,member_id,secret}]。
# 首页：id=join-block（输入 invite token，?invite= 参数自动预填 id=invite-input 且 URL server 参数预填 server-url）
  id=create-block（群名→POST /v1/groups→显示邀请句 [可复制 id=copy-invite]→自动用返回值建群会话）
  id=known-groups（已存凭证群列表，点击进 #/g/<gid>）。
  入群流：POST /v1/groups/{gid}/members {invite,name,kind:"human"}→存 {member_id,secret}→进群页。secret 仅此一次展示（id=shown-once-note）。
# 群页 tab 条 id=tabs：messages|members|progress|resources|invite|admin。
  messages：id=msg-stream 气泡列表（自己右、他人左；DM 加 .dm 标记；level1 .imp level2 .block 样式）；level2 他人发我的消息带 id 行内 ack 按钮（POST acks）；未加载历史先 GET messages?ack=false?——注意：GUI 用 stream 拉新，历史用 GET /messages?ack=false（poll 不推位点变体？poll 默认 ack=true——GUI 拉历史必须 **ack=false**，首次进页 after=0 用 stream 全量即历史，统一走 stream 不碰 poll=零位点污染，钉死）。
  发送框 id=send-input + id=level-select（0/1/2 三档下拉）+ id=to-select（成员下拉，默 all；选项来自 members）→POST /messages。
  实时：loop GET stream?after=<maxSeen>&timeout=25（返回 concat 去重→渲染→立即重挂；网络错退避 2s）。
  members：GET status 每 10s——名字、kind、online 圆点（.on/.off）、watching、unread。
  progress：GET progress 列表+id=prog-input/id=prog-pct 上报自己。
  resources：GET locks（活跃行表：type/value/holder/note）+登记表单（POST locks）+本人行 release 按钮。
  invite：显示当前 invite token+复制按钮+邀请链接文本 `?invite=<t>&server=<origin>`+复制；（重置按钮仅 admin token 已配时显示→POST invite/reset，P2-6 后端先行，GUI 本任务放按钮+admin 判断）。
  admin：输入 admin token（sessionStorage pigeon.<server>.admin）→GET /v1/audit?limit=50 表格；401/503 提示。
  i18n：id=lang-btn EN/中文切换，字典 const I18N={en:{...},zh:{...}}，data-i18n 属性回填；默认=navigator.language 以 zh 开头取 zh 否则 en；localStorage pigeon.lang 持久。
  响应式：<meta viewport>；≤768px tab 条沉底（id=tabs 固定底部）、msg-stream 全宽、发送框沉底固定；点按目标 ≥44px。
  全部文案走 i18n，无裸中/英文硬编码（aria/role 属性齐：id=msg-stream role=log、tabs role=tablist）。
```

Rust 测试（p2_static.rs）：`GET /` 200+`text/html`+no-store；body 含全部契约 id 字符串（断言清单见上，缺一个红）；`GET /index.html` 同体；未知路径 404 不吞（`GET /nope`→404）。JS 行为=人工自测清单（P2-7 写入 TESTING.md，用户手机+桌面浏览器执行）。
commit: `feat(gui): embedded single-file SPA core (serve + static contract tests, D-P2-f)`

## 任务 P2-5：BACKLOG 收编（422→400 / settings 严格键 / online 窗口动态）

**新建** `src/http/json.rs`、`tests/scenarios/p2_backlog.rs`；**改** routes.rs 一行 import（axum::Json→crate::http::json::Json）、`src/store/settings`（validate 增未知键→400）、routes status 处读 `online_window_s`。
测试：body `{"no_body":1}` 打 messages→400 `{"error":"bad_request"}`（替换 p1_locks.rs 现 422 钉死测试，DECISIONS 记收编）；settings PATCH `{"rate_limit_per_min":60,"hack":1}`→400 零写痕；status online 判定用 settings 键（MockClock 精确推 90/91s 边界，改 10s 后生效）。
commit: `fix(http): 422 bypass unified to 400 bad_request + strict settings keys + online window tunable`

## 任务 P2-6：邀请重置（admin）

**改** routes.rs（`POST .../invite/reset`）、store/groups.rs（`regenerate_invite(conn,gid)->ApiResult<String>` 32B hex+UPDATE+返回新值）、audit ALL 增 `invite_reset`。测试：reset 后旧 invite join→401 invite_invalid、新 invite join→200、非 admin→401/503 矩阵、audit 落痕。
commit: `feat(groups): admin invite reset with audit trail (D-P2-g)`

## 任务 P2-4b：GUI 打磨（block 动线+失联可视化+空态）

**改** static/index.html。新增：block 消息在成员 tab 汇总"欠账"（自己 pending_blocks/awaiting_reply 来自 status——P1-4 status 已含）；成员失联 90s 灰化动画；空态插画区（纯 CSS）；msg 气泡时间戳+相对时间 i18n；复制成功 toast；错误 toast 统一（fetch 非 2xx→id=toast）。Rust 契约测试增对应 id。
commit: `feat(gui): block ledger + offline viz + polish pass`

## 任务 P2-7：文档收口 + 全链场景

**新建** `SECURITY.md`（SSRF 承诺与限制/TLS 反代/admin token 与 member secret 保管/webhook body 含消息正文的泄露面声明/Tailscale 建议）、`docs/notify.md`（ntfy 自建 3 行示例+curl 注册示例+团团微信桥演示 URL 标注**非依赖**）、`tests/scenarios/p2_full_chain.rs`（大剧本：建群→人 GUI 凭证式 join→agent join+注册 hook→agent 发 block 给人→人 stream 秒收→status 见 awaiting_reply/pending_blocks→人 ack→双侧清→人发 progress→人查 locks 空表→admin reset invite→旧句 401→全程 audit 顺序断言）；**改** AGENTS.md（+webhook worker 锁序注记/GUI 维护=单文件+契约测试位置/stream 与 enqueue 谓词站点）、README（+GUI 截图位说明/webhook/progress 快速开始）、INVARIANTS（INV02 站点 3→5 行改全文；新增 INV10=webhook 至少一次投递+dead 终态可观测，挂 p2_webhook 测试；INV11=stream 永不触碰 cursors，挂 p2_stream）、CHANGELOG `[0.3.0-p2]`、TESTING.md（VM 重建步骤+GUI 人工自测清单）。
commit: `docs: P2 closure — SECURITY/notify/invariants/CHANGELOG + full-chain scenario`

## 任务 P2-8：终审+收口（控制者主导）

全分支只读终审 subagent（清单沿用 P1：七纪律+新锁序[worker 两取锁段禁交叉]+INV02 五站逐字 diff+GUI 契约面+SSRF 边界+文档一致性）→ Important 全 TDD 修 → `./vrun.sh --full` 全绿+clippy+doctor → merge main + tag `v0.3.0-p2` → 微信验收汇报 + 催 GitHub 账号。

## 里程碑出口判据

全量测试绿（预计 ~120+）· clippy -D warnings 零警 · doctor schema_current(v3) · GUI 手机/桌面人工自测过（用户执行，TESTING.md 清单）· webhook ntfy 实测 1 条到手机（用户手机侧配合，演示非依赖）· INV02 五站/INV10/INV11 挂账 · 文档六件套+SECURITY+notify 更新 · tag 落 main。
