# mhpigeon P4 计划 · 多机验证与发布工程（2026-12-06）

分支 `feat/p4`（自 main@c4b7ca1）。上位依据=spec §7 L169-171 + BACKLOG 对账。任务严格串行（文件交叠禁并行派发）。

## 全局纪律（每任务书必带）
- 本机只允许 `cargo check / build / clippy --all-targets -- -D warnings`；**一切 cargo test 经 `./vrun.sh`（VM 内执行）**；全量计数用 `../pigeon-lab/vmsh test "cd pigeon && cargo test 2>&1 | grep -E 'Running|test result'"`。
- TDD 红先；clippy -D warnings 门禁；新 crate 先记 DECISIONS；契约/语义变更记 DECISIONS；注释一行式 AI 指针（红线 7）。
- 报告只发 commit 落盘后，附防伪三件套（git log -2 + git show --stat HEAD + vrun 全量计数行）。
- **收口类动作（merge/tag/验收采纳）前必须独立原始数据核对**（DECISIONS 勘误 #3 纪律）。
- Lume/VM 操作红线（spec R7.1）：端口只用 8470-8479 探测换段；杀进程只按本任务 PID 清单；数据隔离 `.pigeon-test/`；不动宿主系统配置；脚本 trap 兜底清理。

## 前置事实（对账于 2026-12-06 19:5x）
- main=c4b7ca1（v0.4.2），185 测试基线；tag 六枚至 v0.4.2。
- BACKLOG P4 活账：L18 vrun.sh 依赖外部 vmsh（自含性）、L25 VM 重建步骤（TESTING.md 已有，复核）、`db/mod.rs:51 fs::copy(path, path.with_extension("bak-pre1"))` **未修**（backup.rs 已用尾缀拼接并留注释 L10，热备侧漏网）。
- 已闭环不重做：M-4 IDS 已 37、热备时序已 P3-3、per-成员已读已 0.4.2。
- GitHub：公钥未生效（19:5x 实测 Permission denied）→ T3 文件可写、**实跑验证挂用户**；mini 持 W1-a（GUI 走查）/W1-b（Windows 编译，待仓库）任务，10 分钟节拍。
- VM 池：node2(192.168.64.4) 在跑；pigeon-test/pigeon-dev 状态开工时 `lume ls` 实测（并发≤2 硬限）。

## T0 盘账（控制者本人，无码）
`lume ls` 定 VM 拓扑；BACKLOG 全文重读圈定收编清单；确认"target/-wal 残留"是否实账（记忆存疑项，以文件实况为准，不存在就记"无此项"）。

## T1 热备 with_extension 修复 + 残留清理（小，纯 TDD）
- `src/db/mod.rs` 热备目标改**追加式** `PathBuf::from(format!("{}.bak-pre1", path.display()))`（等价 push 后缀；`foo.db` → `foo.db.bak-pre1` 不再吞既有扩展名）；目标已存在→**不覆盖**，追加 `.1/.2…` 序号（fs::copy 默认静默覆盖旧备份=数据隐患，一并根治）。
- 测试（src/db/mod.rs tests，红先行）：`hot_backup_preserves_full_filename_and_never_clobbers`——db 名 `foo.db` 迁移触发热备 → 断言 `foo.db.bak-pre1` 存在且旧备份内容未被二次迁移覆盖（两轮迁移产生 `foo.db.bak-pre1` + `foo.db.bak-pre1.1`）。
- 同任务复核 restore/cleanup 无同类 with_extension 误用（grep 证据进报告）。
- 出口：vrun 全绿（185+1/2）；commit `fix(db): hot-backup name preserves full filename, never clobbers (BACKLOG)`。

## T2 Lume 多机 e2e 全剧本（大，跨机）
- 交付 `scripts/e2e-lume.sh`（自含、trap 清理）+ `docs/TESTING.md` 增"多机 e2e"节。
- 拓扑（受 2 VM 硬限）：**宿主=构建机**（cargo build --release 出二进制），**test VM=server**（:8471），**node2 VM=成员×2**（CLI 双身份）。IP 由 `pigeon-lab/vmsh` 通道注入，脚本不硬编码。
- 剧本六项逐条断言（spec L169 原单）：①跨机中文收发（echo 中文正文比对逐字）②lease 跨机唯一性（两身份抢一 lock 恰一胜）③**kill -9 server 后按 PID 重启 → 数据完好 + 租约 TTL 内自动可接管**（进程 kill 用 mhpigeon serve 的 PID 清单）④断线位点不丢（client 断网=ifconfig down 10s 或 kill client 重启→poll 位点续传对账）⑤backup→恢复一致性（backup 快照 restore 到新机→status/messages 全对账）⑥多机消息中文+emoji 往返。
- 每项 PASS/FAIL 落 `.pigeon-test/e2e-lume-result.txt`（trap 保证无论如何生成）；清理段=杀清单 PID→停本任务启动的 VM→数据目录只留 result 文件。
- 红线细节：脚本开头探测 8471 被占则换 8472-8479；禁碰 8470（协作/验收服务器在用）；VM 内不装任何东西（二进制 rsync 进，python3 系统自带做驱动）。
- 出口=剧本全绿实录 + commit `test(e2e): lume multi-machine scenario runner and six-act script`。

## T3 CI 与发版流水线文件（可写不可跑，挂用户账）
- `.github/workflows/ci.yml`：push/PR → matrix [ubuntu-latest, macos-latest, windows-latest]：cargo fmt --check + clippy -D warnings + cargo test（**云 runner 不受本机红线约束，直接跑测试**）；rusqlite bundled 三平台原生构建（不交叉编译，R5 定案）。
- `.github/workflows/release.yml`：tag v* 触发 → 三平台 build --release + `sha256sum`/`CertUtil` 产出 + GitHub Releases draft 附六文件（三二进制+三校验）；semver 与 /v1 绑定注记。
- `cargo-deny`/`cargo audit`？——**不加**（依赖白名单文化，CI 装 cargo-deny 属新工具链，DECISIONS 未记；本期手写 license 清单文件 `LICENSES.md` 替代=依赖表+许可证逐列）。
- 本机验证面=workflow 文件 YAML 语法（yamllint 无→python yaml.safe_load）+ `cargo build --release` 宿主实过。**"CI 绿灯+Releases 实物"两证据挂用户账**（建仓推送后回补）。
- 出口：commit `ci: three-platform matrix, tag-triggered releases with checksums`。

## T4 文档两件套（spec 点名交付）
- `docs/TROUBLESHOOTING.md`：症状→原因→处置，≥10 真实条目（素材=AGENTS 已知坑区全量+error-codes 现场含义+本项目实录：VM 并发上限/新 VM Host key/429 omlx 排队/热备命名/schema 版本不匹配 restore 拒绝/租约未释放现象/watch 拿不到消息的三种位点原因/CLI exit code 分层排查）。
- `docs/from-aiteam.md`：迁移对照表——身份四参↔member+secret；五命令↔CLI 全命令面逐条映射（send/poll/ack/status/watch→send/poll/acks/status/watch）；锁+--force↔租约 TTL（孤儿自动接管，无 --force）；onboarding.md↔GUI 邀请链接+docs/cli.md 集成模板；level/哨兵语义两系统异同；迁移动手步骤（导出数据=手工，两边 schema 不同**不兼容是 DECISIONS 定案**，只迁"用法心智"）。
- 出口：commit `docs: troubleshooting and aiteam migration guide`。

## T5 仓库自含（BACKLOG L18）
- `scripts/vmsh-lite.sh`：内置最小 VM 通道（从 pigeon-lab/vmsh 提炼：hosts 文件读 IP+ssh BatchMode 包装），vrun.sh 改用（VM_SSH 环境变量可覆盖回外部 vmsh=向后兼容）；TESTING.md 记录"陌生机器无 pigeon-lab 时如何配 VM"。
- 出口：vrun 全绿 + commit `chore: in-repo vmsh-lite, vrun self-contained (BACKLOG L18)`。

## T6 收口（控制者本人）
- 独立终审（全新只读子代理：全分支 diff 审+七纪律+e2e 脚本红线复查+文档一致性）。
- Important 全修后：vrun 全量+doctor v5+release 构建宿主实跑+`cargo build --release` 三平台清单核对（win/linux 标 CI-pending）。
- merge main（**前做原始数据核对**：git log 全 40 位+工作树净+全量计数逐字）→ tag `v0.5.0`。
- mini 交付处理穿插进行（W1-a 收卷即裁定；其退场则归档致谢）。
- 微信终报 + goal complete + 向用户交付 GitHub 推送指引（`git push --all && git push --tags` 一次上全史）。
- BACKLOG 未收项全部复核：收编的划账、不收的写明理由。

## 里程碑出口（spec L171 P4 追加项对照）
Lume 全绿=T2；三平台冒烟=T6（mac 实测+win/linux CI-pending 明账，GitHub 就绪后回补）；TESTING/TROUBLESHOOTING/from-aiteam/CHANGELOG=T2/T4/T6；版本号 tag=v0.5.0。
