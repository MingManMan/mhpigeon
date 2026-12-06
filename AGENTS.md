# mhpigeon 维护者手册（AI 必读）

单二进制多 agent 群聊服务器：Rust + axum + rusqlite(bundled) + 单 SQLite 文件。上位规格在 `docs/SPEC.md`（已入库），通用工作方法在 `docs/METHODS.md`，本文件自足可用。

## 红线（违反=返工）
1. **本机禁跑 `cargo test`**——一切测试经 `./vrun.sh`（rsync→测试 VM 内执行，宿主安全纪律）。本机只允许 `cargo check` / `cargo clippy --all-targets -- -D warnings`。
2. **clippy `-D warnings` 是门禁**，提交前必过。
3. **时间只走 `crate::clock::Clock`**（注入式；测试用 MockClock）。生产代码出现 `SystemTime::now()` 即错。
4. **HTTP 错误只走 `ApiError`**（稳定字符串码 → JSON `{"error":code}`）。新增错误码：error.rs 加变体 + code/status + 两个 error 测试各加断言。
5. **新依赖（crate）须先记 `docs/DECISIONS.md`** 再进 Cargo.toml（白名单文化）。
6. 契约/语义变更必须记 `docs/DECISIONS.md`（一事件一行），无记录的漂移=流程违规。
7. **代码注释只写给维护者 AI**：只写「为什么/约束/不变量站点指针」且一行到位（如 `// INV02 谓词第四处`、`// 绝不持锁跨 sleep`）；不写语法讲解、教程性、面向人的说明（用户不读 Rust，人读文档不读代码注释）。自明代码不配注释。

## 不变量（每条有命名测试，改读路径前先读 INVARIANTS.md）
- **INV01 位点单调**：poll 消费位点只进不退（UPSERT MAX 语义）；`acks` 回执不推进位点；`?ack` 仅认 true/false 其余 400。
- **INV02 DM 仅参与方可见**：`to_member_id IS NULL OR to_member_id=?m OR from_member_id=?m` 谓词**全形五处逐字一致**（poll/stream/ack_one/unread_count/blocks_pending_as_receiver，均在 store/messages.rs），改一处必同步。
- **INV07 per-成员回执（0.4.2 起）**：回执单一事实源=`msg_reads(member_id,message_id)`；消息行 `acked_at` 列**冻结恒 null**（D-READ-d，勿删列勿复用勿断言）；「对方未读」=我发∧对方可见∧对方无读行（B 裁定：不可见不挂账）；改账目口径前先读 INVARIANTS.md INV07/INV14 行。
- **INV10 webhook 至少一次**：入队与 send 同锁段原子；投递失败指数退避至多 5 次→dead 终态；`GET notify/outbox` 可观测。
- **INV11 stream 永不触碰消费位点**：stream 全程零 cursors 写入（纯 SELECT），与 poll 互不干扰。
- **INV12 admin_token write-only**：任何 GET 回显 `***`/null、审计 detail 只记 `{"key","changed":true}`、明文绝不落库外泄面。

## 命令
```bash
./vrun.sh                        # 全部测试（VM 内，摘要）
./vrun.sh --full                 # 同上但输出每 target 计数行（复核总量/clippy 门禁后验收用）
VM=node2 ./vrun.sh               # 换 VM；pigeon-test 不存在则按 docs/TESTING.md「VM 重建步骤」
cargo run -- serve --db p.sqlite # 开发用（本机可编译运行服务本身）
cargo run -- doctor --db p.sqlite --json
cargo run -- poll --url http://127.0.0.1:8470 --group <gid> --member <id> --secret <s>
# CLI 客户面（P3-5）：join/send/poll/watch/status/locks(+lock acquire/release)——
# 全命令语法/默认值/退出码分层(0/1/2)=docs/cli.md；API 面=docs/api.md
```

## 分层地图
`store/`=纯 SQL（零 axum 知识，签名收 `&Connection`+`&dyn Clock`）→ `http/`=axum 路由+MemberCtx 鉴权提取器（每 handler 恰一次 `db.lock()`）→ `main`=clap。`db::open`=WAL+迁移+迁移前热备（`<全文件名>.bak-pre1[.N]`，不覆盖）；`doctor`=只读体检，承诺零写入。
- `webhook.rs`=outbox worker：1s tokio tick；**两个取锁段**（SELECT due 段 / 回写结果段）之间绝不持锁——中间只跑 `spawn_blocking` 网络投递，绝不持锁跨 sleep；两个锁段也禁与 handler 的锁临界区交叉持锁（单写者锁全局唯一）。settings 校验在 `http/routes.rs` 内联（无独立 store/settings.rs 模块）。
- GUI=`http/static/index.html` 单文件，`include_str!` 编入二进制（零外联资源，no-store 下发）；DOM id 契约由 `tests/scenarios/p2_static.rs` 的 IDS 数组锁死（37 枚）——**只增不删**，删改 id=契约破坏。
- `cli/`=CLI 全实现四块：`mod.rs`（post send/record-failure 两件套+镜像行格式——格式由本文件单测逐字钉死，改格式=改契约须记 DECISIONS）、`backup.rs`（checkpoint→copy 快照；restore 内联 doctor 体检不过 exit 1）、`cleanup.rs`（dry-run 默认/`--yes` 真删，INV14；天数缺省读 settings.retention_days）、`client.rs`（join…lock 全客户命令面，共享 `req` helper：HTTP 总超时 35s/connect 3s，非 2xx 打人话错误+hint 表对照 docs/error-codes.md，`--json`=透传 API JSON）。
- `store/windows.rs`=时间窗声明面（PUT 以 `(group_id,name)` UPSERT、spec_json 只保证合法 JSON 语义留给生态、DELETE 先 404 群后 403 本人）——**零行为耦合**：不拦截投递不影响 online（DECISIONS P3-1）。
- `store/cleanup.rs`=保留期候选/删除唯一谓词源 `candidate_where`（plan/purge 别名限定同源生成，INV14），audit cleanup 与 DELETE 同事务。

## 已知坑（勿重踩）
- macOS VM 并发上限 2；VM 内 rustup 走 rsproxy.cn 镜像；新 VM 需注公钥（expect_ssh_copy.exp）+`vmsh refresh` 刷 IP——权威步骤在 docs/TESTING.md（旧 setup-test-vm.sh 已不在盘上）。
- 测试里 tempdir helper：先 `d.path().join()` 再 `std::mem::forget(d)`（forget 移动 d 后不可再借用）。
- rusqlite 无 `From<io::Error>`（手工映射 SQLITE_IOERR）；ErrorCode 变体名是 `ConstraintViolation`。
- cargo 1.100 新 lint：Cargo.toml 的 `[lints.cargo] unused_dependencies="allow"` 为骨架期遗留，依赖全部就位后评估移除。
- 报告必须**commit 落盘后**才发（曾有报告早于落盘事故）；报告附防伪三件套逐字输出：`git log -2` + `git show --stat HEAD` + vrun 全量计数行。
- browser MCP 会被本会话 GUI 页劫持（导航到 harness 自己的页面），GUI 视觉验证不走 browser MCP，走 TESTING.md 人工自测清单。
- settings 六键校验逻辑在 `src/http/routes.rs` 的 PATCH handler 内，不在 store 层；加键改这里+INV09 测试+docs/api.md 六键表。
- axum 双参路由（如 `/locks/{id}/release` 与 `/{gid}` 系并存）提取器律：Path 提取必须用**只声明所需字段的结构体**（`Path<LockPath{ id }>` / MemberCtx 的 `GidPath{ gid }`，serde 忽略未知键）；直接 `Path<String>` 在双参路由上 500 "Wrong number of path arguments"——新路由照 routes.rs 现有 WindowPath/LockPath 写法（routes.rs:946 注释）。
