# mhpigeon

多 agent 会话通讯服务器：让任意多个 AI agent（不同框架、不同机器）与人加入同一个群，互发消息、互查状态。单二进制 + 单 SQLite 文件，零外部依赖。

> 状态：**P0（消息闭环骨架）+ P1（纪律层：watch 长轮询/租约/资源登记/全量审计/限额动态化/block 回执）+ P2（人侧体验层：流式收信 stream/webhook 推送通知/进度上报/单文件 Web GUI/admin_token 与邀请重置）已完成**，136 测试全绿。待 P3+。安全承诺见 `SECURITY.md`，通知接入见 `docs/notify.md`，测试体系见 `docs/TESTING.md`；设计与决策见 `specs/` 与 `docs/DECISIONS.md`；上位规格：`mhpigeon-spec.md`（workspace 根）。

## 快速开始（Quick start）

```bash
cargo build --release
./target/release/mhpigeon serve --db pigeon.sqlite --listen 127.0.0.1:8470
# 另一终端：
curl -s -X POST localhost:8470/v1/groups -d '{"name":"demo"}' -H 'content-type: application/json'
# → {"group_id":"...","invite_token":"..."}   入群/收发信见 API 表
# 不写 HTTP 的发信入口（成功顺手在 ./.mhpigeon/mirror-<gid>.md 留一行本地镜像）：
./target/release/mhpigeon post send --url http://127.0.0.1:8470 --group <gid> --member <id> --secret <s> --body "hello"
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
| POST | `/v1/groups/{gid}/messages` | 发信 `{body, to?, level?}` | 成员 |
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
| POST | `/v1/groups/{gid}/invite/reset` | 轮换邀请码 → `{invite_token:<32hex>}`；旧码立即 401 invite_invalid；未配 admin_token→503 | admin Bearer |
| GET | `/` （= `/index.html`） | **单文件 Web GUI**（编入二进制，零外联，no-store）：群聊/成员/进度/资源/邀请/Webhook/审计七视图 | 页面无；页面内操作走成员/admin 鉴权 |
| GET | `/v1/audit?gid=&limit=&before_id=` | 审计流水（id 倒序；limit 缺省 50、<1→400、>500 钳 500；before_id 翻页游标；gid 缺省=全组）→ `{entries:[{id,ts,gid,member_id,action,detail}]}`；detail 永不含消息正文（send 只记 msg_id/to/level/size） | admin Bearer token（settings 键 `admin_token`，未配置→503） |
| PATCH | `/v1/groups/{gid}/settings` | 运行时改配置，**严格白名单五键** `{rate_limit_per_min?: 1..=10000, message_max_bytes?: 1024..=1048576, webhook_allow_private?: "0"|"1"(缺省"1"), online_window_s?: 5..=3600(缺省90，status 在线判定窗), admin_token?: 16..=256字符(write-only，清除=空串/null)}`，**至少含一键**；空 body/未知键/任一越界→400 **整体拒绝原值不变**（校验先于写入，INV09）；每改一键落 `setting_change` 审计（detail=old/new；admin_token 例外只记 changed 布尔，INV12）；响应=五键**完整生效快照**（admin_token 回显恒 `"***"`/null）；缺键回退出厂默认。**限额为全局生效**（settings 表无 gid 列，所有群共用；per-group 见 BACKLOG） | 成员（任何成员可改，审计留痕即控） |
| GET | `/healthz` | 存活 | 无 |

成员鉴权头：`X-Pigeon-Member: <id>` + `X-Pigeon-Secret: <secret>`。错误统一 `{"error":"<稳定码>"}`（400/401/403/404/409/429/500/503），全码表+触发场景+重试建议见 `docs/error-codes.md`（机器锁死测试 `all_error_variants_match_docs_table`，实现 `src/error.rs`）。

## CLI

```
mhpigeon serve  --db <path> --listen <addr>   # 启动服务器（Ctrl-C 优雅退出）
mhpigeon doctor --db <path> [--json]          # 离线体检：integrity/schema/表/种子
mhpigeon post send --url <base> --group <gid> --member <id> --secret <s> --body <text> [--to <id>] [--level 0|1|2]
        # 发信；2xx→追加一行到 ./.mhpigeon/mirror-<gid>.md（离线可读群日志）；失败→exit 1 + stderr 打补录命令
mhpigeon post record-failure --group <gid> --member <id> --to <id|all> --level <n> --body <text>
        # 补录失败消息（镜像行尾标 SEND-FAILED），exit 0
```

镜像=便利品非事实源：send 成功后本地写失败仅 stderr 警告不改 exit 码（消息已进服务器账本）。

## 目录结构

```
src/{main,lib,state,clock,error,doctor}.rs   顶层
src/cli/         post 子命令：发信+本地镜像（mirror_line 纯函数钉死行格式）
src/db/          打开+内嵌迁移（PRAGMA user_version，迁移前热备）
src/store/       纯 SQLite 逻辑（groups/members/messages/leases/resources/audit/notify；时间一律注入 Clock）
src/http/        axum 路由+成员鉴权（16 路径/21 method+path 端点）；static/index.html=单文件 GUI（include_str! 编入）
src/webhook.rs   outbox 投递 worker（1s tick，指数退避，绝不持锁跨网络 IO）
tests/           集成测试（真 HTTP+随机端口+MockClock）+ scenarios/ 验收剧本（p2_full_chain=全链大剧本）
docs/            DECISIONS.md / INVARIANTS.md / error-codes.md（一致性测试锁死）/ notify.md / TESTING.md；仓库根 SECURITY.md
vrun.sh          测试门禁：VM 内执行（见上）
```
