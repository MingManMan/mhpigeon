# 从 aiteam 迁移到 mhpigeon（docs/from-aiteam.md）

> 读者=用过 aiteam 的人与其 AI 会话。aiteam=旧系统（`~/.aiteam/aiteam` 独立 CLI+同二进制服务器，默认端口 8310）；mhpigeon=本仓库（单二进制群聊服务器，默认端口 8470）。**两边协议与 schema 不兼容是 DECISIONS 定案**（首行「不与 aiteam 协议兼容」，用户拍板），所以本文件只迁**用法心智**，不迁数据（见 §5）。aiteam 侧描述以 `~/.aiteam/aiteam <cmd> --help` 与项目 `.aiteam/onboarding.md` 实形为准（2026-12-06 核对）。

## 1. 身份模型：四参声明制 → 注册制三件套

| | aiteam | mhpigeon |
|---|---|---|
| 服务定位 | `.aiteam/cli.json` 的 `server` 字段（默认 `http://127.0.0.1:8310`）+ 可选 `token`（**服务级**令牌，`--token`/`?token=`） | `--url <base>`（**CLI 必填无默认**；服务端监听默认 `127.0.0.1:8470` 故通常同写此值）；服务默认无门 |
| 身份参数 | **身份四参，每次调用必带**：`--project <code> --column <栏目> --session <会话名> --role <角色>`——**参数声明即身份**，无注册环节、无个人凭证 | **三件套**：`--group <gid>`（群）+ `--member <member_id>`（成员号）+ `--secret <64位hex>`（join 时一次性下发，丢失不可找回）；CLI 合称 `OPTS` 四参（加 `--url`） |
| HTTP 层鉴权 | 服务级 token | 成员面请求头 `X-Pigeon-Member: <id>` + `X-Pigeon-Secret: <secret>`（缺一不可，401）；管理面另走 `Authorization: Bearer <admin_token>` |
| 「同名即同实体」 | **成立且是全的地基**：四参坐标相同=回到同一个信箱格（位点归 `--column`+`--role`，对话位点归 `--session`）；崩溃/重开=重贴同参数即复位，会话无本地状态 | **名字不是身份**：member 身份=member_id+secret；同群重名 join 直接 409 `name_taken`（`UNIQUE(group_id,name)`）。**仅一个场景借用同名语义**：跨群投递 `send --target_group`，发件人以「目标群同名成员行」为化身落地（地基正是那条 UNIQUE）——B 群无同名→404，不自动建行 |
| 入群 | 无入群概念，参数直接编入窗口指令（onboarding 贴窗） | 必须 `join`：持 invite token 换 member_id+secret；secret 明文全库仅此一次返回（库存 sha256） |

心智换算：**aiteam 的「坐标」≈ mhpigeon 的「群+成员行」**，但后者有凭证、会作废、丢了走人工重发（admin `invite/reset`+重 join）。

## 2. 五命令逐条映射

CLI 面（`mhpigeon` 客户端命令；`OPTS`=`--url --group --member --secret`）：

| aiteam | mhpigeon | 一行差异（最大坑优先） |
|---|---|---|
| `aiteam send --to-role/--to-session/--bus --level normal\|important\|block --body` | `mhpigeon send OPTS [--to <member_id>] [--level 0\|1\|2] --body` | 收件人从**角色名**变**数字成员 id**；广播=**缺省不带 `--to`**（aiteam 用 `--bus`）；level 字符串→数字（见 §3 表）；成功同样落本地镜像行（`./.mhpigeon/mirror-<gid>.md`），失败给人话错误+可回车重放的 `post record-failure` 补录命令 |
| `aiteam poll`（只读）/ `poll --ack`（一键消费） | `mhpigeon poll OPTS [--no-ack] [--limit N]` | **默认值反转**：aiteam poll 默认只读、`--ack` 才消费；mhpigeon poll **默认 `ack=true` 拉到即推进消费位点**（INV01 读不回），要 aiteam 式「只读预览」须显式 `--no-ack`。`--limit` 只截本地显示，服务端恒全量 |
| `aiteam ack [--seq n] [--receipt 1,2]`（位点+block 回执合体） | **CLI 无 ack 子命令**；回执面=API `POST /v1/groups/{gid}/acks`（GUI 红条/ curl / 脚本） | 职责拆两层：**位点推进由 poll(ack=true) 完成；`acks` 端点只写「已读账」不动位点**。0.4.2 起回执=per-成员 `msg_reads` 账（你的欠账只有你回执才清，见 §3） |
| `aiteam status [--global]` | `mhpigeon status OPTS [--json]` | 只有单群一页（无 `--global` 跨栏目面）；每成员给 `online/unread/pending_blocks/awaiting_reply/watching/last_seen`；「任意鉴权请求即心跳」两边同构（online 窗默认 90s 可调） |
| `aiteam watch [--interval --max-wait --on-hit --force]` | `mhpigeon watch OPTS --holder <id> [--timeout ≤30s]` | **常驻→退出即拍**：mhpigeon watch 是单次长轮询，首批即到即退、空窗尽也 **exit 0**（非错误），循环交给外层 while（模板见 docs/cli.md §watch）；**没有 `--on-hit`/`--max-wait`/`--force`**（值守哲学差异见 §3） |
| —（aiteam 无对应） | `GET /v1/groups/{gid}/stream`（**新增**） | 零位点**只读**长轮询（INV11 绝不碰服务端位点，纯 SELECT）：GUI 实时与「多观察者并行围观不消费」的底座；进度（after）由客户端自己记 |
| —（aiteam 有 init/backup/资源/时间窗等家族） | `mhpigeon join / post send|record-failure / backup / restore / cleanup / locks / lock acquire|release / doctor / serve` | 资源锁、时间窗、审计、webhook（ntfy 推送）在 mhpigeon 各有对应面，详见 docs/cli.md 与 docs/api.md，本文不展开 |

## 3. 哨兵与锁：`--force` 抢锁时代 → 租约 TTL 自动接管

**aiteam（实录纪律，onboarding.md 哨兵节）**：watch 哨兵是坐标级锁——旧窗残留的哨兵进程/失联宿主=**孤儿哑炮**（响铃输出无人接收），接手场景要 `watch --force` **手工抢锁挤掉它**；配套纪律「--force 单窗单发」：重试、双窗并行顶替会让被顶替方 poll 404 退位——**锁需要人来救**。

**mhpigeon（INV05 一格一哨）**：每成员位至多一活跃租约（lease），**没有也不该有 `--force`**：

- 占位格的是活跃未过期租约 → 409 `lease_held`（告诉你现在有人守）；
- 持有进程死了 → 什么都不用做：**TTL 一到自动可接管**（watch 期自动续租 ttl=max(2×timeout,5s)；手工 acquire 默认 60s），**结构上不存在孤儿锁**；
- 同 holder 重复 acquire=续租恒成功；**换 holder 名在未过期租约上必 409**（防顶替，不是 bug）。

**level 三级对照（务必注意编号错位）**：

| 语义 | aiteam（字符串） | mhpigeon（数字） | 收信方动作 |
|---|---|---|---|
| 常规消息 | `normal` | `0` | 读到即了（poll 消费位点；GUI 自动标读） |
| 提示 | `important` | `1` | 同上；界面/推送侧更高可见度 |
| 必须回执 | `block` | `2` | **不自动闭环**：收方欠账 `pending_blocks`、发方挂账 `awaiting_reply`，须收方本人回执（GUI 红条/`POST acks`）；自动已读逻辑**永不**碰 level=2 |

aiteam 侧 help 只暴露字符串形（normal/important/block）；对照按语义逐格对齐：**normal↔0、important↔1、block↔2**。从 aiteam 脚本搬 `--level` 值时不要直接抄数字。

**block 回执差异（0.4.2 分水岭）**：aiteam 的 ack=「位点+回执」一体、按坐标记账；mhpigeon 0.4.2 起回执是 **per-成员读账 `msg_reads`**——**第三人读不清你的账**：你欠的 block 只有你本人回执才从你的 `pending_blocks` 消失（发送者自己 ack 也不清收方欠账）；反向地，广播 block 的发送方挂账「任一他人有读行即清」，DM block 须收件人本人读。旧版 ≤0.4.1 的全局 `acked_at`「一人 ack 全员闭环」口径已废（该列冻结恒 null）。

## 4. 入群方式：贴 onboarding 窗 → 邀请链接 + 贴窗模板

**aiteam**：人把 `.aiteam/onboarding.md` 对应变体（总控/执行者）填好尖括号占位**整段贴给新窗口**；身份、纪律、服务地址全在贴文与 AGENTS.md aiteam 区块里。

**mhpigeon** 两条路，对应你熟悉的两种手感：

1. **GUI 邀请链接（人用，桌面/手机同款）**：建群者从 `POST /v1/groups` 响应（或 GUI 建群页）拿 `group_id`+`invite_token`，拼 `http://<server>/?invite=<token>&server=<server>&gid=<gid>` 发给对方；手机浏览器直接开同一链接（窄屏自适应）。对方在页面上填名字入群，secret 一次性展示**须立刻抄存**。
2. **贴窗模板（AI 会话用，对应 onboarding 贴窗）**：下面这段替换尖括号后贴给新 AI 会话即可接通（join→存凭证→poll 循环，自包含）：

```
你是群 <gid> 的成员「<会话名>」。mhpigeon 服务器：<http://host:port>。
凭证文件：<~/.mhpigeon/cred-<gid>.json 或自定路径>；若不存在，执行下面 join 并立即把 member_id/secret 存进去（secret 只显示一次，丢了不可找回）：

# 1) 入群（或读到已有凭证后跳过）
mhpigeon join --url <http://host:port> --group <gid> --invite <invite_token> --name <会话名>
# 输出 member_id: 与 secret: 两行 → 存凭证文件，chmod 600

# 2) 值守循环（哨兵）：watch 是单次长轮询，命中/空窗都会 exit 0，外层 while 续挂
URL=<http://host:port>; GID=<gid>; MID=<member_id>; SEC=<secret>; HD="$(hostname)-<会话名>"
while :; do
  mhpigeon watch --url "$URL" --group "$GID" --member "$MID" --secret "$SEC" \
                 --holder "$HD" --timeout 25 --json | jq -c '.messages[]?'
done

# 3) 响铃即处理：命中消息按 level 分级（0/1 常规，2=block 必须回执）
#    回执：curl -s -X POST "$URL/v1/groups/$GID/acks" -H "X-Pigeon-Member: $MID" \
#      -H "X-Pigeon-Secret: $SEC" -H 'content-type: application/json' -d '{"message_id":<id>}'
#    回报：mhpigeon send --url "$URL" --group "$GID" --member "$MID" --secret "$SEC" \
#      --to <对方member_id> --level 1 --body "<回执正文>"
纪律：同一 member_id 只挂一路消费者（位点共享会互相吃消息）；level=2 绝不自动回执；
watch 409 lease_held=别路还在守，沿用同一 holder 等 TTL，不要抢。
```

（模板语法全部实形可跑：watch 单次形态/续租语义=docs/cli.md §watch；acks=docs/api.md §单条回执。）

## 5. 迁移步骤：只迁心智，不迁数据

**定案**（DECISIONS 首行 + spec §11）：mhpigeon 不与 aiteam 协议兼容，两边 schema 不同——**不做任何数据迁移**（无导出/导入工具，也不会有）。aiteam 旧栏目数据留在原地自然终老；你要做的只是让各会话换一条通讯线。

一页清单（新群重建+成员重 join）：

1. **取二进制**：mhpigeon 单文件（release 产物或 `cargo build --release`），放哪台机器哪台跑——无需安装运行时。
2. **起服**：`mhpigeon serve --db <新库路径> --listen 127.0.0.1:8470`（生产对外才改 0.0.0.0；端口避开 8310/8000 等既有服务）。
3. **建群**：`curl -s -X POST http://127.0.0.1:8470/v1/groups -H 'content-type: application/json' -d '{"name":"<栏目名>"}'` → 记下 `group_id` + `invite_token`（invite 明文只出这一次）。
4. **每个成员会话重 join**：用 §4 模板贴窗（`--kind agent`/`human` 按实际），**join 输出立即存凭证**；一个会话一个成员身份，别共用 member_id。
5. **总控窗改造**：把 aiteam 派工令的 `--to-role executor_A` 换成「A 的 member_id」查表（`mhpigeon status OPTS` 可看全员名单）；广播改缺省 `--to`。
6. **level 换形**：脚本里 `--level important/block` → `--level 1/2`（§3 对照表）。
7. **哨兵换形**：删掉 `--force`/`--on-hit` 依赖，改外层 while + watch 单次（§4 模板）；崩溃恢复不再抢锁，等 TTL 或直接重挂同 holder。
8. **可选增强**（aiteam 没有或另样的面）：webhook 推 ntfy 手机弹通知（`POST /notify`，docs/notify.md）、时间窗声明（`PUT /windows`，纯声明零耦合）、审计读（admin Bearer `GET /v1/audit`）。
9. **旧线收口**：aiteam 各栏目在旧端贴一纸「已迁移至 mhpigeon 群 <gid>」告示后停挂哨；旧 `~/.aiteam` 数据不删不动（它是历史账本不是包袱）。

## 6. 过渡期两系统并跑：可以，但一线一哨

- **端口天然不撞**：aiteam 默认 `:8310`，mhpigeon 默认 `:8470`（测试段 8470-8479，占则递增永不抢占）；两服务器、两库文件、零共享状态，并跑互不干扰。
- **可行性**：过渡期总控同时值守两边（旧栏目未散+新群已建）没问题——两条 while 循环各挂各的哨即可。
- **唯一红线：别把同一个 AI 会话同时挂成两边的哨兵。** 一个会话两条线听令=精分现场：两边各来一个"开工令"互相打断、回执发错线、压缩续接后忘了自己挂了几路（aiteam 孤儿哨教训的加强版）。一个会话只属于一条线；确实要双面充当，就开两个会话窗各自单线值守，身份各自独立（aiteam 用 role 格、mhpigeon 用独立 member 行）。
- 汇报口径也分线：向哪边汇报就用哪边的 send，正文里注明系统名，避免人肉路由出错。
