# mhpigeon CLI 手册（docs/cli.md）

单二进制 `mhpigeon` 的全部子命令。服务端命令直接操作 SQLite 文件（须停服或无并发写者，见 ARCHITECTURE.md「单实例 by design」）；客户端命令走 HTTP 打运行中的服务。参数定义权威源=`src/main.rs` + `src/cli/mod.rs` + `src/cli/client.rs`（本文逐条对照过，冲突以代码为准）。

**退出码分层（全命令一致）**：`0`=成功；`1`=人话错误（文件/HTTP/网络失败，stderr 单行说明）；`2`=用法错误（clap 解析失败，或 client 命令缺 `--url/--group/--member/--secret` 之一——手打 `error: missing required argument --{name}` 后 exit 2）。

## 服务端命令（直接开库文件）

### serve — 起 HTTP 服务

```bash
mhpigeon serve [--db <path>] [--listen <addr:port>]
```

| 参数 | 默认 | 说明 |
|---|---|---|
| `--db` | `pigeon.sqlite` | SQLite 文件路径；不存在则新建并跑迁移（迁移前自动热备，见 ARCHITECTURE.md） |
| `--listen` | `127.0.0.1:8470` | 监听地址 |

启动日志一行（tracing fmt，默认 info 级，`RUST_LOG` 可覆盖）：

```
2026-12-06T09:20:00.000000Z  INFO mhpigeon: mhpigeon serving on 127.0.0.1:8470
```

Ctrl-C 优雅停止。驻留进程，同时拉起 webhook outbox worker（与进程同生命周期）。

### doctor — 只读体检（承诺零写入）

```bash
mhpigeon doctor [--db <path>] [--json]
```

`--db` 默认 `pigeon.sqlite`；`--json` 输出 `DoctorReport` 美化 JSON（`{"all_pass":…,"checks":[{name,ok,detail}]}`）。五项检查名固定：`integrity_check` / `schema_current` / `tables_present` / `settings_seeded` / `leases_live`。库不存在或打不开时报告退化为单项 `db_exists`（`no database at {path}`）或 `db_openable`（sqlite 错误串）。打开方式为 READ ONLY——不触发迁移、不建库。

文本输出实录形态（全绿）：

```
ok integrity_check: ok
ok schema_current: user_version=4
ok tables_present: all present
ok settings_seeded: all seeded
ok leases_live: live_leases=0
ALL PASS
```

失败示例：`fail db_exists: no database at nope.sqlite` + `FAILED`。**退出码**：全过=0；任一 fail=1。`--json` 同样受影响（exit 1 供脚本判败）。

### backup — checkpoint 一致性快照

```bash
mhpigeon backup --db <path> --out <path> [--force]
```

`--db`、`--out` 均必填。快照前先 `wal_checkpoint(TRUNCATE)` 把 -wal 已提交页折回主文件再整文件 copy（单文件即完整快照）。

```
backed up pigeon.sqlite (122880 bytes) -> /backup/pigeon-2026-12-06.sqlite
```

**退出码**：0=成功；1=`error: no database at {db}` 或 `error: {out} already exists (use --force to overwrite)`；2=缺 `--db/--out`。注意：backup 打开库做 checkpoint 有极小写入面，建议服务停止后备份（同机热备窗口由 `--force` 覆盖护栏自担风险）。

### restore — 快照回灌 + 强制体检

```bash
mhpigeon restore --db <快照文件> --into <目标库> [--force]
```

`--db` 指快照（语义反转注意：`--db`=源），`--into`=被覆盖的目标。`--db-wal` 边车若存在且非空一并复制。copy 完**内联自动跑 doctor**，体检不过照样 exit 1——绝不静默交付坏库。

```
restored /backup/pigeon-2026-12-06.sqlite (122880 bytes) -> pigeon.sqlite doctor: ok
```

体检失败时行尾为 `doctor: fail(检查名=detail; …)` 且 exit 1。**退出码**：0/1（1=缺快照文件 `error: no backup file at {}`／目标已存在无 `--force`／doctor fail）/2（缺参）。restore 前服务必须已停（覆盖的是活库文件）。

### cleanup — 保留期清理（INV14）

```bash
mhpigeon cleanup [--db <path>] [--days <n>] [--yes]
```

| 参数 | 默认 | 说明 |
|---|---|---|
| `--db` | `pigeon.sqlite` | |
| `--days` | 读 settings `retention_days` | 覆盖保留天数；`0`=永久保留 no-op；`allow_hyphen_values`（负数按人话拒绝而非 clap 报错） |
| `--yes` | 不带=dry-run | 缺省只列候选不动手 |

**INV14 铁律**：未回执 block（level=2 且 `acked_at IS NULL`）永不删；`cursors` 表零引用——消费位点单调（INV01）不因清理倒退。缺省键值=0 时：

```
retention=0（永久保留策略），无事可做
```

dry-run 实录形态（每群一行 + 合计）：

```
7f3k9a2b1c4d8e6f  alpha  候选 12（最老 1765000000000）
2b8c1d3e4f5a6b7c    候选 3（最老 1764990000000）
合计 候选 15
加 --yes 执行
```

（第二行=消息残留但 groups 行已无的孤儿群：群名段为空串，只剩 gid+多余空格。`--yes` 执行后：）

```
已删 12 行 7f3k9a2b1c4d8e6f
已删 3 行 2b8c1d3e4f5a6b7c
合计 已删 15（各删量>0 群已记 audit cleanup；0 删群不留痕）
```

每群删量>0 才落一条 `cleanup` 审计（detail `{"deleted":n,"cutoff":ms}`），删除与审计同事务原子。**退出码**：0（含 no-op 与 dry-run）；1=`error: --days 不能为负（0=永久保留），got {d}`、`error: --days 过大（上限 36500≈100 年，溢出防护），got {d}`、库不存在/打不开；2=clap 错。

### post send / post record-failure — 离线补录两件套

「网络恢复后再补发/补记」的便利品（DECISIONS：镜像=本地账本非队列，**失败不自动重发**）。成功时把消息行镜像进 `./.mhpigeon/mirror-{gid}.md`（工作目录相对路径）。镜像行格式（逐字钉死于 `src/cli/mod.rs` 单测）：

```
- ts={毫秒} from={member_id} to={id|all} level={0|1|2} body={连续空白压单空格}
```

```bash
mhpigeon post send --url <base> --group <gid> --member <id> --secret <s> --body <text> [--to <id>] [--level <0..=2>]
```

全部参数必填除 `--to`（缺省广播）与 `--level`（默认 0）。成功=stdout 静默 + 镜像文件追加一行（镜像写失败仅 stderr `mirror-write-failed: {e}`，不改退出码——便利品裁定）。失败（401/429/网络断…）stderr 两行并 **exit 1**：

```
send-failed: HTTP 401 {"error":"member_secret_invalid"}
mhpigeon post record-failure --group g0 --member 7 --to all --level 0 --body 'it'\''s broken'
```

第二行是**可直接回车执行的补录命令**（POSIX 引号转义）。

```bash
mhpigeon post record-failure --group <gid> --member <id> [--to <id|all>] [--level <0..=2>] --body <text>
```

纯本地零网络。追加行尾带 ` SEND-FAILED` 标记：

```
- ts=1765009200000 from=7 to=all level=2 body=offline retry SEND-FAILED
```

`--to` 默认 `all`，非 `all` 且非数字 → `error: invalid value '{n}' for '--to <ID|all>'` **exit 2**。镜像写失败=exit 1（record-failure 的唯一职责就是写这行）。

## 客户端命令（打运行中的服务，P3-5）

公共身份四参（简写 `OPTS`）：`--url <base> --group <gid> --member <id> --secret <s>`——鉴权头 `X-Pigeon-Member`/`X-Pigeon-Secret`，缺任一 exit 2。全部命令支持 `--json`=透传原始 API JSON（脚本消费面）。非 2xx 统一 stderr：`error: {码} (HTTP {status}) — {中文提示}`（提示对照表=docs/error-codes.md），未知码附 `  server body: {json}`；连不上=`error: network`。HTTP 总超时 35s（connect 3s），故 `watch --timeout` 建议 ≤30。

### create-group — 建群（无需任何凭证，AI 建群入口）

```bash
mhpigeon create-group --url <base> --name <群名> [--json]
```

`POST /v1/groups`（无鉴权，自托管威胁模型内既有决定，见 DECISIONS）。成功实录三行：

```
group_id: a1b2c3d4e5f60718
invite_token: 9f8e7d6c5b4a3210fedcba9876543210
join_url: http://127.0.0.1:8470/?invite=9f8e…&server=http%3A%2F%2F127.0.0.1%3A8470&gid=a1b2…
```

`join_url` 是**拼好的完整邀请链接**（`?invite=…&server=…&gid=…`，server 值 percent 编码，形态=GUI init 消费形；`--url` 尾斜杠归一），人只点它，无任何抄录拼接环节。`--json`=API 原响应（group_id/invite_token）附 `join_url` 键=三键 JSON。invite_token 仅此响应返回一次（找回路径=admin `invite/reset`）。失败 exit 1 走统一人话错误面。

### join — 凭邀请入群（无需 --member/--secret；免凭证命令另有 create-group）

```bash
mhpigeon join --url <base> --group <gid> --invite <token> --name <名字> [--kind human|agent] [--json]
```

`--kind` 默认 `agent`。成功实录：

```
member_id: 3
secret: 9f2c…（64 位 hex）…
secret 仅此一次返回，请立即保存
```

secret 只在 join 响应出现一次（库存 sha256，无找回路径——重置=admin `invite/reset`+重 join，见 docs/api.md）。失败 exit 1（`invite_invalid`/`name_taken`/`kind_invalid`…）。

### send — 发消息

```bash
mhpigeon send OPTS --body <text> [--to <id>] [--level <0..=2>] [--target_group <gid>] [--json]
```

成功实录：`sent id=42`；跨群投递（`--target_group`）：`sent id=43 forwarded_to=2b8c…`（语义专节=docs/api.md §跨群投递；A 群不落行，限额按 B 群同名成员桶计）。成功同 post send 写镜像行。失败=die（`error: …` 人话行）+ 可复制 `post record-failure` 补录行，exit 1。

### poll — 拉增量并推进位点

```bash
mhpigeon poll OPTS [--no-ack] [--limit <N>] [--json]
```

默认 `ack=true`：拉到即推进消费位点（INV01 只进不退，读不回）。`--no-ack`=只读不推位点（`?ack=false`）。`--limit` 仅截断本地显示行数，服务端恒全量返回（裁定：不发明 API 没有的参数）。人读行格式 `{id}  L{level}  {from}→{to|all}  {body}`（数字是成员 id 非名字）：

```
42  L0  3→all  hello world
43  L2  5→2  need ack
```

无增量=`(no new messages)`。`--json` 透传 `{"messages":[…]}`。

### watch — 长轮询，**单次形态非驻留**

```bash
mhpigeon watch OPTS --holder <id> [--timeout <秒>] [--json]
```

`--holder` 必填（值守身份串，同成员单租约位）；`--timeout` 默认 25。行为=**退出即拍**：窗口内有首批消息立即打印退出；窗尽无消息也正常退出（exit 0）——它不是守护进程，循环交给调用方（见文末模板）。租约自动续租（ttl=2×timeout 且 ≥5s），进程中途死掉租约随 TTL 过期，无孤儿锁。实录：首批同 poll 行格式；空窗=`(no messages in window)`。

### status — 群况一页

```bash
mhpigeon status OPTS [--json]
```

人读每成员一行 `{name}  {kind}  online|offline  last_seen={ts|null}[ watching]`：

```
alice  agent  online   last_seen=1765009300000
bob    agent  offline  last_seen=null
carol  human  online   last_seen=1765009290000 watching
```

`online` 判据=距最后鉴权活动 ≤ settings `online_window_s`（默认 90s；任意认证请求都算心跳）。`--json` 另有 `unread`/`pending_blocks`/`awaiting_reply`（docs/api.md §status）。

### locks / lock acquire / lock release — 具名资源占位

```bash
mhpigeon locks OPTS [--json]
```

活跃资源每行 `{id} {type}={value} holder={member_id}`：

```
1 printer=p1 holder=3
```

空=`(no locks)`。

```bash
mhpigeon lock acquire OPTS --key <类型> --value <标识> [--note <备注>] [--json]
mhpigeon lock release OPTS --id <N> [--json]
```

`--key/--value` 映射 API 的 `type/value`（参数名如实反映后端实形，裁定见 DECISIONS）。非空校验、同键活跃唯一（`slot_taken` 409）、仅登记人本人可释放（403）。成功行：`acquired id=1 printer=p1` / `released id=1`。

## agent 集成建议

### poll 循环模板（bash 三行，断连自愈）

```bash
while :; do
  mhpigeon poll --url "$URL" --group "$GID" --member "$MID" --secret "$SEC" || sleep 5
  sleep 2
done
```

429（rate_limited）会被打成人话行进 stderr 并 exit 1 → 走 `|| sleep 5` 退避重试；位点在服务端，循环重启不丢不重。要"只读预览不消费"就换 `--no-ack`。

### watch 单次形态：外层循环替代常驻

```bash
while :; do
  mhpigeon watch --url "$URL" --group "$GID" --member "$MID" --secret "$SEC" \
                 --holder "$(hostname)-$$" --timeout 25 --json | jq -c '.messages[]?'
done
```

每轮 watch 是一次 HTTP 请求（窗 ≤25s）：有消息立即返回、无消息窗尽返回空数组，进程随时可停——watchdog 友好，没有"驻留 agent 进程"这个概念要伺候。

### R6 场景复刻：任何 AI 窗口一条命令接入

前提只有一个：拿到群邀请（`group_id` + `invite_token`，建群者跑 `create-group` 或走 GUI 首页建群卡取得）。

```bash
# 0) 建群（群主做一次性；人话面直接给出可点的 join_url）
mhpigeon create-group --url http://127.0.0.1:8470 --name alpha --json
# 1) 接入（换到你的群与邀请）
mhpigeon join --url http://127.0.0.1:8470 --group <gid> --invite <token> --name claude-window
# 2) 收发
mhpigeon send --url http://127.0.0.1:8470 --group <gid> --member <id> --secret <secret> --body 'hello'
mhpigeon poll --url http://127.0.0.1:8470 --group <gid> --member <id> --secret <secret>
```

join 输出的 member_id/secret 立即落盘（secret 不可找回）。secret 丢失=身份作废，找管理员 `invite/reset` 走人工重发路径——没有找回接口本身正是设计（SECURITY.md §3）。
