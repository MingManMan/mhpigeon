# mhpigeon P3「补齐」实现计划（goal-909ccc35）

上位：spec §7-P3 + docs/BACKLOG.md P3 账。基线=main@974d99d（v0.3.0-p2，136 测试全绿）。分支 **feat/p3**。
架构事实：`store/`=纯 SQL（`&Connection`+`&dyn Clock`）→ `http/`（每 handler 恰一次 `db.lock()`）→ `main`=clap。SCHEMA_VERSION=3→本迭代=4。`messages.target_group` 列 **001 已建**（未启用）；`retention_days` 键 seed 已在。acks=message 行级 `acked_at`（无独立表）；cursors/audit 独立无 FK 级联依赖 messages。

## 全局纪律（每任务书必须原样携带）

1. 本机禁 cargo test——一切测试 `./vrun.sh --full`；本机只 `cargo check`/`cargo clippy --all-targets -- -D warnings`。
2. clippy 零警门禁；TDD 红证据先行（贴失败输出原文）。
3. 注释=一行式 AI 指针（红线 7）。
4. 契约/语义变更记 docs/DECISIONS.md；新 crate 依赖先记 DECISIONS（红线 5）。
5. 报告只发 commit 落盘后；防伪三件套逐字：`git log -2` + `git show --stat HEAD` + vrun 全量计数行。
6. 全量计数=`../pigeon-lab/vmsh test "cd pigeon && cargo test 2>&1 | grep -E 'Running|test result'"`。
7. 四态报告（DONE/DONE_WITH_CONCERNS/NEEDS_CONTEXT/BLOCKED）+偏离清单；报告早于落盘=违规。
8. 任务间严格串行（routes.rs/store/mod.rs/audit.rs 交叠，禁并行派发）。

## 文件布局（新增/改动）

```
src/db/migrations/004_p3.sql   P3-1  windows 表（唯一新迁移）
src/store/windows.rs           P3-1  set/get/delete/list
src/store/cleanup.rs           P3-4  纯 SQL 清理（CLI 调用）
src/cli/*.rs                   P3-3/4/5  backup|restore|cleanup|client 子命令
src/http/routes.rs             P3-1/2/6  windows 端点、跨群分支、invite 遮蔽
src/store/messages.rs          P3-2  send_forwarded（代投递）
tests/scenarios/p3_windows.rs  p3_cross_group.rs  p3_cleanup.rs  p3_invite_share.rs
tests/cli_backup.rs            tests/cli_client.rs
```

---

## 任务 P3-1：004 迁移 + windows 时间窗 CRUD

`004_p3.sql`：`CREATE TABLE windows(group_id TEXT NOT NULL REFERENCES groups(id), name TEXT NOT NULL, spec_json TEXT NOT NULL, updated_at INTEGER NOT NULL, PRIMARY KEY(group_id, name));`（时间窗=成员值守声明，纯声明面零行为耦合——spec R1 最小语义，YAGNI 不使能自动静音/放行）。SCHEMA_VERSION=4。doctor 的 tables_present 键清单补 windows。

`store/windows.rs` 钉死签名：
- `pub fn set(conn,&gid,&member_id,&name,spec_json,&dyn Clock)->ApiResult<()>`：成员须在本群（复用 members 反查手法）；name 非空 trim；**spec_json 必须 `serde_json::from_str::<serde_json::Value>` 合法**否则 BadRequest；UPSERT ON CONFLICT(group_id,name) DO UPDATE（updated_at=clock）。
- `pub fn list(conn,&gid)->ApiResult<Vec<WindowRow>>`（name,spec_json,updated_at + member name JOIN——windows.name 即成员名，LEFT JOIN members ON (group_id,name) 带出 kind）
- `pub fn delete(conn,&gid,&member_id,&name)->ApiResult<()>`：**只能删自己的窗**（name==本人 name，否则 Forbidden 403）；无行 NotFound（幂等语义=Ok，与 lease release 一致→裁定：**删无行=Ok 幂等**，DECISIONS 记）。

HTTP（MemberCtx）：`PUT /v1/groups/{gid}/windows` body={"name"?,"spec_json"}（name 缺省=本人 name）；`GET /v1/groups/{gid}/windows`；`DELETE /v1/groups/{gid}/windows/{name}`。审计 `WINDOW_SET`/`WINDOW_DELETE`（detail={"name"}，不入 spec_json 全文防大 blob；**审计频度=低频写面照审**）。audit action 增两枚举+ALL。

测试（p3_windows.rs，TestApp）：①set→GET 见本人行（kind 带出）→PUT 同名=更新（updated_at 推进，MockClock 或 10s 差值）②非法 JSON spec_json→400 零写痕③删他人窗→403④删无行→幂等 200⑤audit 含 window_set/window_delete 行且 detail 无 spec_json 正文⑥doctor windows 表在 tables_present（cli 或集成层核——lib 层直接测 migrate 后 sqlite_master 含 windows）。
commit: `feat(windows): time-window declaration table + CRUD with self-owned delete (004 migration)`

## 任务 P3-2：跨群投递（同名即同实体）

语义钉死（记 DECISIONS + docs/notify.md 无关、api.md 补）：send 增可选 `target_group`（gid 字符串）。流程=鉴权于**源群**A→A 成员 M（name=N）→查**目标群 B** 是否存在（GroupNotFound）→查 B 中 name=N 成员（**同名即同实体**，无→`MemberNotFound` 404）→消息**只落 B 邮箱**（from=B 侧该成员 id；to 语义照旧=**按 B 侧成员 id** 解释，缺省广播 B；level/限额**计 B 桶**；created_at=now）→**A 不落消息行**。审计=A 群 `FORWARD`（detail={"target_group":B,"msg_in_target":<id>}）+ B 群正常 `SEND` 行（from=B 侧 id）。INV02 不破：B 行谓词原生适用。响应=B 侧 MessageOut + `{"forwarded_to":B}` 字段。**GUI 不改**（人用不到跨群，CLI/API 面能力）。

`store/messages.rs` 钉死：`pub fn send_forwarded(conn, src_gid, dst_gid, src_member_id, to: Option<i64>, level, body, &dyn Clock) -> ApiResult<Message>`（内部：目标同名解析→B 限额检查→INSERT B 行→B 侧 notify fan-out enqueue（**同锁段原子，INV10 语义一致**；发件人自排除=B 侧 self）→双审计由 handler 分别记录 store 不埋）。校验序（全在 handler 单锁段内）：鉴权(A)→源群存在→目标群存在→目标同名存在→尺寸/level 校验（复用现 send 校验函数）→B 限额→写入。
错误面零新增码（GroupNotFound/MemberNotFound/BadRequest/RateLimit/MessageTooLarge 全存）。

测试（p3_cross_group.rs）：①A 群 a1+a2、B 群同名 b1(=a1 的实体,B 侧行)+b2 → a1 发 target_group=B 广播 → **b2 poll 收到**（from=B 侧 b1 行 id、body/level 正确）+b1 亦可见（from=自己合法）②A 群 poll 看不到（a2 unread=0、messages 无行）③B 无同名成员→404 member_not_found 且 A 无审计 SEND 痕迹（有 FAILED?——**裁定：校验失败不留 FORWARD 审计**，与 409 不留痕同律）④audit：A 有 forward 行（detail 含 target_group）、B 有 send 行⑤B 广播触发 B 的 webhook 订阅者 enqueue（fan-out 在目标群生效）⑥限额计 B（B 桶打满 60→第 61 条 429，A 桶不受影响）。
commit: `feat(messages): cross-group delivery by same-name identity (forward semantics, audit pair)`

## 任务 P3-3：backup/restore CLI + 两笔时序工程账

CLI（`src/cli/backup.rs`）：
- `mhpigeon backup --db X --out Y [--force]`：X 不存在→exit 1 报 `db_exists` fail 人话；**开连接→`PRAGMA wal_checkpoint(TRUNCATE)`→close→fs::copy(X,Y)**（Y 存在无 --force→报错 exit 1）；成功打印字节数。
- `mhpigeon restore --db Y --into X [--force]`：Y 存在拒绝（--force 覆盖）；copy Y→X + 连带复制 `<Y>-wal`（**若存在且非空**——backup 已 checkpoint 则正常无 wal，但兼容备份自活库现场）。完成打印 `run mhpigeon doctor --db X` 提示。两命令纯文件面零 HTTP。
工程账两笔（同 commit 修，DECISIONS 各一行）：
- **pragma_update 入迁移事务**：迁移执行体现在 `unchecked_transaction` 内跑 SQL 后 commit、pragma 后置——改为**同一事务内** `pragma_update` 后 commit（SQLite user_version 事务安全）。回归测试：002 幂等面不变+新迁移中断不留半版本（用 migrate_for_test 钩子注错模拟：断言 user_version 保持旧值+表无半态）。
- **热备时序**：`open()` 热备从"开连接前 copy"改为"**开连接 checkpoint(TRUNCATE) 后** copy（ver<SV∧tables>0 判定不变；copy 时附带非空 -wal——checkpoint 后正常为空，防御性带走）再 migrate"。测试：预置 legacy v0 库+残留 wal 场景（手工构造：小库+wal 有内容不易合成→退而求其次=断言 checkpoint 后 fs::copy 的快照可被 db::open 打开且 user_version 旧值、数据完整=恢复语义等价）。
backup e2e（tests/cli_backup.rs，CARGO_BIN_EXE+真临时目录）：①seed 库（TestApp 建群写消息后 take db path 或用 store API 直写）→backup→再写数据→restore --into 新路径→`mhpigeon doctor --db 新路径` all_pass+数据=快照点（groups 数一致）②Y 已存在无 --force→exit 1③X 不存在→exit 1。
commit: `feat(cli): backup/restore with checkpoint-consistent snapshots; fix pragma-in-tx + backup-after-checkpoint timing`

## 任务 P3-4：cleanup 子命令（retention_days 生效，INV14）

`store/cleanup.rs`：`pub fn purge(conn, cutoff_ms: i64, dry_run: bool, &dyn Clock) -> ApiResult<Vec<(String gid, u64 deleted)>>`：选择谓词钉死=**`created_at < cutoff AND acked_at IS NULL AND level = 2` 的行不删（INV14：未回执 block 永不入清理）** 且 `id` 无 cursors 上界依赖（裁定：cursors.last_id 指向已删行**无害**——INV01 poll 用 id>last_id 单调比较不依赖行存在；测试钉死删后 poll 行为不变）。dry_run=SELECT COUNT 分组返回；执行=DELETE 后按群 audit `CLEANUP`（detail={"deleted":n,"cutoff":ms}）；每群一行审计。
CLI：`mhpigeon cleanup --db X [--days N] [--yes]`：days 缺省=读 settings.retention_days；**0/缺键→打印"永久保留策略（retention=0），无事可做" exit 0**；N 显式传入覆盖。**默认 dry-run** 打印每群 {gid,名称,count,最老 created_at}；`--yes` 真删+审计+汇总。cutoff=clock.now_ms()-days*86_400_000。
INV14 立牌（INVARIANTS.md：cleanup 永不删除未回执 block、不触碰 cursors）；守护测试名 `inv14_cleanup_preserves_unacked_blocks_and_cursors`。
测试（p3_cleanup.rs 集成 + tests/cli_backup.rs 旁挂或新建 cli_cleanup e2e）：①seed 混合消息（直写 SQL 造 created_at 老/新、level 2 未回执/已回执）→dry-run 计数正确零删除→--yes 删除正确+**未回执 level2 幸存**+cursors 行未动+删后 poll 语义不变（INV01 站点）+audit 每群 cleanup 行②retention=0 默认=no-op exit 0③--days 覆盖设置。
commit: `feat(cli): retention cleanup with unacked-block preservation (INV14)`

## 任务 P3-5：CLI 全客户端命令面

`src/cli/client.rs`：通用 `fn req(method,&url,path,&[headers],body:Option<Value>)->Result<Value,String>`（ureq blocking 复用 post 模式；错误映射=人话一行+exit 1）。公共参数结构（clap #[command(flatten)]）：`--url --group --member --secret`。子命令（顶层）：
- `join --url --group --invite --name [--kind human|agent]` → 打印 `member_id` + `secret`（一次性人话提示保存）
- `send … --body [-t/--to <member_id>] [--level N] [--target-group GID]` → **等价 `post send` 提升为顶层**（镜像逻辑复用 cli_post 的 mirror_line/write_mirror 函数体——重构共享；`post send` 保留为**别名**，--help 标注 deprecated-equivalent，DECISIONS 记）→ 成功打印 msg id+镜像行号
- `poll … [--no-ack] [--limit N]` → 每行 `id  level  from→{to|all}  body`（ack 默认 true=拉取即推进，对齐 API 默认）
- `watch … --holder H [--timeout S]` → 单次长轮询到首批消息即打印退出（agent 自循环友好，docs 声明非驻留）
- `status …` → 每成员一行 `name kind online last_seen [watching]`
- `locks …` / `lock acquire … --holder H [--ttl-ms N]` / `lock release … --holder H`
输出人话默认+全局 `--json` 原始透传（post/backup 等已有子命令不回归破坏）。cli.md 文档 P3-7 写。
测试（tests/cli_client.rs，CARGO_BIN_EXE+TestApp）：全链剧本 CLI 版=join(拿 secret)→send→poll(收+位点推进)→再 poll(空)→status(两行 online)→lock acquire→locks 列表→release→send --target-group（双群同名场景）→--json 输出为合法 JSON。断言退出码+stdout 关键字。
commit: `feat(cli): full client command surface (join/send/poll/watch/status/locks) over shared req helper`

## 任务 P3-6：BACKLOG 收紧包

①**allow_invite_share**：settings 白名单第六键（"1"缺省/"0"）；`GET /v1/groups/{gid}` 响应对任意成员在"0"时 **invite_token=null**（列遮蔽非作废：**已知 token 仍可 join=诚实语义**，SECURITY/api.md 声明）；PATCH 回显同规则遮蔽；audit setting_change 照记。GUI 邀请复制区对 null 显示"分享已禁用"（i18n 双语，p2_static IDS 不破=不删 id）。测试：0→GET null；PATCH 回显遮蔽；token 仍可用 join 200；1→恢复回显。
②**M-2**：validate_url host 缺失 `Err("empty_host")`（对外仍 400，测试断言不变）。
③**M-3**：SECURITY.md §2 加一句（`http://127.1`/`0x7f000001` 等非标字面形按域名放行=字面 IP 判定的已知子情形，仅 allow_private="0" 时相关）。
④**M-4**：p2_static IDS 补 secret-line/secret-copy+7 个 pane-*（38 个，只增）。
⑤**两笔裁定**（DECISIONS，不动码）：settings 改动权限维持"任何成员+全审计"（单实例群内互信威胁模型，owner/role 非 spec 概念=不发明）；限额维持全局语义（per-group 改造=表结构+全读路径扇出，个人自托管收益≈0，close 该 BACKLOG 条目注明翻案条件=多租户需求出现）。
commit: `feat(settings): allow_invite_share gate + finalize BACKLOG M-2/3/4 + permissions/per-group rulings`

## 任务 P3-7：文档收口（新内容 P3-8 终审核对）

- **docs/cli.md**（新）：全命令面（serve/doctor/post/backup/restore/cleanup/join/send/poll/watch/status/lock*）逐条=语法+参数+输出样例+退出码；agent 集成建议段（poll 循环模板+watch 单次形态）。
- **docs/api.md**（新）：全端点表（方法/路径/鉴权/请求/响应字段/错误码）——含 windows、send.target_group 语义、invite 遮蔽、settings 六键。**ARCHITECTURE.md**（新，spec M7）：模块职责+数据流+设计承诺（单实例 by design/无 TLS 栈/租约防孤儿/webhook at-least-once）。
- AGENTS.md：分层地图+windows/cleanup/backup 站点；已知坑视新增；README：CLI 快速开始补一段+功能表更新；CHANGELOG `[0.4.0-p3]`（逐条带 commit）；INVARIANTS.md：INV13（跨群=同名实体，A 不落行/双审计成对，挂 p3_cross_group 测试）+INV14（cleanup 保未回执 block+不动 cursors）入表；TESTING.md 剧本清单表补 p3_* 四文件+cli 两文件。
- 全库 grep 收口：stale 计数（"N 测试全绿"字样）、路由计数注释、IDS 计数注释与实际一致。
commit: `docs: P3 closure — cli/api/architecture + INV13/14 + changelog/testing sync`

## 任务 P3-8：终审+收口（控制者主导）

独立只读终审（清单=历轮全集+新项：**004 迁移幂等与回滚面、跨群双审计成对性与 B 桶限额正确性、cleanup 谓词与 INV14 逐字、backup checkpoint 时序修复真生效（读 open() 码路）、CLI req helper 错误映射完整性、INV13/14 测试实存、cli.md 与实码逐参数一致、IDS[38] 双向**）→ Important 全 TDD 修 → `./vrun.sh --full` 全绿+clippy+doctor(v4) → merge main+tag `v0.4.0-p3` → 微信验收汇报。

## 里程碑出口判据

全量绿（预计 ~160+）· clippy -D warnings 零警 · doctor schema_current(v4)+windows 表在 · INV01-14 全挂命名测试 · CLI 全命令面 e2e 过（join→send→poll 链=R6"任何 AI 窗口一条命令接入"兑现）· 文档 cli/api/architecture 三件新增 · tag v0.4.0-p3 落 main。
