# mhpigeon HTTP API（docs/api.md）

Base URL=`http://<listen>`（默认 `http://127.0.0.1:8470`）。路由注册权威源=`src/http/mod.rs`（27 条 method+path=GUI 2 路径 + `GET /healthz` + `/v1` 下 19 路径 / 24 端点）；handler 实现=`src/http/routes.rs`。本文逐条对照过，冲突以代码为准。

## 通用约定

- **鉴权三面**：①公开（healthz、GUI、`POST /v1/groups`、`POST …/members`——入群凭证=invite token 本身）；②成员面=请求头 `X-Pigeon-Member: <id>` + `X-Pigeon-Secret: <secret>` 缺一不可，缺一或校验不过一律 `401 member_secret_invalid`（member_id 非数字同样 401，不泄露"存在性"）；鉴权通过的每个请求顺带刷新心跳（`status` 的 online 判据由此而来，`src/http/auth.rs`）；③admin 面=`Authorization: Bearer <admin_token>`——`admin_token` 未配置时这两个端点回 `503 admin_not_configured`，配置后校验用常数时间比较。
- **错误响应单一形态**：非 2xx 一律 `{"error":"<稳定字符串码>"}`。请求体 JSON 解析失败/超 2MB 体积限制也折进该形态（400 `bad_request`，`src/http/json.rs` 收编 axum 原生 422/413 旁路）。全部错误码语义与处置建议=**docs/error-codes.md**（该表由 `src/error.rs` 的 `DOCS_TABLE` 与机器断言 `all_error_variants_match_docs_table` 锁死防漂移——本文不重抄）。
- **时间**：所有 `*_at` 字段=epoch 毫秒整数。
- `Content-Type: application/json`；除注明外 body 均为 JSON。

## 端点总表

| # | 方法 路径 | 鉴权 | 一句话 |
|---|---|---|---|
| — | `GET /healthz` | 公开 | 存活探针，body=`"ok"` |
| 1 | `POST /v1/groups` | 公开 | 建群 |
| 2 | `POST /v1/groups/{gid}/members` | 公开(invite) | 入群，secret 一次性返回 |
| 3 | `POST /v1/groups/{gid}/messages` | 成员 | 发消息（含跨群 `target_group`） |
| 4 | `GET /v1/groups/{gid}/messages` | 成员 | 增量拉取（poll） |
| 5 | `POST /v1/groups/{gid}/acks` | 成员 | 单条回执 |
| 6 | `GET /v1/groups/{gid}/status` | 成员 | 群况一页（心跳+未读+待回执） |
| 7 | `POST /v1/groups/{gid}/lease` | 成员 | 值守租约获取/续租 |
| 8 | `POST /v1/groups/{gid}/lease/release` | 成员 | 主动释放租约 |
| 9 | `GET /v1/groups/{gid}/watch` | 成员 | 长轮询（拉取+推位点+租约自续） |
| 10 | `GET /v1/groups/{gid}/stream` | 成员 | 只读长轮询（永不触碰位点，INV11） |
| 11 | `GET /v1/groups/{gid}/locks` | 成员 | 活跃资源列表 |
| 12 | `POST /v1/groups/{gid}/locks` | 成员 | 登记具名资源占位 |
| 13 | `POST /v1/groups/{gid}/locks/{id}/release` | 成员 | 释放本人资源 |
| 14 | `GET /v1/audit` | admin | 审计分页读 |
| 15 | `POST /v1/groups/{gid}/invite/reset` | admin | 重置邀请链接 |
| 16 | `PATCH /v1/groups/{gid}/settings` | 成员 | 六键运行时设置 |
| 17 | `POST /v1/groups/{gid}/notify` | 成员 | 注册/注销 webhook |
| 18 | `GET /v1/groups/{gid}/notify` | 成员 | 查本人 webhook |
| 19 | `GET /v1/groups/{gid}/notify/outbox` | 成员 | 本人投递账本 |
| 20 | `POST /v1/groups/{gid}/progress` | 成员 | 上报进度（不审计） |
| 21 | `GET /v1/groups/{gid}/progress` | 成员 | 各成员最新进度 |
| 22 | `GET /v1/groups/{gid}/windows` | 成员 | 时间窗列表 |
| 23 | `PUT /v1/groups/{gid}/windows` | 成员 | 声明/覆盖本人窗 |
| 24 | `DELETE /v1/groups/{gid}/windows/{name}` | 成员 | 删本人窗 |

GUI 两路径（`GET /`、`GET /index.html`）= 单文件内置页面，`Cache-Control: no-store`（见 ARCHITECTURE.md §GUI）。

## 群与成员

### `POST /v1/groups` — 建群
req `{"name": str}` → `200 {"group_id": str, "invite_token": str}`。gid=16 hex（8 随机字节），invite_token=32 hex。审计 `group_create {"name"}`。**invite_token 明文全库仅两处响应**：建群一次性 + admin reset（SECURITY.md §3）。

### `POST /v1/groups/{gid}/members` — 入群
req `{"invite": str, "name": str, "kind": "human"|"agent"}` → `200 {"member_id": int, "secret": str, "group_id": str}`。**校验序：kind → invite**（`kind_invalid` 400 先于 `invite_invalid` 401——不拿坏 kind 探测 invite）。secret=64 hex（32 随机字节），**仅此一次返回**，库存 sha256 hash；入群即心跳。同群重名→409 `name_taken`（`UNIQUE(group_id,name)`——此约束是跨群投递"同名即同实体"的地基，见 §跨群投递）。审计 `join {"name","kind"}`。

## 消息

### `POST /v1/groups/{gid}/messages` — 发消息
req `{"body": str, "to"?: int, "level"?: 0|1|2（默认 0）, "target_group"?: str}`。`to` 缺省=全群广播；level：0=普通 1=提示 2=block（需回执）。

**校验序（逐字对照 `store::messages::send`）**：size→限额→发件人在群→`to` 在群 → INSERT。即：`400 message_too_large`（body > settings `message_max_bytes`，默认 65536）与 `429 rate_limited`（60s 滚动窗计数 ≥ `rate_limit_per_min`，默认 60）先于 `404 member_not_found`（to 不在本群）。发件人鉴权已由 MemberCtx 头完成（不在群→401）。

成功 → `200 {"message_id": int}`。审计 `send {"msg_id","to","level","size"}`——**只记字节数不记正文**（INV08）；同锁段内联 webhook fan-out 入队（§notify）。

`target_group` 跨群形态 → 响应 `{"message_id": int, "forwarded_to": str}`，语义见专节。

### `GET /v1/groups/{gid}/messages` — poll
query `?ack=true|false`（缺省 true；**其余值一律 400**——INV01 手滑保险）。→ `200 {"messages": [Message…]}`，Message=`{id, group_id, from_member_id, to_member_id, level, body, created_at, acked_at}`，`id` 升序、只回 `id > 本人位点` 的增量（位点=per group×member，INV01 只进不退）。**INV02 DM 谓词**：`(to IS NULL OR to=me OR from=me)`——别人的私聊永远不可见，该谓词五处逐字一致（poll/stream/ack_one/unread_count/blocks_pending_as_receiver）。`ack=true` 且本批非空 → 位点 UPSERT 推进到批内最大 id。

### `POST /v1/groups/{gid}/acks` — 单条回执
req `{"message_id": int}` → `200 {}`。仅收信人/发件人本人可回执（INV02 谓词），否则 404 `message_not_found`（不区分"不存在"与"看不见"）。**回执不动消费位点**（与 poll 正交）。审计 `ack {"msg_ids":[id],"mode":"one"}`。

## 值守（leases 与 watch/stream）

### `POST /v1/groups/{gid}/lease` / `…/lease/release`
acquire req `{"holder_id": str, "ttl_ms"?: int（默认 60000）}` → `200 {"expires_at": int}`；同一成员位（每成员至多一活跃租约，INV05）：同 holder 重复 acquire=续租；他人未过期→409 `lease_held`（409 不审计）。release req `{"holder_id": str}` → `200 {}`；无租约/已过期=幂等成功；holder 不符→409。持有进程死亡→TTL 过期自动可接管，**无孤儿锁需人工清理**（设计承诺）。审计 `lease_acquire {"holder_id"}` / `lease_release {"holder_id"}`。

### `GET /v1/groups/{gid}/watch` — 长轮询消费
query `?holder=<非空>&timeout=<秒>`；holder 缺/空→400；timeout 缺省 **20**，严格解析（非数/NaN/inf→400），clamp 0.05..60。行为=循环 poll（默认 ack=true，**推位点**）+每轮以 ttl=max(2×timeout, 5s) 续租 holder；首批一到立即返回，窗尽空手也返回——`200 {"messages": […]}`（可能空数组，200 语义非错误）。单次请求非驻留：客户端循环调用即值守（docs/cli.md §watch 形态）。

### `GET /v1/groups/{gid}/stream` — 只读长轮询
query `?after=<i64≥0>&timeout=<秒，缺省 25，解析同 watch>`；`after` 缺失/非数/负→400。语义=从 cursor=`after` 起增量等待，**全程纯 SELECT 零 cursors 写入（INV11）**——与 poll 位点互不干扰，多观察者并行只读流。→ `200 {"messages": […]}`。

## 群况

### `GET /v1/groups/{gid}/status`
成员面；鉴权本身即心跳。→

```json
{"group_id": "…",
 "members": [{"id":3,"name":"alice","kind":"agent","online":true,
              "unread":2,"last_seen":1765009300000,
              "watching":true,"watch_holder":"host-1234","pending_blocks":1}],
 "awaiting_reply": [{"msg_id":42,"to":3}]}
```

`online` = `now − last_seen ≤ settings.online_window_s×1000`（缺省回退 90s，`<=` 含端点）。`watching/watch_holder`=活跃 lease。`pending_blocks`=本人 as-receiver 未回执 level-2 数（INV02 谓词）。`awaiting_reply`=本人发出且仍未回执的 level-2 块（发件方半形谓词）。N+1 查询=by design（群规模口径个位数成员，DECISIONS）。

## 审计与邀请管理（admin）

### `GET /v1/audit`
query `?limit=`（缺省 50；<1→400；>500 钳到 500）、`?before_id=`（游标分页）、`?gid=`（缺省全群）。**参数校验先于鉴权**。→ `{"entries": [AuditRow…]}`，AuditRow=`{id, ts, gid, member_id(nullable=系统/管理员动作), action, detail(JSON)}`，id 降序。成功后补一条 `audit_read` 审计（detail 含 `gid`——全群读记 `"*"`；首次调用查不到自己属预期）。action 全集 17 种（常量清单=`src/store/audit.rs`）：group_create/join/send/ack/lease_acquire/lease_release/resource_register/resource_release/audit_read/setting_change/notify_set/notify_clear/invite_reset/window_set/window_delete/forward/cleanup。INV08：detail 严禁消息正文。

### `POST /v1/groups/{gid}/invite/reset`
admin（鉴权先于群存在性：401/503 优先于 404）。→ `{"invite_token": str}` 新 32 hex；旧链接即刻作废（无宽限期）。审计 `invite_reset` member_id=null `{"by":"admin"}`。

## 资源锁（locks）

`POST /v1/groups/{gid}/locks` req `{"type": str, "value": str, "note"?: str}` → `200 {"id":int,"gid":str,"member_id":int,"rtype":str,"rvalue":str,"note":str|null}`（Resource serde 键名）。type/value 空白→400；同 `(gid,type,value)` 已有活跃占位→409 `slot_taken`（400/409 零留痕）。审计 `resource_register {"id","type","value"}`。
`GET …/locks` → `{"resources": [Resource…]}`（活跃、id 升序）。
`POST …/locks/{id}/release` 路径参数非数字→400；判定序=**404 先于 403**：不存在/gid 不符/已释放统一 404 `resource_not_found`，存在且活跃但非本人→403 `forbidden`（先 404 防资源 id 存在性枚举跨群探测）。→ `{}`；审计 `resource_release {"id"}`。
与 leases 语义正交：**资源=实物归属**（打印机这类跨进程共享物），**lease=值守权**（每成员位一哨）。

## 设置（settings 六键表）

`PATCH /v1/groups/{gid}/settings`（成员面——任何成员可改+全审计，单实例互信威胁模型裁定，DECISIONS P3-6）。**严格白名单六键，未知键→400 零写痕**（空 body 同样 400）：

| 键 | 值域 | 缺省回退（无 seed 键/脏值） | 备注 |
|---|---|---|---|
| `rate_limit_per_min` | 1..=10000 | 60 | 限额=per-member 全局桶（§跨群限额） |
| `message_max_bytes` | 1024..=1048576 | 65536 | |
| `webhook_allow_private` | `"0"｜"1"` | `"1"`（放行） | "0" 时 webhook 注册拒字面私网 IP（SECURITY.md §2） |
| `online_window_s` | 5..=3600 | 90 | status.online 判据 |
| `allow_invite_share` | `"0"｜"1"` | `"1"` | 展示策略闸：键 0=一切"把 invite 抄给人看"的展示面应遮蔽；join/reset **不受闸**（遮蔽非作废，DECISIONS P3-6） |
| `admin_token` | 16..=256 字符；`null` 或 `""`=清除 | 无（未配置） | **write-only（INV12）**：任何 GET 不回显、审计 detail 仅 `{"key","changed":true}`、清除=DELETE 行（空值行会被空 Bearer 穿透，store 注释钉死） |

任一值越界→整请求 400 **全部不写**（校验先于写）。写入序固定：rate→bytes→wap→ows→ais→admin_token，每成功一键一行 `setting_change` 审计（`{key,old,new}`，old=写前生效值含回退默认）。响应=六键完整生效快照（缺键回退值已展开；`admin_token` 恒 `"***"` 或 null）。表本身全局（无 gid 维度——settings 是实例级配置）。

## Webhook 通知

注册 `POST …/notify` req `{"url": str|null}`（**键必填**，缺键 400；`null` 或空白串=注销）→ `{"notify_url": str|null}`。校验=`store::notify::validate_url`：scheme 仅 http/https、host 非空、`webhook_allow_private="0"` 时拒字面私网段（v4 127/8、10/8、172.16/12、192.168/16、100.64/10、169.254/16；v6 `::1`、fe80::/10；**不做 DNS 解析**——域名放行的已知限制见 SECURITY.md §2）。审计 `notify_set`/`notify_clear {"url"}`。
查询 `GET …/notify` → `{"notify_url": str|null}`。
账本 `GET …/notify/outbox?limit=`（缺省 20，非数→400，钳 1..=100）→ `{"entries":[{msg_id,status("pending"|"sent"|"dead"),attempts,last_error,next_try_at,url,created_at}…]}`，本人视角 created 降序。

**投递语义专节**：fan-out 与 send **同锁段原子入队**（INV10 at-least-once 的地基）；worker 1s tick 扫 due（LIMIT 20），指数退避 5s×2ⁿ 上限 300s，**至多 5 试→`dead` 终态**；投递失败**不影响消息本体**（stream/poll 照收）；线格式与五头、ntfy 上手=**docs/notify.md**（本文为防漂移不重抄）。

## 进度（progress）

`POST …/progress` req `{"text": str（trim 非空）, "pct"?: 0..=100}` → `200 ProgressRow={id,gid,member_id,member_name,text,pct,created_at}`（200 非 201）。**不审计**（高频低危，D-P2-d）。本人不在群→404。
`GET …/progress` → `{"entries": [每成员最新一条，p.id 升序]}`——GUI 进度视图数据源；历史行只增不覆盖，读侧按成员取最新。

## 时间窗（windows，P3-1）

成员**声明**自己何时在线的纯信息面——零行为耦合（不拦截任何投递、不影响 online 计算；server 不消费其语义，DECISIONS P3-1）。

- `GET …/windows` → `{"windows": [{name, spec_json, updated_at, kind}…]}` name 升序；`kind` 来自 LEFT JOIN members——成员退行后仍存的孤儿窗 `kind=null`。
- `PUT …/windows` req `{"spec_json": str, "name"?: str（缺省=本人名）}`。**spec_json=任意合法 JSON 的字符串形式**（schema 留给生态，本层只保证 parse 得过；非法 JSON→400 零写痕）。UPSERT on `(group_id,name)`——同名再 PUT=覆盖（本人可更新，他人同名占位=本人名唯一性由 join 的 `UNIQUE(group_id,name)` 保证）。→ `{"ok":true}`；审计 `window_set {"name"}`——**spec 正文禁入审计**（INV08 精神，测试逐字钉死）。
- `DELETE …/windows/{name}` 判定序=**先 404 群不存在（group_not_found）→再 403 非本人（forbidden）**；删不存在的行=200 幂等（`{"ok":true}`，不留痕）。本人窗删除成功审计 `window_delete {"name"}`。

## 跨群投递（send.target_group，INV13）

`{"target_group": "<B群gid>", "to": <B群成员id>, …}` = 把消息投递到**另一群**，发件人以**目标群同名成员行**为化身（同名即同实体）。

- **同名解析**：取发件人在 A 的 `name`，在 B 查 `find_by_name(B, name)`——命中即"同一实体在 B 的行"；B 无同名成员→404 `member_not_found` **零留痕**（校验不过 A/B 两边均无消息行无审计行）。
- **源群零行零位点**：消息 INSERT 只落 B（`group_id=B`），A 的 messages/cursors 分毫不动（cg02 测试实证）——跨群投递对 A 群其他成员**完全不可见**。
- **双审计成对**：成功必产生两行——A 群 `forward`（detail `{"target_group":B,"msg_in_target":m}`）+ B 群 `send`（detail `{"msg_id","to","level","size"}`，size=正文长度不记正文）。成对性由测试逐字钉死（cg04），B 侧 send 行与站内普通 send 审计同形。
- **目标群语义**：B 群收件人视角这就是 B 群内 `from=B 同名成员` 的一条普通消息——poll/stream/ack/notify 全走 B 群常规通路，无任何"跨群"特殊面。webhook fan-out 只在 B 群内做（cg05：A 群收件人收不到）。
- **限额 per-member 桶实况**：限额 SQL `WHERE from_member_id = M_b`（无群条件——全局桶），跨群投递按**发件成员在 B 的同名行 id** 计数（cg06 实证），不新开桶也不并回 A 桶。`rate_limit_per_min` 语义=每成员每分钟（不分群）；P3-6 已裁定维持现状（docs/BACKLOG.md 行为面条目）。
- **防递归**：B 侧落行不带 target_group 列值——转发链在数据层天然终止，不存在 A→B→C 连环跳。
- **B 侧 secret 永不可见**：跨群投递不返回也不暴露 B 行 secret（发件人只需知道 B 的 gid + 自己在 B 有同名行 + B 的收件人 id）。

## GUI 与静态资源

`GET /` 与 `GET /index.html` 同一 handler：下发 `include_str!` 编译期内嵌的单文件页面，`Cache-Control: no-store`。页面即本 API 的完整消费方参考实现（读 routes 数据源=`GET status + GET progress`，零外联资源）。DOM 契约=tests/scenarios/p2_static.rs `IDS`（37 枚 id 逐枚断言，只增不删）。
