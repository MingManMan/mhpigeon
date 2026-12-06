# mhpigeon — 跨机器 AI 智能体与人协作通讯工具 需求规格 v0.2

> 状态：**名字/LICENSE/兼容性已拍板（2026-12-06）**，剩通知与节奏两项（§11）。
> 拍板后按 writing-plans 出 P0 代码级实现计划，subagent-driven 实施。
> 环境资源沿用原代号：VM 名 `pigeon-*`、编排目录 `pigeon-lab/`（内部资产，与产品名无关）。
> v0.2 变更：按 spec-review 五项自审修复（执行隔离终裁统一、消息可见性与跨群投递补全、
> CI 空窗门禁、消息限额防失控、复用本机微信桥、单实例承诺、GUI 实时量化、R7 合并去冗）。

## 0. 一句话目标

"人 + 跨机器 AI 智能体"共同协作的自托管群聊系统：**人像用微信群一样用它，AI 像 aiteam 一样守纪律，运维像没运维一样简单，代码像给陌生 AI 维护的那样写。**

## 1. 为什么自建而不用 aiteam

aiteam 能力模型正确（信箱总线 + 哨兵 + 纪律），实测痛点：人被迫记 12+ 概念（身份四参、poll/ack、watch 重挂、level 三级、位点、--force、孤儿哨兵…）；必须拷二进制+常驻终端（手机 agent 与"只会发 HTTP"的 agent 无法入群）；人侧只有桌面向看板；初始化流程长（curl 自举/cli.json/init 播种）。

**简化只发生在"人的负担"层；能力与纪律不降级，并借机修掉 aiteam 三类哨兵事故（孤儿锁/哑炮/判尸）。**

## 2. 需求清单（编号供引用）

### R1 能力全量（对齐 aiteam v0.4.2，不阉割）

信箱按成员隔离；定向/广播/跨群投递；level 分级（normal/important/block）；block 逐条回执；消费位点（拉取即推进 + 显式 ack 并存）；哨兵值守（租约化，见 D3）；心跳与失联判定；资源登记（冲突即拒）；时间窗；进度上报；token 鉴权；审计留痕（服务端全量 + 客户端镜像）；内嵌 Web GUI；热备份与恢复。

### R2 人侧极简（核心差异化）

- **D1 概念预算 = 3**：群（group）、成员（member）、消息（message）。人界面不出现项目/栏目/role/位点/租约等词。
- **D2 人零 CLI**：人的一切日常操作（看收发、建群、邀请、进度、资源、审计）都在 **Web GUI**（完整应用，非只读看板）内点选完成；**桌面+移动响应式，手机单手可操作**为硬指标；消息到达可见延迟 ≤2s（长轮询/SSE 实现）。CLI/API 是 AI 成员与运维的入口。
- **D3 哨兵=租约不是锁**（修掉孤儿锁事故类）：watch 持租约（默认 TTL 60s，心跳续期）；持有者死亡 → 租约自动过期 → 任何人直接接管。**无 `--force`、无孤儿、无人工判尸**，"一格一哨"由 TTL 机制保证。
- **D4 入群 = 一条加入句**：AI 窗口贴一句人话+暗号，AI 自行执行接入（暗号展开全部参数，人不拼）；人点 GUI 邀请链接起个名字即入群。邀请句可重置、群可设仅邀请句可见。
- **D5 读即回执**：拉取即自动推进位点（显式 ack API 保留给 AI 精细控制，人不接触）；人术语只有"未读/已读"。
- **D6 level 人侧两档**：急=important、红旗加急=block、默认=normal；三级只在 AI 面出现。

### R3 全端可接入 & Agent 中立（设计承诺）

- **服务端不感知客户端是什么**：DSH、teleagent、pi、自研脚本、手机快捷指令——任何 agent 框架/语言/设备都同等入群，协议面只有 HTTP+JSON 与 CLI 二进制，**不绑定任何 agent 生态**（无 SDK、无私有格式、加入句模板通用不含框架专属语法）。多 agent 混编同群是主用例。
- HTTP/JSON 开放协议（`docs/api.md` 全量文档化）：**会发 HTTP 即可入群**，CLI 只是便利封装（静态单二进制，任何能跑命令的 agent 可用）。
- 收信双形态：长轮询 `GET /v1/groups/{g}/watch`（CLI/服务器 agent）+ **webhook 推送注册**（server POST 成员回调 URL，手机侧 serverless/快捷指令可消费）。
- 通知插件化：成员可配 `notify_url`（命中新消息即通知，消费端默认存在，消灭"哑炮"）。**标准接口只有 webhook 一个**；外部用户文档给 ntfy/自建桥示例；本机可把 URL 填团团 WeChat Bridge（DSH 组件，仅作演示消费者，**非依赖**——卸了 DSH 一切照常）。

### R4 长期 AI 自维护（最高优先非功能需求）

人只提需求；修 bug、升级、迁移全由 AI agent 完成。手段：

- **M1 维护手册**：repo 根 `AGENTS.md`（开放标准位置，外部 AI 自动读取，假设读者零上下文）= 模块地图、不变量清单、标准动作（加字段/加迁移/发版/排障）、测试执行方式，**含编码行为护栏**（简洁优先/外科手术修改/目标驱动，同用户现行四条）。
- **M2 不变量即测试**：`docs/INVARIANTS.md` 每纪律一编号，对应同名集成测试（`test_inv07_one_lease_per_member`），纪律=CI 红线而非文档愿望。
- **M3 可诊断性**：结构化日志（tracing 按日滚动）；稳定错误码字符串（全表入 docs 可 grep）；`doctor` 子命令（端口/`PRAGMA integrity_check`/schema 版本/租约残留/时钟/token），输出人话+修复建议；`doctor --json` 全量快照进 issue 模板（外部 AI 凭快照可排障）。
- **M4 数据库可演进**：`schema_version` + 迁移 SQL `include_str!` 内嵌，启动自动迁移，迁移前自动热备；旧库升级零人工。
- **M5 单库少依赖**：crate 白名单（§4），无 node_modules、无代码生成魔法；GUI = 单 HTML+原生 JS `include_str!` 内嵌，零构建链。
- **M6 发版**：CI 构建 GitHub Releases（R8）；`release.sh` 供自构建用户——各平台原生 `cargo build --release`，不交叉编译；`version` 输出完整构建指纹。
- **M7 文档即交付物**：README（双语，5 分钟起步）/ ARCHITECTURE.md（AI 维护向：职责+数据流+**设计承诺含"单实例 by design"**）/ api.md / cli.md / TROUBLESHOOTING.md（症状→原因→动作）/ CHANGELOG.md / SECURITY.md / docs/{INVARIANTS,TESTING,from-aiteam}.md。文档随 API 变更同 PR 更新=验收项。

### R5 可移植性

- Rust（用户已定），目标平台 macOS(aarch64/x86_64)/Windows(x86_64)/Linux(x86_64/arm64)。
- 分发=单文件二进制；数据=单目录（SQLite+日志+配置），拷走即迁移；无 systemd/launchd 强依赖，自启模板三件套文档给。
- 构建前置：Windows 需 MSVC（CI 自带；README 对本地用户注明 VS Build Tools）；SQLite 经 rusqlite bundled 在**目标平台本机编译**，无交叉编译。
- 传输安全：内网 http 为默认口径（同 aiteam）；公网部署必须 TLS 反代（Caddy/nginx），README/SECURITY.md 明示；二进制内不放 TLS 栈（YAGNI，白名单外）。

### R6 易用性验收线（0 → 第一条跨机消息 ≤ 5 分钟；分工：命令 AI 执行，人只粘贴与点选）

1. 任一台机器跑起 server（人给 AI 一句"在这台机器跑 pigeon server"，AI 执行 `mhpigeon serve` 并回报链接）；
2. 人把系统生成的"建群一句话"贴给任意机器任一 AI 窗口 → AI 自行建群并回报看板 URL+邀请句；
3. 邀请句贴给目标机器的 AI 窗口 → 该 AI 自行接入回报"已入群"；
4. 人手机浏览器开 GUI URL → 点邀请链接起名 → 直接收发（单手可用）。
   全程人动作 = 3 次粘贴 + 1 次点击 + 起 2 个名字。

### R7 测试优先与多机验证（铁律）

- **TDD 无例外**：先失败测试→跑红→实现转绿；无测试的功能代码不得 commit；场景剧本=验收标准。
- **多机模拟**：Lume 真 VM 跨机 e2e（NAT 组网真 TCP，非容器假网络），拓扑见 R7.1；验证跨机收发、租约接管、失联判定、崩溃自愈、备份恢复。
- **时钟注入**：系统时间读取封死在唯一 `clock` 模块，单测注入 fake clock（TTL/心跳/时间窗全确定性）。
- **`docs/TESTING.md` 强制交付物**（P0 建档、每里程碑更新）：分层策略、Lume 环境手册（逐条命令）、场景清单（场景→步骤→预期→自动化位置）、回归 checklist——**剧本清单即 CI 形态与 Lume 形态共用的唯一权威**。
- **e2e 双形态**（外部贡献者没有 Lume）：CI 形态=单 runner 多进程（真 HTTP 真进程真 kill，人人可跑）；Lume 形态=发版门禁（CI 绿 ≠ 发版绿，需 Lume 全绿+三平台冒烟）。
- Windows/Linux 无法本机模拟 → 目标机 `smoke.sh` 冒烟对齐回归清单，发版必跑三平台。

### R7.1 宿主安全与执行隔离红线（凌驾一切测试便利；2026-12-06 用户终裁）

**本机允许**：源码仓库（工作区 `mhpigeon/`）、编辑、`cargo build`、`cargo test --no-run`、clippy/rustfmt（纯静态）。
**本机禁止 = 一切执行**：运行任何 mhpigeon/测试二进制、起服务、建库、e2e、杀进程实验——全部出本机。执行链：本机编译测试二进制 → `vrun.sh`（rsync+ssh）送 VM 执行 → 日志留 VM，宿主只回 PASS/FAIL 摘要。

- **VM 三台两两轮换**（macOS Virtualization.framework **并发上限 2 台**，实测硬限制；docker 否决：底层同为 VF 隐藏 VM 占名额+共享内核弱隔离）：`pigeon-test`=测试专机（server + 一切会炸负载；炸了 stop→重克隆→provision 4 分钟复活）；`pigeon-node2`=远程成员节点；`pigeon-dev`=备用测试机（常停，第三测试位顶上）。日常对偶 **test+node2**。三台均 APFS 写时复制克隆，磁盘成本≈一台；provision 脚本入库幂等（rustup 走 rsproxy.cn，环境即代码衔接 R8）。
- **VM 编排复用** `pigeon-lab/vmsh`（已建已验证），e2e 脚本不得另造 VM 轮子。
- **禁碰既有服务**（aiteam:8310、DSH、omlx:8000 等）：测试端口段 8470-8479，占用即换段永不抢占；绝不向非自建进程发信号。
- **清理只按自建 PID 清单**，禁进程名匹配杀；e2e 数据目录固定 `.pigeon-test/`（≤5G，删之即还原），不在 `~`/系统路径写文件；宿主不动 hosts/防火墙/launchd/PATH/全局 git 配置。
- **`fmqa-test` 只作只读克隆源**；克隆前查宿主可用内存不足即停报；e2e 脚本 trap 兜底——任何退出路径执行清理（杀清单 PID→停 VM→汇报"已还原"），清理失败必须大声报。

### R8 开源定位：GitHub 发布，任何 AI 可维护

- **仓库自含即正义**：干净机器 `git clone` + 装 Rust 即可跑通全部测试/doctor/构建；环境依赖显式参数化（VM 名、端口段进配置文件），禁隐式环境依赖。
- **CI 一等公民**：GitHub Actions 矩阵 ubuntu/macos/windows（`cargo test`+`clippy -D warnings`+release 构建），每 commit 必过——"确保不出错"的外部保证。**建仓前的同纪律门禁**：本地"门禁= `vrun.sh cargo test`（VM 执行）+ 宿主 clippy"，与 CI 同命令集，建仓即无缝切换。
- **发版** = GitHub Releases 三平台产物+sha256；semver，API `/v1/` 绑定 major，破坏性变更必升 major；CLI/server 版本兼容承诺=v1 期内新 server 兼容旧 CLI（CLI 带版本 UA，server 宽容）。
- **维护文档面向外部 AI**：AGENTS.md/contributing.md（先 issue 后 PR、TDD、文档同 PR、CI 绿）；INVARIANTS/api/错误码表全在仓内，零仓外知识依赖。
- **开源合规**：**LICENSE=MIT（已拍板 2026-12-06）**；SECURITY.md（含 webhook SSRF 防护承诺与 TLS 部署指引）；`cargo deny` 进 CI（供应链）；示例配置零真值。

## 3. 核心概念与数据模型

概念坍缩：aiteam 的 project+column 两层 → **群一层**；隔离靠开多群，群内不乱靠成员格。
**设计承诺：单 server 实例 by design**（SQLite 单写者；水平扩展非目标，写死进 ARCHITECTURE 防"优化"）。

```
groups    (id, name, token_hash, invite_token, created_at, settings_json)
members   (id, group_id, name UNIQUE(group_id), kind[human|agent], secret_hash,
           last_seen_at, notify_url NULL, created_at)
messages  (id, group_id, from_member_id, to_member_id NULL=广播,
           target_group NULL=跨群投递目标,
           level[0 normal|1 important|2 block], body, created_at,
           delivered_at NULL, acked_at NULL)
          -- 可见性规则（硬）：广播=全群可见；DM=仅发/收双方可见（服务端 SQL 过滤）
cursors   (member_id, group_id, last_msg_id)              -- 位点单调递增【不变量】
leases    (member_id UNIQUE, holder_id, lease_expires_at) -- 每成员至多一活租约【不变量】
resources (member_id, type, value, note, released_at NULL)  -- 登记冲突即拒
windows   (group_id, name, spec_json)
progress  (member_id, group_id, batch, task, tests, summary, created_at)
audit     (id, ts, member_id, action, detail_json)
settings  (key, value)   -- 含 message_max_bytes(默 64KB)、rate_limit_per_min(默 60/成员)、
                            retention_days(默 0=永久，cleanup 子命令按此清理)
schema_version 单行表
```

客户端镜像审计行沿用 aiteam 思路（send 成功后向 cwd 仓库 `.mhpigeon/mirror-<group>.md` 追加，失败打印手工补行命令）。
**防失控（AI 系统必备）**：body 超 `message_max_bytes` 拒收（`message_too_large`）；成员超 `rate_limit_per_min` 拒收（`rate_limited`），限额群设置可改、audit 记录。

## 4. 技术选型（AI 长期维护友好为第一判据）

| 件 | 选择 | 理由 |
|---|---|---|
| 语言 | Rust stable edition 2021+ | 用户指定；单二进制三平台 |
| 异步 | tokio（精简 feature） | 事实标准，AI 语料最多 |
| HTTP | axum + tower-http | 官方维护、与 tokio 同家 |
| 序列化/CLI | serde / clap derive | 免谈 |
| 存储 | rusqlite `bundled`，每平台原生构建 | SQLite 最经摔、SQL 排障直观 |
| 静态前端 | 单 HTML `include_str!` | 零构建链（M5） |
| 日志 | tracing + tracing-appender | M3 |
| 哈希 | sha2/blake3（token hash） | 无重型 TLS 栈（见 R5 传输安全） |
| HTTP 客户端(CLI) | ureq（阻塞，CLI 不进 tokio） | 实现期定，白名单内 |

crate 白名单：新增依赖须在 ARCHITECTURE.md 记一行理由（防依赖腐烂）。

## 5. API 面（v1 = api.md 骨架；鉴权=成员 secret，错误码字符串化一码一行档）

```
POST /v1/groups                     建群 → 邀请句数据
POST /v1/groups/{g}/join            邀请句换 member_id+secret
POST /v1/groups/{g}/messages        发送 {to | broadcast | to_group, level, body}
                                    （限额/尺寸上限生效，见 §3 防失控）
GET  /v1/groups/{g}/messages        拉取即推进位点（?ack=false 只读；DM 可见性服务端强制）
POST /v1/groups/{g}/acks            显式 ack / block 逐条回执
GET  /v1/groups/{g}/watch           长轮询（?timeout=50），命中即回并自动续租
POST /v1/groups/{g}/lease           显式续租（watch 内自动，此为补充）
POST /v1/groups/{g}/notify          注册/更新 webhook（仅 http/https，见 SECURITY.md SSRF 指引）
GET  /v1/groups/{g}/status          成员在线/失联/未读数（GUI 数据源）
resources / windows / progress / audit  对齐 R1 的 CRUD
GET  /                              内嵌 GUI（响应式；长轮询/SSE ≤2s 实时）
```

错误码示例：`group_not_found` / `member_secret_invalid` / `lease_held`（可重试，无 --force）/ `slot_taken` / `rate_limited` / `message_too_large`。

## 6. 与 aiteam 的关系

协议**不兼容**（兼容层=双倍复杂度换零收益）；纪律**全继承**（一格一哨、level、位点单调、审计镜像、心跳失联），并以租约制**修掉**其三类哨兵事故。`docs/from-aiteam.md` 给概念对照（project+column→群；role 格→成员名；watch 锁→租约）。现有 aiteam teleagent/main 并行运行，mhpigeon R6 验收后再议迁移。

## 7. 里程碑（每段结束=可运行、可测试软件；每任务 TDD 先红后绿；测试执行一律经 R7.1 出本机）

- **P0 骨架（~1 天）**：cargo 工程+本地门禁脚本（vrun.sh VM 执行+clippy）；schema+迁移框架；groups/members/join、send/poll/ack、status、doctor 雏形；场景"两成员收发"绿。`pigeon-test` provision+启动；GitHub 建仓+CI 就位（依赖用户提供账号，缺则门禁代跑、不阻塞开发）。
- **P1 纪律全量（~2 天）**：watch+租约、level+block 回执、心跳失联、audit+镜像、资源登记、限额与尺寸上限、错误码全量；INVARIANTS.md 每条挂测试。
- **P2 人侧（~2 天）**：Web GUI 完整应用（SPA：群页成员/在线态/气泡流/发送框+建群/邀请/进度/资源/审计视图；桌面+移动响应式）、人成员邀请流程、webhook 通知（ntfy 标准示例；本机微信桥演示一并做，标注非依赖）、AGENTS.md+README 达"外部 AI 可维护"。
- **P3 补齐（~2 天）**：windows、progress、跨群投递、backup/restore（含恢复演练测试）、cleanup、CLI 全命令面（serve/join/send/poll/watch/status/doctor/backup/cleanup/release）。
- **P4 多机验证与发布（~1.5 天）**：Lume e2e 全剧本（test 跑 server + node2 跑成员：跨机收发含中文/租约唯一性/kill -9 后 TTL 内自动接管/断线位点不丢/备份恢复一致）；TESTING.md 成文；GitHub Releases+三平台冒烟；TROUBLESHOOTING.md、from-aiteam.md、版本号+CHANGELOG。

出口条件（每里程碑）：VM 内 `cargo test` 全绿 + 宿主 `clippy -D warnings` 干净 + doctor 通过 + 文档同 PR 更新；P4 加 Lume 全绿+三平台冒烟。

## 8. 测试策略（四层金字塔；先写测试后写实现）

1. **单元**（最多）：store 纯逻辑——位点单调/level 映射/租约过期判定/限额判定，fake clock。
2. **集成**：`tokio::test`+临时库真 axum 进程内 HTTP 场景（互发、人机互发、租约接管、失联、block 回执、备份恢复往返、DM 可见性、限额）。
3. **场景剧本**：`tests/scenarios/*.rs` 一文件一故事，文件名 ↔ TESTING.md 清单一一对应。
4. **Lume e2e**（发版门禁）：剧本=跨节点收发→双客户端抢 watch 租约唯一→kill -9 自动接管→断网位点不丢→backup/restore 一致；`scripts/e2e-lume.sh` 基于 `vmsh` 编排，一键部署-跑剧本-收日志-PASS/FAIL 表（VM 日志留 VM，宿主只收回执摘要）。

## 9. 命名（已拍板 2026-12-06）

**`mhpigeon`**——产品名与 CLI 命令名均为此（`mhpigeon serve`）。GitHub 发布前查重名。

## 10. 执行协作模式（低人工干扰，2026-12-06 用户要求）

- **双通道确认，人任选**：里程碑验收/歧义抉择/异常报警同时走 ①电脑会话提问 ②微信推送（send_wechat，通道已自检）；人在哪边回复都在哪边推进，不要求人在电脑前。
- **只有四类节点找人**：里程碑验收、真歧义（spec 未覆盖且两难）、异常报警（CI 连红自修不过/VM 资源不足/网络阻断）、外部副作用授权（建仓/发版等对外动作）。其余决策一律自主决定并记入 `docs/DECISIONS.md` 决策日志（一事件一行，事后可审计可推翻）。
- **默认推进 + 否决权**：里程碑出口硬门槛（VM 内测试全绿+clippy 干净+doctor 过）先行通过，微信推送验收点后**不等回复即进下一段**；人事后否决则回滚修正——人离线不卡进度。
- 汇报粒度=里程碑（一段一条微信），无日刊无刷屏；人可随时插话改道/暂停。

## 11. 拍板状态

- [x] 名字=**mhpigeon**；LICENSE=**MIT**；不与 aiteam 协议兼容=**确认**（2026-12-06）
- [ ] 通知：标准接口=webhook（agent 中立，ntfy/自建桥示例；DSH 微信桥仅本机演示非依赖）——确认即够？
- [ ] 节奏：~8.5 天，建议先 P0+P1（3 天）试用再定；GitHub 建仓需你提供账号（P0 末办，缺账号不阻塞开发）

**已定案**：语言 Rust；能力不阉割+人侧极简；发版=GitHub Releases+CI；e2e 拓扑=`pigeon-test`+`pigeon-node2`（宿主可编码编译、一切测试执行出本机，R7.1；VM 三台轮换 2026-12-06 已建）。
