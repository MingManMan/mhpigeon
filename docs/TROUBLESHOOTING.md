# mhpigeon 排障手册（docs/TROUBLESHOOTING.md）

## 如何用本文档

- 本文档全部条目来自本项目开发与协作期的**实录**（素材出处逐条标注），不是通用套话。按「症状」搜索，每条按 **症状 → 原因 → 处置** 三段读。
- 读者：人类用户（A～D 节为主）与未来维护 AI（E 节起为开发/测试环境坑）。
- 术语：`OPTS` = 客户端公共身份四参 `--url <base> --group <gid> --member <id> --secret <s>`（见 docs/cli.md）。

## 第零步：doctor 先行

**任何库文件层面的异常，第一步都是跑只读体检，不要先改文件、不要先重启碰运气：**

```bash
mhpigeon doctor --db <库文件路径> --json     # 开发态可用 cargo run -- 同形
```

doctor 承诺零写入（READ ONLY 打开，不触发迁移、缺库不建库），五项检查：`integrity_check / schema_current / tables_present / settings_seeded / leases_live`；`--json` 出机器可读报告，退出码全过=0、任一 fail=1。体检结论直接决定走本文哪一条；`db_error` 类服务端错误也建议第一时间对生产库**副本**跑 doctor。

---

## A. 起服与连通

### A1. 用 `--port` 起服，报参数错误或端口纹丝不动

- **症状**：`mhpigeon serve --port 8500` 报未知参数，或以为换了端口实际仍监听 8470。
- **原因**：serve 没有 `--port` 参数；监听地址参数是 **`--listen <addr:port>`**（默认 `127.0.0.1:8470`），一个参数同时管地址和端口。
- **处置**：`mhpigeon serve --db <path> --listen 127.0.0.1:8500`。端口约定：**8470-8479 是本项目测试段**，8470 常为协作/验收服务器占用，测试实例占则递增 8471→8479，**永不抢占别人端口**；禁碰段外既有服务（aiteam 的 8310、omlx 的 8000、DSH GUI 的 54644 等）。
- 出处：docs/cli.md §serve；P4 计划红线「禁碰既有服务」。

### A2. CLI 报 `error: network`，或浏览器死活连不上

- **症状**：一切客户端命令打出去都是 `error: network`（HTTP 连不上，connect 3s/总 35s 超时）。
- **原因**：①serve 默认只监听 `127.0.0.1`，**从别的机器（含 VM）连必然拒绝/超时**；②`--url` 写成缺协议/带尾斜杠等错形；③服务真没起来。
- **处置**：先在本机 `curl -s http://127.0.0.1:<port>/healthz`（应回 `"ok"`）确认服务活着；跨机访问需起服时 `--listen 0.0.0.0:<port>` 并确保防火墙放行；`--url` 必须是 `http://host:port` 完整形态。注意跨 VM 场景另见 E5（Lume NAT 互不可达）。
- 出处：docs/cli.md §客户端命令（req helper 超时面）、docs/api.md §通用约定（healthz）。

### A3. 跨机/跨 VM 的 TCP 连接全端口 timeout，防火墙怎么关都没用

- **症状**：Lume/VZ 虚拟化下，node2 VM 里的进程直连 test VM 的 `192.168.64.x:<port>`，同网段**所有端口都 timeout**；关 VM 防火墙无效。
- **原因**：不是 mhpigeon 的问题也不是防火墙——**Lume/VZ NAT 模式下 VM↔VM 直接 TCP 互不可达**（2026-12-06 实测的平台事实）。
- **处置**：走 ssh-stdio 透明中继：`scripts/e2e-lume.sh` 已内置（node2 内 relayd.py 监听 loopback ← 宿主短命中继 ← test 内 while-nc → 127.0.0.1:8471），两端仍是真 TCP+真 HTTP，被测语义不受影响。日常单点访问优先从宿主直连各 VM IP（宿主↔VM 可达）。
- 出处：scripts/e2e-lume.sh 头注释；docs/TESTING.md「多机 e2e」节。

---

## B. 消息与值守

### B1. poll / watch / stream「拿不到消息」——先分清三种位点原因

- **症状**：确信群里有人发了消息，但自己 poll/watch 返回空，或 stream 不推。
- **原因**（三选一，按序排查）：
  1. **已被消费**：poll 与 watch 默认 `ack=true`，拉到即推进**本成员**的消费位点（INV01 只进不回，读不回）。位点是 per（群×成员）——**同一 member_id 被两个进程共用时互相吃消息**，A 拉过的 B 永远拿不到。哨兵循环里混跑过 `poll`（带 ack）也会把消息「吃掉」再让 watch 空手。
  2. **after 滞后/超前（stream 专属）**：stream 是零位点只读面（INV11，服务端不记你的进度），有没有得看全取决于你自传的 `after`。客户端把自己记的 after 推过头（比如拿 poll 消费后的位点当 stream 起点）就会「跳过」消息；after 落后则重复读旧消息。
  3. **本来就不可见（INV02）**：DM 只有发件人/收件人可见。别人的私聊你永远拉不到，返回空是设计不是丢消息。
- **处置**：①确认这个成员身份有几路消费者，一路一身份；预览不消费用 `poll --no-ack`（只读不推位点，aiteam 用户的「poll 只读」习惯在 mhpigeon 要显式加）。②stream 的 after 自己维护=「我已渲染的最大消息 id」，重启续流从它继续。③怀疑可见性时让发件人改用广播或把你加进 DM 双方。
- 出处：docs/api.md §poll/§stream、INVARIANTS.md INV01/INV02/INV11。

### B2. watch 返回 `error: lease_held (HTTP 409)`——一格一哨被占

- **症状**：`mhpigeon watch OPTS --holder <名字>` 立刻人话报错 exit 1，不等待消息。
- **原因**：值守租约（lease）是**每成员位至多一活跃租约**（INV05 一格一哨）。409 有两种：①该成员位上有**别人**（别的进程/别的 holder 名）未过期的活跃租约；②**你自己**换了 `--holder` 名重挂——同成员位上 holder 不符且未过期必 409，这是防顶替的设计。**换名在未过期租约上必 409**，不是 bug。
- **处置**：三选一——(a) 沿用**同一个** holder 串（同 holder 重复 acquire/续租恒成功）；(b) 等 TTL 自动过期（watch 期租约 ttl=max(2×timeout,5s)，进程死掉最多等 TTL 即可被接管，**无需人工清锁、没有 --force**）；(c) 用原 holder 调 `POST /v1/groups/{gid}/lease/release` 主动放位（holder 不符放不掉，仍 409）。急用可把 lease ttl 调小（API ttl_ms 默认 60000）。
- 出处：docs/api.md §lease/§watch、docs/DECISIONS.md（watch 长轮询语义、P3-5「跨调用续用同 holder 恒 Ok；换名必 409」）、INVARIANTS.md INV05。

### B3. 发消息 `error: rate_limited (HTTP 429)`

- **症状**：send/post send 报 `rate_limited (HTTP 429)`；批量脚本/多路 AI 会话同开时最常见。
- **原因**：①mhpigeon 服务端限额：**每成员** 60s 滚动窗发送计数 ≥ `rate_limit_per_min`（出厂 60）即 429；限额是 per-member 全局桶（不分群，跨群投递按目标群同名成员行入桶），每次 send 实时读 settings、PATCH 即生效。②实录教训（P4 期）：本机多路 AI 会话**同刻并发**值守+回报时会连环撞这条 60/min 线；另外若 429 不是来自 mhpigeon 而是**上游模型服务（omlx）的并发排队**——先分清响应体：mhpigeon 的 429 恒为 `{"error":"rate_limited"}`，别家的 429 与本服务无关，处置是给 AI 会话错开值守/汇报节奏。
- **处置**：CLI 循环模板自带退避（`|| sleep 5` 重试，位点在服务端不丢不重）；确属高频合法流量就 `PATCH /v1/groups/{gid}/settings` 调高 `rate_limit_per_min`（值域 1..=10000，任何成员可改、全审计留痕）；或下一分钟自然恢复后重试。
- 出处：docs/error-codes.md rate_limited 行、docs/cli.md §poll 循环模板、docs/api.md §设置六键表、P4 计划 T4 素材清单「429 omlx 排队」。

### B4. 客户端收到 422 响应、错误体长这样 `{"detail":...}`

- **症状**：请求体写错时收到 HTTP 422、body 是 `{"detail":"..."}`，与 `{"error":"<码>"}` 契约对不上。
- **原因**：你在打一个 **0.4.x 之前的旧二进制**。旧版 axum 原生 JSON 反序列化失败旁路回 422 {"detail"}（曾有记账条目「422 旁路」）；P2-5 决策 D-P2-e 已把它收编进统一错误契约。
- **处置**：升级服务端二进制；新版上一切非 2xx（含请求体语法错、超 2MB 体积限）恒为 `{"error":"bad_request"}` 400 形态。收到 422 = 对面版本旧，先对齐版本再排业务。
- 出处：docs/DECISIONS.md（422 旁路记账行、D-P2-e 收编行）、docs/api.md §通用约定。

---

## C. 凭证、权限与账目

### C1. `error: member_secret_invalid (HTTP 401)`

- **症状**：一切带 OPTS 的命令报 401。
- **原因**：`X-Pigeon-Member`/`X-Pigeon-Secret` 头缺失、member id 非数字、或 secret 与库中 sha256 不符（**secret 只在 join 响应里一次性返回**，库存哈希、无找回接口——设计使然）。把 A 群的 secret 用到 B 群、或 member id 抄串了行，也报这个。
- **处置**：核对「url+gid+member_id+secret 四件是否同一次 join 的成套输出」；确认丢失后走人工重发路径：管理员 `POST /v1/groups/{gid}/invite/reset` 出新邀请码 → 本人用新名（旧名仍占）`join` 重新入群 → **立即保存新 secret 到本地凭证文件**。没有「重置 secret」接口，重 join 是唯一路。
- 出处：docs/error-codes.md member_secret_invalid 行、docs/cli.md §join、docs/api.md §入群。

### C2. `lock acquire` 报 `slot_taken (409)`

- **症状**：`mhpigeon lock acquire OPTS --key <类型> --value <标识>` 409。
- **原因**：资源锁 INV06——同群内同一 `(type,value)` 同一时刻**至多一个活跃持有者**，现在有人占着。
- **处置**：`mhpigeon locks OPTS` 看活跃清单，行里 `holder=<member_id>` 就是现持有者（`GET /v1/groups/{gid}/locks` 同源）。释放**只有登记人本人**能做（他人释放 403 forbidden）；持有者失联时找本人远程释放，或等其进程重启后再放——资源锁**没有 TTL**（与 lease 租约不同：资源=实物归属，租约=值守权），确认是死锁就人工协调，不要绕过。释放后槽位自动重开可再登记。
- 出处：docs/error-codes.md slot_taken 行、docs/api.md §资源锁（与 leases 正交注记）、INVARIANTS.md INV06。

### C3. level=2 消息的「未读/挂账」账目对不上（0.4.2 前后口径变了）

- **症状**：某成员明明读过/别人也读过这条 block 消息，发送方的「等待回复」或接收方的「欠账」就是不消；或反过来「别人一读把我的账清了」。
- **原因**：0.4.2 起回执是 **per-成员读账**（单一事实源 `msg_reads(member_id,message_id)`，INV07）：接收方欠账只有**本人**回执才清（发送者/第三人 ack 偷不清账）；发送方挂账 DM 须收件人有读行、广播任一他人有读即清。旧版（≤0.4.1）是消息级全局 `acked_at` 一 ack 全员闭环——旧客户端+新服务或读旧文档都会对不上账。另注意消息行的 `acked_at` 列已冻结恒 null（D-READ-d），脚本里别再看这一列判已读。
- **处置**：账目口径以 GET status 的 `pending_blocks`（我欠的）/`awaiting_reply`（我发未回收）/`my_unread_by_them`（TA 没读我的）为准；回执走 `POST /v1/groups/{gid}/acks`（GUI 红条即此端点，per-成员）。level 语义：0=普通 1=提示 2=block（需回执）——aiteam 过来的读者注意**编号错位**，见 docs/from-aiteam.md。
- 出处：docs/DECISIONS.md（D-READ-c/d/e 各条）、INVARIANTS.md INV07、docs/api.md §acks/§status。

---

## D. 数据、备份与恢复

### D1. 库目录里多出 `<db>-wal` / `<db>-shm` 文件，是不是坏了？

- **症状**：serve 跑过之后，`pigeon.sqlite` 旁边出现 `-wal`、`-shm` 文件，或拷走的库「缺文件」打不开。
- **原因**：WAL 模式正常形态（mhpigeon 开库即 `journal_mode=WAL`），**-wal 里可能存有尚未折回主文件的已提交页**；这不是损坏。
- **处置**：标准备份走 `mhpigeon backup --db <库> --out <快照>`——先 `wal_checkpoint(TRUNCATE)` 折回主文件再整文件拷贝，**单文件即完整快照**。要手工热拷运行中的库，必须停服后备；实在不能停，把 `-wal`（及 `-shm`）一并拷齐再用。`restore` 时源快照若带非空 `-wal` 边车会自动连带复制（防御自活库现场）。
- 出处：docs/cli.md §backup/§restore、docs/DECISIONS.md（热备 checkpoint 时序条）。

### D2. 库旁边出现 `xxx.bak-pre1`、`xxx.bak-pre1.1`……一堆备份文件

- **症状**：升级二进制后跑 serve，库文件旁边凭空多了 `pigeon.sqlite.bak-pre1`（再撞名还有 `.1`、`.2` 递增）。
- **原因**：**设计行为**——`db::open` 检测到待升级既有库（`user_version < SCHEMA_VERSION` 且表数>0，含 ver=0 陌生库）时在迁移前自动做整库热备；撞名递增**绝不覆盖**旧备份（0.4.x 修复：早期版本 with_extension 换扩展名会吞掉 `.sqlite` 且可能静默覆盖旧备份）。
- **处置**：无需处置。确认新库健康（doctor 全绿、业务验证过）后可自行清理这些 .bak-pre1*；迁移本身事务化（半途失败自动 ROLLBACK 零残留），热备是第二道保险。
- 出处：docs/DECISIONS.md P4-T1 热备命名修复条、AGENTS.md 分层地图（db::open）。

### D3. restore 拒绝执行 / 老版本库灌回新二进制后体检 fail

- **症状**：`mhpigeon restore --db <快照> --into <目标>` 报 `doctor: fail(schema_current=...)` 且 exit 1；或人为把已迁移库的 `user_version` 改小后起服，CREATE TABLE 撞表直接爆。
- **原因**：全是**设计**：①restore 末尾内联强制 doctor 体检，不过必 exit 1——绝不静默交付坏库；②mhpigeon **不支持降版本重迁**：迁移幂等只依赖版本号（`PRAGMA user_version`），高版本 schema 的库喂给低版本二进制、或人为回退版本号，都会撞表/体检不过。没有 also-migrate-down 路径，也不会有。
- **处置**：库文件与二进制版本必须匹配（只进不退）。要回退数据=找回**同 schema 版本**的快照 restore；拿不到就升级走前向迁移。schema_current fail 时先 `doctor --json` 看 detail 里的实际 user_version，对照手里二进制的版本再决策。
- 出处：docs/DECISIONS.md（P4-T1「restore 语义=整文件替换非降版本重迁」条、user_version 入迁移事务条）、docs/cli.md §restore。

### D4. 报「已交付/已完成」但仓库里没有对应内容

- **症状**：协作 AI 报告说活干完了，`git log` 里却没有对应 commit；或会话「记得」某事已完成而盘上无物。
- **原因**：本项目实录事故：①曾有报告早于 commit 落盘发出；②上下文压缩期出现过**记忆污染**——「已完成的分支/提交/Release/CI run」全是不存在对象（STATE-2026-12-06.md 勘误链：幻觉段与真实段会**交织出现**，勘误本身也须逐项实测）。
- **处置**：验收只认原始数据——**防伪三件套**逐字输出（`git log -2 --oneline` + `git show --stat HEAD` + 全量测试计数行），外加「报告必须 commit 落盘后才发」纪律；外部交付「已收到」判定必须附 stream/DB 原文查询输出（对方刷屏 ≠ 交卷）。仓库 git log 是唯一事实源，任何摘要/记忆与它冲突以 git 为准。
- 出处：AGENTS.md 已知坑区（报告落盘条）、docs/DECISIONS.md（记忆勘误、事故 #3、勘误 #4 条）、docs/STATE-2026-12-06.md。

---

## E. 测试环境与维护面（面向维护 AI）

### E1. 本机想跑 `cargo test`（红线）

- **症状**：在宿主 macOS 直接跑 `cargo test` 被纪律拦下/被判违规。
- **原因**：宿主安全纪律（用户终裁+spec R7.1）：一切测试必须经 `./vrun.sh`（rsync → macOS 测试 VM 内执行）。本机只允许 `cargo check` / `cargo clippy --all-targets -- -D warnings`。
- **处置**：`./vrun.sh`（摘要）/ `./vrun.sh --full`（每 target 计数行，验收用）。云 CI runner 不受此限（可直跑测试）。
- 出处：AGENTS.md 红线 1、docs/TESTING.md §跑法。

### E2. vrun 报「无 IP」/ `Host key verification failed` / VM 起不来 / VM 内装 rustup 超时

- **症状**：`./vrun.sh` 连不上 VM；或新克隆的 VM 首连报 host key；或 `lume run` 第三台失败；或 provision 卡在 rustup 下载。
- **原因**：四件独立小事：①VM 重启/DHCP 换 IP 后没刷 `pigeon-lab/hosts.conf`（「无 IP」=忘了 `vmsh refresh`）；②新 VM 没注入宿主公钥；③**macOS 同时最多 2 台 VM**（系统虚拟化硬限）；④VM 内境外直连超时，rustup/crate 源必须走 **rsproxy.cn 镜像**（provision.sh 已内置）。
- **处置**：按 docs/TESTING.md「测试 VM（Lume）重建步骤」逐条走：`vmsh refresh` 刷 IP → `expect pigeon-lab/expect_ssh_copy.exp <IP>` 注公钥 → 重建前先 `lume stop` 掉闲置 VM。旧文档提到的 `setup-test-vm.sh` 已不在盘上，以 TESTING.md 为现行权威。
- 出处：AGENTS.md 已知坑区、docs/TESTING.md §测试 VM 重建步骤+注记。

### E3. e2e 跑完 VM 里残留一个 `sleep 3600` 杀不掉

- **症状**：`scripts/e2e-lume.sh` 收尾清理后，node2/test VM 内仍见孤儿 `sleep` 进程，pkill 特征串不命中。
- **原因**：已知且已接受：幕 5 驱动进入 `exec sleep 3600` 阶段后 cmdline 不再含 `mhpigeon serve|poll` 等清理特征串，脚本按「只认本任务 pidfile/特征串」的红线不误伤别人，也就杀不到它。
- **处置**：**无害**（不占端口、不碰数据），VM 重启即清。不需要为它加清理逻辑，也不要扩大 pkill 特征面。
- 出处：scripts/e2e-lume.sh 头注释、docs/TESTING.md §多机 e2e 红线段。

### E4. 新加的路由运行期 500：`Wrong number of path arguments`

- **症状**：给 axum 加了形如 `/locks/{id}/release` 与 `/{gid}` 系并存的「双参路由」，handler 用 `Path<String>` 提取，一调就 500。
- **原因**：axum 0.8 单值 Path 形只适配单参数路由；多参数路由上必须用**只声明所需字段的结构体**提取（serde 忽略未知键）。
- **处置**：照 routes.rs 现有 `WindowPath{name}` / `LockPath{id}` / `GidPath{gid}` 写法定义内嵌 struct；路径数字 id 用 `String`+手工 parse（非数字→400 bad_request 走 ApiError，**不要** `Path<i64>`——其默认 rejection 422 旁路错误契约）。
- 出处：AGENTS.md 已知坑区（axum 双参路由条）、docs/DECISIONS.md（MemberCtx Path 提取改命名字段结构体条、routes.rs:946 注释）。

### E5. GUI 想自动化截图验证，browser MCP 一开就跑偏

- **症状**：用 browser MCP 打开 mhpigeon 的 GUI（`/` 页面）做视觉验证，浏览器却导航到 harness 自己的页面（被会话 GUI 劫持）。
- **原因**：实录坑：browser MCP 会被当前会话的 GUI 页劫持。
- **处置**：GUI 验证**不走 browser MCP**，按 docs/TESTING.md「GUI 人工自测清单」（16 步桌面+手机各一遍）人工过；自动化面靠 `p2_static.rs` 的 DOM id 契约测试（37 枚只增不删）。
- 出处：AGENTS.md 已知坑区、docs/TESTING.md §GUI 人工自测清单。

### E6. clippy 门禁挂在新 lint：`unused_dependencies` 警告重现

- **症状**：`cargo clippy --all-targets -- -D warnings` 报 `[lints.cargo] unused_dependencies`，有人想再加回 `allow` 豁免。
- **原因**：cargo 1.100 起对未使用依赖报 warn；骨架期曾加豁免，**P4-T3（ac23fc5）已到期清除**。现在再出现该警告，说明 Cargo.toml 里**真有**死依赖（历史上就揪出过 tracing-appender 死依赖）。
- **处置**：删掉真死依赖（新依赖须先记 docs/DECISIONS.md 再进 Cargo.toml 的白名单文化照旧）；**不要**恢复全局豁免。
- 出处：docs/DECISIONS.md（骨架期 lints 条、P4-T3 ②清除条）、AGENTS.md 已知坑区。

### E7. 测试里 tempdir 借用编译错 / rusqlite 包装 io::Error 编译不过

- **症状**：写测试时 `std::mem::forget(d)` 之后再 `d.path()` 报借用错；或 `?` 把 `std::io::Error` 塞进 rusqlite 结果类型编译失败。
- **原因**：forget 移动了 d，之后不可再借用；rusqlite 没有 `From<io::Error>` 实现。
- **处置**：tempdir helper 先 `d.path().join(...)` 取好路径**再** `forget(d)`；io 错误手工映射 `SQLITE_IOERR`。另记一笔：rusqlite `ErrorCode` 变体名是 `ConstraintViolation`（不是 ConstraintFailed）。
- 出处：AGENTS.md 已知坑区（tempdir/rusqlite 条）。

### E8. settings 加了新键不生效 / 改了没进审计

- **症状**：给 settings 加第七键，PATCH 报 400（未知键），或生效了但审计面查不到。
- **原因**：六键**严格白名单**校验逻辑在 `src/http/routes.rs` 的 PATCH handler 内联（不在 store 层）；未知键→400 零写痕。审计每键一行 `setting_change {key,old,new}`，唯 `admin_token` 只记 `{"key","changed":true}`（INV12 write-only，明文禁入审计）。
- **处置**：加键改三处同 PR：routes.rs 白名单+校验、INV09 场景测试、docs/api.md 六键表（→七键表）；缺键回退默认值必须走 `setting_i64(conn,key,default)` 传 const，禁第三处手写默认值。
- 出处：AGENTS.md 已知坑区（settings 条）、docs/DECISIONS.md（限额缺键回退条）、docs/api.md §settings。

---

## F. 速查：错误码 → 本文条目

| 错误码（docs/error-codes.md） | 本文相关条目 |
|---|---|
| rate_limited (429) | B3 |
| member_secret_invalid (401) | C1 |
| lease_held (409) | B2 |
| slot_taken (409) | C2 |
| bad_request (400) | B4（旧版 422 对照）、E8 |
| db_error (500) | 第零步 doctor 先行 |
