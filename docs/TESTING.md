# 测试体系与环境手册（docs/TESTING.md）

## 四档测试体系

| 档 | 位置 | 数量 | 特征 |
|---|---|---|---|
| 单元 | `src/**` `#[cfg(test)]` | 76 | 纯函数/store 层，MockClock 注入，无网络 |
| 集成 | `tests/smoke_http.rs` + `tests/cli_doctor/cli_post/cli_backup/cli_cleanup/cli_client.rs` | 19 | 真 HTTP 随机端口+子进程 e2e：冒烟 1、doctor 1、post 两件套 4、backup/restore 4、cleanup 5、CLI 客户面全脚本 4 |
| 剧本 | `tests/scenarios/*.rs` | 73 | 一文件一故事，端到端验收（下表），共享 `tests/common` TestApp+MockHook |
| VM 门禁 | `vrun.sh` | — | 本机禁跑测试，rsync→macOS VM 内 `cargo test`（宿主安全纪律） |

合计 **185 全绿**（0.4.2 per-成员已读基线）。一致性哨兵：`error.rs::all_error_variants_match_docs_table`（错误码表=代码）、`store/mod.rs::settings_seed_matches_rust_defaults`（seed=const）、`p2_static.rs`（GUI DOM id 契约，只增不删）。

## 跑法（三行）

```bash
./vrun.sh            # 全量，摘要
./vrun.sh --full     # 全量，每 target 计数行（验收用，cargo 退出码穿透）
VM=node2 ./vrun.sh   # 换 VM（VM 名=vmsh 的 <dev|test|node2>）
```

## 测试 VM（Lume）重建步骤

资产在仓库内 `.lab/`（**本机专用，.gitignore 不入公开仓**，vmsh/provision.sh/expect_ssh_copy.exp/hosts.conf/known_hosts），VM 磁盘在 `~/.lume`。形态：macOS VM，8 CPU / 8 GB / 80 GB 盘，NAT（192.168.64.x），用户 `lume`（密码 `lume`）。

```bash
lume clone <某台装好 macOS 的源 VM> pigeon-test   # 克隆（lume v0.6.1 位置参数）
lume run pigeon-test &                            # 启动，等登录桌面
.lab/vmsh refresh                        # 刷新 hosts.conf 里各 VM 当前 IP
.lab/vmsh test 'bash -s' < .lab/provision.sh   # 装 CLT+rustup，幂等
expect .lab/expect_ssh_copy.exp $(grep "^pigeon-test=" .lab/hosts.conf | cut -d= -f2)  # 注宿主公钥
cd mhpigeon && ./vrun.sh                          # 首次全量编译+跑绿
```

注记：
- **macOS 同时最多 2 台 VM 运行**（系统虚拟化限制）——重建期间先 `lume stop` 掉不用的。
- VM 内 rustup/crate 源走 **rsproxy.cn 镜像**（provision.sh 已内置环境变量）；境外直连会超时。
- VM 重启/DHCP 换 IP 后先 `vmsh refresh` 再跑测试（报"无 IP"就是忘了这步）。
- 仓库 `AGENTS.md` 旧提到的 `setup-test-vm.sh` 已不在盘上，以上即现行权威步骤（2026-12-06 核对）。

## 多机 e2e（Lume 双 VM 六幕剧本）

真·跨机场景验证：test VM 跑 server，node2 VM 跑成员侧 CLI，全链路真 TCP+真 HTTP。脚本=`scripts/e2e-lume.sh`（仓库内，自含、可重复跑），前提=两台 VM 运行中 + `cargo build --release` 已出 `target/release/mhpigeon`。

```
        宿主 macOS（零监听端口，只跑短命 ssh 中继=与 vmsh 同性质）
        │ relay.py（脚本子进程，EXIT 杀）
        │   ├── ssh → test VM   ：while-nc → 127.0.0.1:8471（server，自愈重连）
        │   └── ssh → node2 VM  ：relayd.py 监听 127.0.0.1:18471（成员 CLI --url 指这里）
   test VM (192.168.64.5)                node2 VM (192.168.64.4)
   mhpigeon serve :8471  ←── 隧道 ──→  mhpigeon join/send/poll/lock/status
   ~/pigeon-e2e/e2e.sqlite             ~/pigeon-e2e/{cred.json,mhpigeon,relayd.py}
```

**为何走 ssh-stdio 中继**：Lume/VZ NAT 下 VM↔VM 直接 TCP 互不可达（2026-12-06 实测：同网段全端口 timeout，非防火墙）。relayd↔while-nc 两端仍是真 socket，kill -9/重启/位点等被测语义不受影响。

六幕（每幕独立断言 `ACT<n> PASS|FAIL <证据>`，末行 `RESULT PASS|FAIL`）：

| 幕 | 验什么 | 关键证据 |
|---|---|---|
| 1 | 建群（POST /v1/groups）+ e2eA/e2eB 跨机 join | member_id 1,2 + 64hex secret |
| 2 | 中文+emoji 跨机收发 | 正文 **utf-8 逐字节 hex 相等**（含 🎯 与 ——） |
| 3 | 资源锁跨成员争用 | 并发 `lock acquire` 恰一胜一败，败方 409 `slot_taken` |
| 4 | kill -9 server 数据完好 + lease TTL 接管 | 重启后成员/正文/watching 完好；**lease 是 per-成员位**（store/leases.rs）：kill 前后同成员位 holder 持久，TTL(15s) 到期换 holder 成功=无孤儿租约 |
| 5 | 消费位点跨进程持久 | driver poll 后 kill -9 → 新进程 poll 只拿新发一条，旧不重发 |
| 6 | backup→跨机 rsync→restore | restore 内联 doctor ok；node2 本地起服 status 对账 + messages 表 sha256 两侧一致 |

```bash
./scripts/e2e-lume.sh          # 全跑；结果=宿主 .pigeon-test/e2e-lume-result.txt + VM 内留副本
E2E_RESULT_OUT=/tmp/r.txt PIGEON_LAB=/path/.lab ./scripts/e2e-lume.sh   # 可覆盖项：VM_SSH/VM_RSYNC/BIN/TEST_IP/NODE2_IP
```

红线与环境纪律：宿主**零监听端口、零动既有进程**（VM 内 kill 一律走 VM 侧执行——VM pid 拿到宿主上 kill 是错误且危险动作）；server 端口仅 test VM 8471（占则 8472-8479 脚本自探）；VM 内数据全部隔离 `~/pigeon-e2e/`，重跑前脚本自动 rm 重建，跑完**保留不删**供复盘；进程清理只认本任务 pidfile/pkill 特征串（`mhpigeon serve|poll`、`relayd.py`）。已知不可杀残留：幕5 driver 进入 `exec sleep 3600` 阶段后 cmdline 不含特征串，孤儿 sleep 无害（不占端口/数据），VM 重启即清。

## 场景清单（一文件一故事 ↔ 本表一一对应）

| 文件 | 故事 | 钉死语义 |
|---|---|---|
| two_member_chat.rs | 双人收发全验收 | INV01/02/03 主链、`?ack` 严格解析 |
| p1_watch.rs | 租约+长轮询收信 | INV05 一格一哨、409、TTL 接管 |
| p1_block.rs | level=2 双侧挂账 | INV07 ack 同清、广播任一 ack 闭环 |
| p1_audit.rs | 审计流水 | INV08 十动作、正文永不入审计、游标分页 |
| p1_locks.rs | 资源登记/释放 | INV06 单持有、403 防冒抢、被拒不落痕 |
| p1_settings.rs | 限额动态化 | INV09 校验先于写入、每键审计、实时生效 |
| p2_stream.rs | 流式收信 | INV11 零位点、秒回、DM 可见性、超时窗 |
| p2_webhook.rs | 通知注册/投递/退避 | INV10 at-least-once、dead 终态、SSRF 开关 |
| p2_progress.rs | 进度上报 | 每人最新、校验、跨组隔离 |
| p2_backlog.rs | 422 收编+在线窗 | 反序列化统一 400、settings 未知键 400、online_window_s |
| p2_static.rs | GUI 静态契约 | `/`=index、no-store、零外联、DOM id 数组 |
| p4_reads.rs | per-成员已读契约 | 三人独立账/互不覆盖/入群回填/my_unread_by_them 可见性域 |
| p2_secrets.rs | admin_token 面 | INV12 不回显不入审计明文、503/401 序 |
| p2_invite_reset.rs | 邀请轮换 | admin Bearer、旧码 401、audit by=admin |
| **p2_full_chain.rs** | **全链大剧本** | P0+P1+P2 一条链 + audit action 子序列收尾 |
| p3_windows.rs | 时间窗声明面（4 测试） | PUT/GET/DELETE 回环+同名覆盖、非法 spec_json 400 零写痕、删窗先 404 群后 403 本人+幂等 200、审计成对且 detail 不含 spec 正文 |
| p3_cross_group.rs | **跨群投递六场景** | INV13 全集：cg01 B 可见 / cg02 源群零行零位点 / cg03 无同名 404 零留痕 / cg04 双审计成对逐字 / cg05 fan-out 只在目标群 / cg06 限额按 B 桶计 |
| p3_invite_share.rs | invite 展示闸（6 测试） | 第六键值域 400、缺省开+六键快照回显、切换审计成对、成员面零回显点实态、键 0 下 join 不受闸、admin reset 不掩蔽 |

集成档 CLI e2e 文件：`cli_doctor.rs`（--json 退出码）、`cli_post.rs`（成功镜像/传输失败零残留/401 零镜像/record-failure SEND-FAILED 行）、`cli_backup.rs`（快照-写入-回灌三段演练/覆盖护栏/缺源人话/垃圾源 doctor fail）、`cli_cleanup.rs`（dry-run→yes 混群+孤儿、**INV14** 未回执 block 幸存+cursors 逐字节等、retention 0/缺键 no-op、--days 越界、审计每群一行）、`cli_client.rs`（join→send→poll→status→locks→watch 全脚本人读面、跨群 forwarded_to、--json 透传+--no-ack 不推位点、错 secret exit 1 人话+补录行）。

## GUI 人工自测清单（1 分钟动线；桌面 + 手机各一遍）

前置：`cargo run -- serve --db /tmp/g.sqlite`（或 release 二进制），群已建、邀请链接已从建群页复制。

| # | 动作 | 预期现象 |
|---|---|---|
| 1 | 桌面浏览器开 `http://<host>:8470/` | GUI 加载；断网也能开（零外联资源） |
| 2 | 粘贴邀请链接入群（或 token+昵称 join） | 进消息页；URL 变 `#/g/<gid>` |
| 3 | 发一条普通消息 | 自己气泡立即出现；另一端在线时 ≤2s 内流式收到 |
| 4 | 发一条 level=2（勾选 block） | 对方端顶部红条挂账出现 |
| 5 | 对方点红条上 ack | 红条消失；发送端挂账计数同时清零 |
| 6 | 成员页看在线态 | 活跃成员亮；静默超过在线窗（默认 90s）变灰点 |
| 7 | 进度页提交一条进度（text+pct） | 全员进度列表出现你的最新行 |
| 8 | Webhook tab 填 `https://ntfy.sh/<topic>` 保存 | 回显所存 url；手机端 ntfy 订阅同 topic 后收信即弹通知 |
| 9 | Admin tab 设 admin_token 并保存 | 回显 `***`（永不回明文）；刷新仍 `***` |
| 10 | 同页开审计视图 | 能看到 action 流水；未设 token 时提示 503/需配置 |
| 11 | 手机浏览器开同一邀请链接，重复 2-5 | 布局自适应窄屏；动线一致 |
| 12 | 顶栏语言按钮切 EN/中文各一眼 | 全部文案切换；刷新后语言保持 |
| 13 | 其他成员发一条普通消息后看成员页 | 该行「对方未读」=1；**本端**读到后减 1——只记自己的账，他人已读不影响本端计数 |
| 14 | 成员页看他人行的「对方未读」 | =我发的、TA 没读的条数（含广播，不含 TA 看不见的私信=不挂死账）；TA 端读后回本端刷新应 -1 |
| 15 | 刷新页面首次打开消息流 | 历史旧消息不被静默自动已读（首轮豁免）；「对方未读」不会因本端首刷而掉 |
| 16 | 发 level=2（block）消息，另一端停留消息页 | **红条不自动消失**——block 永不被自动已读，必须人工 ack |
| 17 | 首页未入群态「创建群组」卡：输入群名→「建群」 | 显示邀请链接+邀请码，「复制」可复制；下方入群卡的邀请码/群 ID 已自动预填、光标停在昵称框——起个名字点「加入」即成为新群首成员 |
| 18 | 对 AI 或终端跑 `mhpigeon create-group --url <服务器> --name <群名>` | 人话三行（group_id/invite_token/join_url）；把 join_url 直接发到自己手机浏览器点开=入群页就绪，填昵称即入群 |

桌面/手机任一步不符=GUI 回归，记 issue 附截图与浏览器版本。

## 回归 checklist（发布/合分支前）

1. `./vrun.sh --full` 全绿且计数=168（单元 76 / scenarios 73 / 集成 e2e 19）。
2. `cargo clippy --all-targets -- -D warnings` 零警（本机跑）。
3. `cargo run -- doctor --db <生产库副本> --json` 只读体检通过（INV04）。
4. 上表 GUI 人工清单桌面+手机各一遍。
5. 改动读路径 → INV02 站点全集比对（INVARIANTS.md）；改错误码 → error-codes.md 同 PR。

## 陌生机器配 VM 测试通道（vmsh-lite，零外部 lab 依赖）
测试通道只需要三样：①ssh 可达的 Linux/macOS VM ②`~/.pigeon-vm/hosts` 一行 `test=<ip>`（可用环境变量 VM_HOSTS 换路径）③该 VM 的 host key 进 `~/.pigeon-vm/known_hosts`（`ssh-keyscan -H <ip> >> ~/.pigeon-vm/known_hosts`）+ 免密（`ssh-copy-id lume@<ip>`）。VM 内装好 rustup/cargo 即可 `./vrun.sh`。VM_SSH=<外部工具路径> 可指回外部工具，但须实现 `sshopt` 子命令（外部旧版 vmsh 无此子命令——vrun 遇 sshopt 失败自动回退内置默认 ssh 选项不崩，但 known_hosts 以回退默认生效可能与外部工具行为不同，建议直接用 lite）。Lume 环境提示：VM 间 NAT 隔离互不可达（见「多机 e2e」节），单机测试通道不受影响。
