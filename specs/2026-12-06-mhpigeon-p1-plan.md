# mhpigeon P1 实施计划——纪律全量（watch 租约 / block 回执链 / 心跳失联 / 审计 / 资源 / 限额 / 镜像 / 错误码）

日期：2026-12-06 ｜ 基线：main @ v0.1.0-p0（a5508bd）｜ 规格：mhpigeon-spec.md v0.2（D3 租约哨兵、R1 能力全量、§3 数据模型、§5 API、防失控条款）

## 全局纪律（每个任务书原样携带）
1. 本机只允许编辑 / `cargo check` / `cargo clippy --all-targets -- -D warnings`；**本机禁跑 `cargo test`**，一切测试经 `./vrun.sh`（VM 内）。
2. TDD：先红（记录关键错误行）后绿（记录 `test result:` 行）再提交；每任务一 commit。
3. 时间只走注入 `Clock`；错误只走 `ApiError`；store 零 HTTP、http 零 SQL；每 handler 恰一次 `db.lock()`，**watch 长轮询严禁跨 sleep 持锁**。
4. 语义/契约变更记 `docs/DECISIONS.md`；不变量记 `docs/INVARIANTS.md` 并挂命名测试。
5. 断言不许弱化；测试笔误改测试须报告论证；改产品代码须论证是产品错。

## P1 里程碑出口（全部满足才算完成）
- `./vrun.sh` 全绿（P0 的 35 项 + P1 新增全部）；`cargo clippy --all-targets -- -D warnings` 零警。
- `mhpigeon doctor` 对 v2 库全过、对 v1 旧库自动迁移+热备。
- INVARIANTS.md 更新：INV05 一格一哨（租约）、INV06 资源冲突即拒、INV07 block 闭环，各有命名守护测试。
- docs/error-codes.md 全码表与 error.rs 逐字一致（有一致性测试）。
- CHANGELOG `[0.2.0-p1]`；tag `v0.2.0-p1`。

## 数据模型（迁移 002，schema_version→2）
```sql
CREATE TABLE leases(member_id INTEGER PRIMARY KEY, gid TEXT NOT NULL, holder_id TEXT NOT NULL, expires_at INTEGER NOT NULL);
```
（`member_id` 主键=INV05 数据库级强制：每成员至多一条租约行。）
```sql
CREATE TABLE audit(id INTEGER PRIMARY KEY AUTOINCREMENT, ts INTEGER NOT NULL,
  gid TEXT NOT NULL, member_id INTEGER, action TEXT NOT NULL, detail TEXT NOT NULL);
CREATE TABLE resources(id INTEGER PRIMARY KEY AUTOINCREMENT, gid TEXT NOT NULL,
  member_id INTEGER NOT NULL, rtype TEXT NOT NULL, rvalue TEXT NOT NULL,
  note TEXT, released_at INTEGER);
CREATE INDEX idx_res_active ON resources(gid, rtype, rvalue) WHERE released_at IS NULL;
```
租约默认 TTL=60_000ms（常量 `DEFAULT_LEASE_TTL_MS`，watch 内 ttl=max(5000, timeout_ms*2)）。

---

## 任务 P1-1：迁移事务化 + 002 新表 + doctor 适配
**背景**：终审 Minor②——现迁移用裸 `execute_batch` 无事务，002 起必须"每条迁移一个事务，半途失败零残留"。
**文件**：`src/db/mod.rs`、`migrations/002_p1.sql`（内嵌 include_str!）、`src/doctor.rs`、测试同步。
**实现钉死**：
- `pub const SCHEMA_VERSION: i64 = 2;` 迁移循环改调 `fn apply_migration(conn, sql) -> rusqlite::Result<()>`：`conn.execute_batch("BEGIN")?` + 逐语句执行（sql split(';') 滤空）或 `unchecked_transaction`——用 `conn.unsafe_execute_batch` 不可用则手工：BEGIN;每条;COMMIT，失败则 `conn.execute("ROLLBACK", [])` 后上抛。热备条件扩为 `user_version < SCHEMA_VERSION` 且有表 → `.bak-pre1` 仍先于一切写入。
- `migrate_for_test(conn, &[(&str, &str)])`（`#[cfg(test)]`）：注入迁移列表复用主实现。
- 新测试（红先行）：
  1. `migration_failure_leaves_no_partial_state`：v1 库上注入 `("2", "CREATE TABLE t1(a); THIS IS BROKEN;")` → 上抛 Err；断言 `t1` 不存在、user_version 仍=1。
  2. `open_migrates_v1_db_to_v2_with_backup`：先用 SCHEMA_VERSION=1 的旧 SQL 手工建 v1 库（001 原文），再 `db::open` → user_version=2、leases/audit/resources 三表存在、`.bak-pre1` 生成。
- `002_p1.sql` 内容=上文三表+索引（更正版）。
- doctor：`EXPECTED_TABLES` 增 leases/audit/resources（共 8 表含 sqlite 内部除外）；检查名 `schema_v1`→`schema_current`，期望 `db::SCHEMA_VERSION`；**新增第 5 检查 `leases_live_count`**：未过期租约数（信息项恒 ok=true，detail=计数；doctor 仍零写入——READ_ONLY 兼容）。同步改 doctor 既有测试断言（checks.len() 4→5、检查名）。
**出口**：旧 35 项全绿 + 新 2 项 + doctor 适配，vrun 全绿、clippy 零警。

## 任务 P1-2：store/leases.rs——租约（INV05）
**钉死签名**：
```rust
pub struct Lease { pub gid: String, pub holder_id: String, pub expires_at: i64 }
pub fn acquire(conn, gid: &str, member_id: i64, holder_id: &str, ttl_ms: i64, clock: &dyn Clock) -> ApiResult<Lease>;
pub fn release(conn, gid: &str, member_id: i64, holder_id: &str, clock: &dyn Clock) -> ApiResult<()>;
pub fn held_by(conn, gid: &str, member_id: i64, clock: &dyn Clock) -> ApiResult<Option<Lease>>; // 仅未过期 Some
```
语义：acquire=行不存在 ∨ expires_at<=now ∨ holder 相同 → UPSERT 续租/接管返回 Ok；他人活跃 → `Err(LeaseHeld)`（409 可重试，**无 force 参数**——D3 无孤儿判尸，过期即接）。release=无行/已过期→幂等 Ok；holder 不符→LeaseHeld；匹配→删行 Ok。gid 不符（跨群）→ GroupNotFound。UPSERT 用 `INSERT ... ON CONFLICT(member_id) DO UPDATE`（单语句原子=INV05 并发安全）。
**测试**（store 层，MockClock）`inv05_lease_*` 前缀：首接 Ok；持有中同人重接=续租（expires_at 增大）；他人接→LeaseHeld；时钟推进过 TTL→他人直接接管成功且 holder 变；异 holder release→LeaseHeld；holder release 幂等二次 Ok；held_by 过期返 None。
**出口**：vrun 全绿（+7 项左右）。

## 任务 P1-3：watch 长轮询 + 租约 HTTP 面 + status 增强
**端点**（全部成员鉴权）：
- `POST /v1/groups/{g}/lease` body `{holder_id, ttl_ms?}` → 200 `{"expires_at":..}`（显式续租/接管；LeaseHeld→409）。
- `DELETE /v1/groups/{g}/lease`（头带 holder_id? 改用 body `{holder_id}` POST `/lease/release`——REST 从简：POST release）。
- `GET /v1/groups/{g}/watch?holder=<必填>&timeout=<秒,float,默认20,clamp 0.05..60>`：acquire(ttl=max(5000,timeout*2000))→LeaseHeld 直接 409；循环：`poll(ack=true)` 非空即回 `{"messages":[...]}`，否则 sleep 200ms（tokio）再查（**每轮独立 lock→drop，严禁跨 sleep 持锁**），到期回 `{"messages":[]}`。每轮 acquire 自续租。
- status 每成员增 `last_seen`（毫秒，可 null）与 `watching`（bool=held_by Some 且未过期，附 `watch_holder`）。
**测试**（HTTP，短 timeout 真 sleep 全程 <3s）：watch 空→timeout 秒级返回空数组；预置一消息→watch 立即返回该条且位点推进；同成员第二 holder 紧接 watch→409 lease_held；显式 lease acquire/release 往返；status.watching 反映持有与释放。
**出口**：vrun 全绿。实现者若发现 watch 与 MockClock 租约 TTL 交互有测试时钟问题：HTTP 层测试用默认 SystemClock（TTL 短，60s 语义交给 store 单测），记录之。

## 任务 P1-4：block 回执链（INV07）
**store/messages.rs 增**：
```rust
pub fn blocks_awaited_as_sender(conn, gid, member_id) -> ApiResult<Vec<(i64, Option<i64>)>>; // 我发的 level=2 未回执 [(id,to)]
pub fn blocks_pending_as_receiver(conn, gid, member_id) -> ApiResult<Vec<i64>>;               // 发给我的 level=2 我未回执（我发的除外）
```
谓词=INV02 三谓词纪律第四处？**不新增读路径**——两查询 WHERE 直接复刻三谓词形（评审要点：逐字一致）。
**status 响应增**（请求者视角）：顶层 `"awaiting_reply": [{"msg_id":..,"to":..}]`（我发的 block 未回）；每成员 `"pending_blocks":[...]`（该成员未回的 block id）。ack 后两侧即清（acked_at 单一事实源）。
**测试**：场景内联（见 P1-9）+ store 单测 `inv07_block_chain_closes_on_ack`：a→b block → as_sender(a)=[(id,Some(b))]、as_receiver(b)=[id]、receiver(a)=[] → b ack → 全空；broadcast block：as_sender 出 (id,None)，任一人 ack 即关（沿用全局 acked_at，DECISIONS 记一行）。
**出口**：vrun 全绿。

## 任务 P1-5：审计留痕（服务端全量）
**store/audit.rs**：`pub fn record(conn, gid, member_id: Option<i64>, action: &str, detail: &Value, clock) -> ApiResult<()>` + `pub fn list(conn, gid, limit: u32, before_id: Option<i64>) -> ApiResult<Vec<AuditRow>>`（id desc；limit 默认 50 clamp 1..=500；AuditRow Serialize）。
**写入点（http 层，action 钉死）**：`group_create` / `join` / `send`(detail={msg_id,to,level}) / `ack`(msg_id) / `lease_acquire`(holder,接管时 detail 加 `"took_over":true`) / `lease_release` / `resource_register` / `resource_release` / `setting_change`(P1-7 接)。**poll/watch/续租心跳不写**（噪音，DECISIONS 记理由）。detail 内禁含消息全文（body 不入 audit，防泄漏+防膨胀），只 msg_id。
**端点**：`GET /v1/groups/{g}/audit?limit=&before=`（成员鉴权）→ `{"audit":[...]}`。
**测试**：join+send+ack 后 audit 表行数与 action 序列精确匹配（asc 查询）；audit 端点鉴权 401；before 分页；detail 不含 body 明文断言。
**出口**：vrun 全绿。

## 任务 P1-6：资源登记（INV06）
**error.rs 增**：`Forbidden`("forbidden",403)、`ResourceNotFound`("resource_not_found",404)。
**store/resources.rs**：`register(conn, gid, member_id, rtype, rvalue, note: Option<&str>, clock) -> ApiResult<Resource>`（同 gid+rtype+rvalue 存在 released_at IS NULL → `Err(SlotTaken)`；rtype/rvalue 非空断言 bad_request）；`release(conn, gid, id, member_id, clock)`（不存在/已释放→ResourceNotFound；非登记人→Forbidden；成功置 released_at）；`list(conn, gid)`（active only）。
**端点**：`POST /v1/groups/{g}/locks` `{type,value,note?}`→200 Resource；`GET .../locks`→`{"resources":[...]}`；`POST .../locks/{id}/release`→`{}`。
**测试** `inv06_*`：a 登记 `{"type":"device","value":"macbook-01"}` Ok；b 同值冲突 409 slot_taken；b 不同值 Ok；a release→b 登记同值 Ok；非 owner release→403；释放后再冲突→不再拒。
**出口**：vrun 全绿。

## 任务 P1-7：限额可改 + send 动态限额
**核查先行**：messages::send 当前限额来源——若硬编码，改为每次 `setting_i64(conn,"rate_limit_per_min"/"message_max_bytes")`（缺键回退默认 60/65536，终审 Minor⑪）。
**端点**：`PATCH /v1/groups/{g}/settings` body `{"rate_limit_per_min"?:1..=10000, "message_max_bytes"?:1024..=1048576}`（任一越界→bad_request；空 body→bad_request；UPDATE settings + audit `setting_change` detail 含旧新值；响应回完整生效限额 `{...}`）。PATCH 路由=axum `MethodPatch`。P1 不限定改动人（任何成员可改，audit 留痕），收紧策略留 P2——DECISIONS 记。
**测试**：PATCH rate=2 → 同人第 3 条 send 429、第 2 条 Ok；PATCH bytes=1024→ 1025 字节 body 400；越界 PATCH 400 且原值不变；audit 含 setting_change。
**出口**：vrun 全绿。

## 任务 P1-8：镜像 CLI `post send` + 错误码收尾
**依赖**：`ureq` 提升为正式依赖（DECISIONS：HTTP 客户端零新增——用既有版本；ureq 2 json feature）。
**CLI**：`mhpigeon post send --url <base> --group <gid> --member <id> --secret <s> --body <text> [--to <id>] [--level <0|1|2>]`：成功（200）→ 追加 cwd 相对 `.mhpigeon/mirror-<gid>.md` 一行（格式钉死：`- ts=<server返回created_at或client now_ms> from=<member_id> to=<to|all> level=<n> body=<原文单行>`，目录不存在自动建），exit 0；失败（网络/非 2xx）→ **不写镜像**，stderr 打印补行命令（`mhpigeon post record-failure --group ... --body ...` 原文可复制），exit 1。`post record-failure` 子命令：写镜像行尾附 ` SEND-FAILED` 标记（人工补录口）。
**错误码收尾**：`docs/error-codes.md` 全表（含 P1 新增 bad_request/forbidden/resource_not_found/lease_held 用法与重试建议列）+ 测试 `all_error_variants_match_docs_table`：error.rs 全 14 变体 code()/status() 与测试内表逐项相等。
**测试**：CLI e2e（CARGO_BIN_EXE + TestApp URL + `current_dir(tempdir)`）：真发成功→mirror 文件含钉死格式行；URL 指死端口→exit 1 + stderr 含 `record-failure`；record-failure 写行含标记。
**出口**：vrun 全绿。

## 任务 P1-9：P1 场景剧本 + 文档收口 + tag
**`tests/scenarios/p1_discipline.rs`**（TestApp，SystemClock 默认，短 timeout；断言不许弱化）完整剧本：
1. 建群三成员；a 显式 acquire lease(h1)→b 无涉；a 第二 holder watch→409。
2. a watch(timeout 0.3) 空手回；预置消息后 watch 即时收+位点推进。
3. a→b block：status.a 见 awaiting_reply 含 id、members[b].pending_blocks 含 id；b ack 后两侧清空。
4. b 登记资源 device/mac-01；a 冲突 409；b release 后 a 登记成功。
5. PATCH rate=2：c 连发第 3 条 429；PATCH 越界 400；audit 顺序含 setting_change/send/ack/resource_* 关键 action。
6. GET audit desc：limit=2 分页两轮不重不漏；detail 无 body 明文。
7. status：全员 last_seen 非 null、watching 状态与释放一致。
**文档**：INVARIANTS.md 增 INV05/06/07（↔守护测试映射）；CHANGELOG `[0.2.0-p1]`；README API 表补 watch/lease/locks/audit/settings 行 + error-codes.md 链接；DECISIONS 收口本阶段全部决策（watch 不审计/audit 无正文/限额不限制改动人/ureq 转正 等）。
**出口动作（控制者本人执行）**：vrun 全绿复跑 → clippy 零警 → `cargo run -- doctor --db <v1旧库>` 迁移演练留 VM → commit → tag `v0.2.0-p1` → 微信验收报告。

## 排期与派发
P1-1 → P1-2 →（P1-3、P1-4 并行不可：同文件 status 冲突，串行）→ P1-5 → P1-6 → P1-7 → P1-8 → P1-9。每任务：新实现者 subagent（任务书=本文件对应节全文+全局纪律+P0 教训附录：forget/ConstraintViolation/ureq features/with_extension 坑）→ 控制者亲审 diff + vrun 复核。P1-4/P1-6 与 status/routes 交叠文件多，串行执行禁并行派发。
