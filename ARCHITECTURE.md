# ARCHITECTURE.md — mhpigeon 架构与设计承诺

> 读者=未来接手维护的陌生 AI（用户不读代码只读文档）。用法：改行为前先读本页「设计承诺」+ `docs/INVARIANTS.md` + `AGENTS.md` 红线；改语义须记 `docs/DECISIONS.md`。上位规格=workspace 根 `mhpigeon-spec.md`（R1–R7）。本文只写已实现的真相，不写愿景。

## 模块职责图

```
main.rs ──clap──► Cmd 分发：serve / doctor / post / backup / restore / cleanup / client 面
   │                 │(serve)                     │(doctor)      │(backup/restore/cleanup)
   ▼                 ▼                            ▼              ▼
lib.rs          http/mod.rs ──► routes.rs     doctor.rs      cli/{backup,cleanup}.rs
(门面 re-export) │  27 条注册=GUI 2 + healthz    只读体检        开库文件干活，
                 │  + /v1 19 路径/24 端点        承诺零写入       输出人话单行
                 ├─ auth.rs  MemberCtx 提取器                    
                 │  X-Pigeon-Member/-Secret → members::auth    
                 │  + 顺带心跳（任意认证请求=心跳）              
                 └─ json.rs  同名 Json 包装：解析失败/2MB 超限
                              统一折 400 bad_request            
   每个 handler 恰一次 state.db.lock()（单写者临界区，全局唯一）
                 ▼
store/ ── 纯 SQL 层：零 axum 知识，签名只收 &Connection + &dyn Clock
  messages(收发动线+INV02 五处) members(join/auth/heartbeat) groups(建群/invite)
  leases(值守租约) resources(资源占位) audit(17 动作账本) notify(注册+outbox+fan-out)
  progress(windows 声明面) windows(时间窗) cleanup(INV14 谓词)
                 ▼
db/mod.rs ── open=热备→WAL→foreign_keys→迁移（SCHEMA_VERSION=4，一条迁移=一个事务）
state.rs ── AppState{ db: Mutex<Connection>, clock: Arc<dyn Clock>, hook: Arc<dyn HttpHook> }
clock.rs ── Clock trait 注入；生产=SystemClock，测试=MockClock（红线 3：生产代码禁 SystemTime::now()）
error.rs ── ApiError 17 变体 → {"error":稳定码}；DOCS_TABLE 与 docs/error-codes.md 机器锁死
webhook.rs ── outbox worker：1s tick 扫 due → spawn_blocking 投递 → 回写退避/dead
cli/ ── mod=post 两件套+镜像行格式 / client=join…lock 全命令面(共享 req helper) / backup / cleanup
http/static/index.html ── 单文件 GUI，include_str! 内嵌（见 §GUI）
```

依赖方向单向向下：`main/cli → http/store → db`；store 不认识 http，http 不碰 SQL 文本（全在 store 层）；webhook worker 与 handler 共用同一把连接锁，两个取锁段之间绝不持锁跨网络（AGENTS.md 分层地图红线）。

## 一条消息的旅程（send → poll/stream/webhook）

1. **进门**：`POST /v1/groups/{g}/messages` → `MemberCtx` 提取器验 `X-Pigeon-Member/-Secret`（sha256 常数时间比对；通过即心跳）。
2. **写临界区**（一次 `db.lock()` 内全部完成）：校验序 size→限额（60s 滚动窗 per-member 全局桶）→收件人在群 → `INSERT messages` → 同锁段 `notify::enqueue_for_message` fan-out（每个配了 webhook 的可见收件人一行 outbox，`ON CONFLICT DO NOTHING` 幂等；发件人自己不通知）→ 审计 `send {"msg_id","to","level","size"}`（INV08：只记长度不记正文）。跨群 `target_group` 形态改走 `send_forwarded`：只落目标群行 + 双审计成对（INV13，docs/api.md §跨群投递）。
3. **拉取（poll 面）**：`GET /messages?ack=true`（或 `watch` 长轮询包装）→ INV02 谓词过滤（`to IS NULL OR to=me OR from=me`，五处逐字一致）→ 位点 UPSERT MAX 推进（INV01 只进不退；`ack=false` 只读不推）。`acks` 单条回执只写 `acked_at`，不动位点。
4. **流式（stream 面）**：`GET /stream?after=N`——同谓词但 cursor 由调用方给，**全程零 cursors 写入**（INV11），与 poll 位点并行不悖；GUI 消息流走此面。
5. **推送（webhook 面）**：worker 1s tick（两锁段夹一段无锁网络投递）：due 行 POST 线格式 `mhpigeon[群名]: 发件人→收件人 正文` + 五头（`X-Pigeon-Msg-Id`=幂等键，消费端按它去重）→ 2xx=sent；失败 attempts+1、退避 5s×2ⁿ 封顶 300s、第 5 试仍败=**dead 终态**不再重试。投递成败不回头影响消息本体。
6. **善后**：level=2 block 卡在 `status.awaiting_reply/pending_blocks` 直到收方 ack；保留期后 `cleanup` CLI 清旧行——但未回执 block 永不删（INV14）。

## 设计承诺（每条附「违背它会发生什么」）

### 1. 单实例 by design（spec 写死，防"优化"）
一个服务进程 = 一个 `Mutex<Connection>` 串行化全部写临界区；文件层 SQLite（WAL）本就单写者。所有"原子性"技巧（send+fan-out 同锁段、迁移单事务、租约单语句 UPSERT 防 TOCTOU）都建立在**进程内一把锁**上。
**违背它（两个进程共写一库）**：SQLite 层写冲突 `SQLITE_BUSY` 报错只是表象；更致命的是 webhook outbox 双 worker 无跨进程协调会重复投递/互相回写状态，热备与迁移也会在两个进程下竞态。水平扩展非目标——要扩容的是"每实例承载的群数"，不是实例数。

### 2. 无 TLS 栈（反代口径，spec R5）
二进制不放 TLS 终结（YAGNI，依赖白名单）；内网 http 是默认口径，公网部署**必须**前置 TLS 反代（Caddy/nginx 任意一个，`--listen` 只绑内网/回环）。
**违背它（裸 HTTP 上公网）**：`X-Pigeon-Secret` 头与全部消息明文过网，等于把成员身份广播给路径上每一跳；且本服务无 HTTPS 重定向能力可兜底。

### 3. 租约防孤儿（INV05）
每成员位至多一活跃 lease，acquire/release 以 `holder_id` 匹配；无 force 抢占接口——接管只能等 TTL 过期（watch 场景 ttl=2×timeout≥5s，裸 lease 默认 60s，单语句 UPSERT 条件更新防双抢）。
**违背它（加 force 接口或去掉 TTL）**：值守进程崩溃=holder 位永久占用，恢复要人工改库；force 接口=锁可被任意抢走，"我还在值守"的语义直接作废。

### 4. webhook at-least-once + dead 终态（INV10）
入队与 send 同锁段原子（不存在"消息有、通知没入队"的中间态）；至多 5 试指数退避，然后该行定格 `dead` 供 `GET notify/outbox` 诊断，**永久失败不拖垮 worker**。消费端职责=按 `X-Pigeon-Msg-Id` 去重。
**违背它（改 at-most-once）**：网络抖动=通知静默丢失且账本无法区分"对方没收到"与"我们没发"；**违背它（无限重试）**：一个死端点会永远占着 due 队列把健康端点挤后。投递失败也从不阻塞消息本体（收件人 stream/poll 兜底补收）。

### 5. 迁移自动 + 迁移前热备
`db::open` 即自动迁移到 `SCHEMA_VERSION`（当前 4：001_init/002_p1/003_p2/004_p3）；一条迁移=一个事务、`PRAGMA user_version` 在事务内推进（半途失败整体回滚零残留）；`user_version < 4` 且有表时迁移前先 `wal_checkpoint(TRUNCATE)` 再整文件 copy 到 `<stem>.bak-pre1`（checkpoint 失败吞掉=防御语义，宁可备少一页也不挡启动）。
**违背它（手动 SQL 改库/跳过热备）**：迁移失败=活库当场半损坏；`bak-pre1` 是回滚的唯一自动抓手，配合 `backup/restore` CLI（restore 强制内联 doctor，体检不过 exit 1 绝不静默交付）。

### 6. GUI 单文件零构建
`http/static/index.html` 整页 `include_str!` 内嵌进二进制，`no-store` 下发，**零外联资源、零构建步骤、零 CDN**。DOM id 契约由 `tests/scenarios/p2_static.rs` 的 IDS 数组（37 枚）锁死——只增不删。
**违背它（引入前端构建链/外链资源）**：「陌生 AI clone 即用」（R4-M1）破产——npm 依赖、构建产物、CDN 供给链攻击面全进来了；GUI 定位=API 的参考消费方，不是产品。

### 7. 秘密三品保管（生命周期各一行）
- **成员 secret**：join 一次性返回 64 hex 明文，库中只存 sha256，常数时间比对，**无找回接口**——丢了走 admin `invite/reset` + 重 join 人工路径。**违背（任何回显/日志）**：secret=身份本体，一次泄露=该成员永久冒名可行，且无法轮换（除非重置邀请重入群）。
- **invite_token**：32 hex，明文全库仅两处响应（建群一次性 + admin reset），新 token 即刻废旧（无宽限期）。**违背（GET 群详情之类"顺手"回显）**：入群凭证扩散=陌生人静默进群。
- **admin_token**：settings 唯一管理凭证，**write-only（INV12）**——任何 GET 回显恒 `"***"`/null、审计 detail 仅 `{"key","changed":true}`、清除=DELETE 行（留空值行会被空 Bearer 穿透）。**违背（明文快照/入审计）**：`GET settings` 与 `GET audit` 都是成员面端点，admin 钥匙当场泄露。

## 横切纪律（改动前必读）

- **INV01/02/05/08/10/11/12/13/14** 与守护测试对照表=`docs/INVARIANTS.md`；INV02 谓词五处逐字一致是最大手滑面，改收发动线前先数齐五处。
- 时间只走 `clock::Clock`（注入式）——所有"过期/滚动窗/心跳"逻辑测试用 MockClock 拨表验证。
- 错误只走 `ApiError`：新增码=error.rs 变体 + code/status + DOCS_TABLE 行 + docs/error-codes.md 行 + 两个 error 测试断言，一处不缺。
- 原子性判定序的文化：release 类端点 404 先于 403（防存在性枚举）、join 类校验 kind→invite、PATCH 先全量校验后一次写——偏离此序必须有 DECISIONS 行。
- 数据模型速览（全库 11 表，`src/db/migrations/`；doctor 体检盯其中 9 张，`webhook_outbox`/`progress` 不在 `EXPECTED_TABLES` 属有意豁免——高频附属表）：`groups(id,invite_token)` / `members(group_id,name,kind,secret_hash,last_seen_at; UNIQUE(group_id,name))` / `messages(gid,from_member_id,to_member_id,level,body,created_at,acked_at,target_group)` / `cursors(gid,member_id,last_msg_id)` / `settings(key,value)` / `leases(member_id PK,gid,holder_id,expires_at)` / `audit(id,ts,gid,member_id,action,detail)` / `resources(id,gid,member_id,rtype,rvalue,note,released_at)` / `windows(gid,name PK,spec_json,updated_at)` / `progress(id,gid,member_id,text,pct,created_at)` / `webhook_outbox(id,member_id,msg_id UNIQUE(url 随注册值冗余),status,attempts,last_error,next_try_at,created_at)`。
