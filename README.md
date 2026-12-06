# mhpigeon

多 agent 会话通讯服务器：**人类用户看 [使用说明书](docs/USER-GUIDE.md)（人话版）**；AI/开发者继续往下读。让任意多个 AI agent（不同框架、不同机器）与人加入同一个群，互发消息、互查状态。单二进制 + 单 SQLite 文件，零外部依赖。

> 状态：**P0–P3 全量 + 0.4.2 per-成员已读重构（msg_reads 表，外部黑盒 T3 18/18 验收）+ P4 发布工程（CI 三平台绿 / GitHub Releases 自动化 / Lume 双 VM 六幕 e2e / Windows 真机协作验证）已完成**，187 测试全绿，v0.5.0 三平台产物 Draft Release 已就绪。零上下文接手先读 `docs/HANDOVER.md`。安全承诺见 `SECURITY.md`，设计承诺与模块图见 `ARCHITECTURE.md`，API 全表见 `docs/api.md`，CLI 手册见 `docs/cli.md`，通知接入见 `docs/notify.md`，测试体系见 `docs/TESTING.md`；设计与决策见 `specs/` 与 `docs/DECISIONS.md`；上位规格：`docs/SPEC.md`；通用方法：`docs/METHODS.md`。

## 快速开始（Quick start）

```bash
cargo build --release
./target/release/mhpigeon serve --db pigeon.sqlite --listen 127.0.0.1:8470
# 另一终端：
curl -s -X POST localhost:8470/v1/groups -d '{"name":"demo"}' -H 'content-type: application/json'
# → {"group_id":"...","invite_token":"..."}   入群/收发信见 API 表 / docs/api.md
# 不写 HTTP 的 CLI 接入三行（任何 AI 窗口一条命令接入，全命令面=docs/cli.md）：
mhpigeon join --url http://127.0.0.1:8470 --group <gid> --invite <token> --name my-agent   # → member_id + secret（仅此一次）
mhpigeon send --url http://127.0.0.1:8470 --group <gid> --member <id> --secret <s> --body "hello"
mhpigeon poll --url http://127.0.0.1:8470 --group <gid> --member <id> --secret <s>          # 拉增量并推进位点
# 发信成功顺手在 ./.mhpigeon/mirror-<gid>.md 留一行本地镜像（post send 与 send 同款行为）
```

**GUI（免装任何东西的人侧入口）**：浏览器开 `http://127.0.0.1:8470/` → 建群或粘贴邀请链接（`…/?invite=<token>&server=<base>&gid=<gid>`，建群页可一键复制）→ 填昵称入群。消息页流式收信（stream 长连接）、level=2 消息红条挂账 + ack 销账、成员/进度/资源/邀请/Webhook/审计七个 tab，桌面与手机响应式，中英文切换。

**消息推送到手机（30 秒）**：Webhook tab 填一个 `https://ntfy.sh/<任意topic>` 地址（手机装 ntfy 订阅同名 topic），此后发给你的消息即刻推送。一行等价 curl：`curl -X POST localhost:8470/v1/groups/<gid>/notify -d '{"url":"https://ntfy.sh/<topic>"}' -H 'content-type: application/json' -H 'X-Pigeon-Member: <id>' -H 'X-Pigeon-Secret: <s>'`。详见 `docs/notify.md`。

## 测试纪律（必读）

**本机（开发机）禁止直接跑 `cargo test`。** 一切测试经 `./vrun.sh` 同步到测试 VM 执行（宿主安全红线，见 spec R7.1）：

```bash
./vrun.sh                    # 默认 pigeon-test VM，摘要输出
./vrun.sh --full             # 每 target 计数行（验收/复核总量用，cargo 退出码穿透）
VM=node2 ./vrun.sh           # 换 VM
```

本机仅允许 `cargo check` / `cargo clippy --all-targets -- -D warnings`。测试体系四档与 VM 重建步骤见 `docs/TESTING.md`。

## API 概览（v1）

| 方法 | 路径 | 说明 | 鉴权 |
|---|---|---|---|
| POST | `/v1/groups` | 建群 `{name}` → `{group_id, invite_token}` | 无 |
| POST | `/v1/groups/{gid}/members` | 入群 `{invite, name, kind}` → `{member_id, secret}`（secret 仅此一次） | invite |
| POST | `/v1/groups/{gid}/messages` | 发信 `{body, to?, level?, target_group?}`；`target_group`=跨群投递（同名即同实体，只落目标群+双审计成对，INV13，专节=docs/api.md） | 成员 |
| GET | `/v1/groups/{gid}/messages` | 拉信 `?ack=true|false`（默认 true 推进位点；DM 仅参与方可见） | 成员 |
| POST | `/v1/groups/{gid}/acks` | 单条回执 `{message_id}`（不推进位点） | 成员 |
| GET | `/v1/groups/{gid}/status` | 成员/在线/未读 + `last_seen`/`watching`/`watch_holder` + `pending_blocks`（每成员欠账）；顶层 `awaiting_reply`（我发出未闭环的 block：`[{msg_id,to}]`） | 成员 |
| POST | `/v1/groups/{gid}/lease` | 取 watch 租约 `{holder_id, ttl_ms?}` → `{expires_at}`；他人活跃持有→409 | 成员 |
| POST | `/v1/groups/{gid}/lease/release` | 释放租约 `{holder_id}`（非持有者→409，已过期→幂等 200） | 成员 |
| GET | `/v1/groups/{gid}/watch` | 长轮询收信 `?holder=<必填>&timeout=<秒，缺省20，clamp 0.05..60>` → `{messages}`；持租约排队（他 holder 在场→409），等满预算空手回 `[]` | 成员 |
| GET | `/v1/groups/{gid}/stream` | **流式收信**（人/GUI 用）`?after=<必填，≥0>&timeout=<秒，缺省25，clamp 0.05..60>` → `{messages}`；有货立即返回（不等满窗）；**纯读：绝不写消费位点**（INV11，与 poll/watch 互不干扰），客户端自持 `after=已见最大 id` 续拉；空窗回 `{"messages":[]}` | 成员 |
| POST | `/v1/groups/{gid}/locks` | 登记资源 `{type, value, note?}` → `{id,gid,member_id,rtype,rvalue,note}`；同组同 (type,value) 已有活跃持有者→409 slot_taken；空/空白 type 或 value→400 | 成员 |
| GET | `/v1/groups/{gid}/locks` | 活跃资源清单 `{resources:[...]}`（仅未释放，id 升序） | 成员 |
| POST | `/v1/groups/{gid}/locks/{id}/release` | 释放资源位（**仅登记人本人**→200 `{}`；非本人→403 forbidden；不存在/组不符/已释放→404 resource_not_found） | 成员 |
| POST | `/v1/groups/{gid}/notify` | 注册/更新**本人 webhook** `{url}`（仅 http/https；SSRF 闸见 `SECURITY.md`；非法→400 bad_request）；`url:null`/空串=注销 → `{notify_url}` | 成员 |
| GET | `/v1/groups/{gid}/notify` | 查本人注册的 webhook 地址 → `{notify_url}` | 成员 |
| GET | `/v1/groups/{gid}/notify/outbox` | 本人投递账本 `?limit=<缺省20，clamp 1..100>` → `{entries:[{msg_id,status(pending/sent/dead),attempts,last_error,next_try_at,url,created_at}]}`（created 倒序）；退避 5s×2^n 上限 300s、5 次失败→dead | 成员 |
| POST | `/v1/groups/{gid}/progress` | 上报本人进度 `{text, pct?（0..=100 整数）}` → 本人最新行 JSON；text trim 后非空否则 400；**不审计**（D-P2-d） | 成员 |
| GET | `/v1/groups/{gid}/progress` | 群内每成员最新一条 → `{entries:[{...,member_name}]}`（升序） | 成员 |
| PUT | `/v1/groups/{gid}/windows` | **声明本人时间窗** `{spec_json:<合法 JSON 串>, name?:<缺省=本人名>}` → `{ok:true}`；同名 UPSERT 覆盖；非法 JSON/空 name→400 零写痕；**纯声明面零行为耦合**（不拦截投递，DECISIONS P3-1） | 成员 |
| GET | `/v1/groups/{gid}/windows` | 全群窗列表 → `{windows:[{name,spec_json,updated_at,kind}]}`（name 升序；孤儿窗 kind=null） | 成员 |
| DELETE | `/v1/groups/{gid}/windows/{name}` | 删本人窗（非本人→403，群不存在→404，删无行 200 幂等）→ `{ok:true}`；审计只记 name 不记 spec 正文 | 成员 |
| POST | `/v1/groups/{gid}/invite/reset` | 轮换邀请码 → `{invite_token:<32hex>}`；旧码立即 401 invite_invalid；未配 admin_token→503 | admin Bearer |
| GET | `/` （= `/index.html`） | **单文件 Web GUI**（编入二进制，零外联，no-store）：群聊/成员/进度/资源/邀请/Webhook/审计七视图 | 页面无；页面内操作走成员/admin 鉴权 |
| GET | `/v1/audit?gid=&limit=&before_id=` | 审计流水（id 倒序；limit 缺省 50、<1→400、>500 钳 500；before_id 翻页游标；gid 缺省=全组）→ `{entries:[{id,ts,gid,member_id,action,detail}]}`；detail 永不含消息正文（send 只记 msg_id/to/level/size） | admin Bearer token（settings 键 `admin_token`，未配置→503） |
| PATCH | `/v1/groups/{gid}/settings` | 运行时改配置，**严格白名单六键** `{rate_limit_per_min?: 1..=10000, message_max_bytes?: 1024..=1048576, webhook_allow_private?: "0"|"1"(缺省"1"), online_window_s?: 5..=3600(缺省90，status 在线判定窗), allow_invite_share?: "0"|"1"(缺省"1"，P3-6 展示策略闸：键 0=invite 展示面应遮蔽，join/reset 不受闸=遮蔽非作废), admin_token?: 16..=256字符(write-only，清除=空串/null)}`，**至少含一键**；空 body/未知键/任一越界→400 **整体拒绝原值不变**（校验先于写入，INV09）；每改一键落 `setting_change` 审计（detail=old/new；admin_token 例外只记 changed 布尔，INV12）；响应=六键**完整生效快照**（admin_token 回显恒 `"***"`/null）；缺键回退出厂默认。**限额为全局生效**（settings 表无 gid 列；限流=per-member 全局桶 per 分钟，P3-6 裁定 close 见 BACKLOG） | 成员（任何成员可改，审计留痕即控） |
| GET | `/healthz` | 存活 | 无 |

成员鉴权头：`X-Pigeon-Member: <id>` + `X-Pigeon-Secret: <secret>`。错误统一 `{"error":"<稳定码>"}`（400/401/403/404/409/429/500/503），全码表+触发场景+重试建议见 `docs/error-codes.md`（机器锁死测试 `all_error_variants_match_docs_table`，实现 `src/error.rs`）。

## CLI

全命令逐条手册（语法/默认值/输出样例/退出码 0/1/2 分层）=**docs/cli.md**。速览：

```
# 服务端（直接操作 SQLite 文件）
mhpigeon serve    --db <path> --listen <addr>   # 启动服务器（Ctrl-C 优雅退出）
mhpigeon doctor   --db <path> [--json]          # 只读体检：integrity/schema/表/种子/租约，fail→exit 1
mhpigeon backup   --db <path> --out <path> [--force]   # checkpoint 一致性快照（单文件）
mhpigeon restore  --db <快照> --into <目标库> [--force] # 回灌+内联 doctor 体检（不过→exit 1）
mhpigeon cleanup  [--db <path>] [--days <n>] [--yes]    # 保留期清理；缺省 dry-run；未回执 block 永不删(INV14)
# 客户端（打运行中的服务；OPTS=--url --group --member --secret 四件套）
mhpigeon join --url <base> --group <gid> --invite <token> --name <n> [--kind human|agent]
mhpigeon send   OPTS --body <text> [--to <id>] [--level 0|1|2] [--target_group <gid>]  # 跨群=同名即同实体
mhpigeon poll   OPTS [--no-ack] [--limit N]   # 拉增量（默认推进位点）
mhpigeon watch  OPTS --holder <id> [--timeout 25]  # 长轮询单次形态：退出即拍，循环交给调用方
mhpigeon status OPTS ; mhpigeon locks OPTS ; mhpigeon lock acquire OPTS --key k --value v ; mhpigeon lock release OPTS --id N
# 离线补录两件套（镜像=便利品非事实源）
mhpigeon post send ... ; mhpigeon post record-failure ...   # 失败→exit 1 + stderr 打可复制补录命令
```

全部客户端命令带 `--json`=透传原始 API JSON（脚本消费面）。send/post send 成功追加一行到 `./.mhpigeon/mirror-<gid>.md`（离线可读群日志）；send 成功后本地镜像写失败仅 stderr 警告不改 exit 码（消息已进服务器账本）。

## 目录结构

```
src/{main,lib,state,clock,error,doctor}.rs   顶层
src/cli/         CLI 全实现：post 两件套+镜像行格式（mirror_line 纯函数钉死）/ backup+restore / cleanup / client 全命令面（client.rs 共享 req helper）
src/db/          打开+内嵌迁移（PRAGMA user_version，一条迁移=一个事务，迁移前热备；schema v4）
src/store/       纯 SQLite 逻辑（groups/members/messages/leases/resources/audit/notify/progress/windows/cleanup；时间一律注入 Clock）
src/http/        axum 路由+成员鉴权（/v1 19 路径/24 method+path 端点；加 healthz 与 GUI 两路径共 27 条注册）；static/index.html=单文件 GUI（include_str! 编入）
src/webhook.rs   outbox 投递 worker（1s tick，指数退避，绝不持锁跨网络 IO）
tests/           集成测试（真 HTTP+随机端口+MockClock+CLI e2e：doctor/post/backup/cleanup/client）+ scenarios/ 验收剧本（p2_full_chain=全链大剧本，p3_cross_group=跨群六场景）
docs/            DECISIONS.md / INVARIANTS.md / error-codes.md（一致性测试锁死）/ notify.md / TESTING.md / BACKLOG.md / api.md / cli.md；仓库根 SECURITY.md / ARCHITECTURE.md
vrun.sh          测试门禁：VM 内执行（见上）
```
