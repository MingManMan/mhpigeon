# mhpigeon 维护者手册（AI 必读）

单二进制多 agent 群聊服务器：Rust + axum + rusqlite(bundled) + 单 SQLite 文件。上位规格在仓库外（当前 workspace 的 mhpigeon-spec.md），本文件自足可用。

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
```

## 分层地图
`store/`=纯 SQL（零 axum 知识，签名收 `&Connection`+`&dyn Clock`）→ `http/`=axum 路由+MemberCtx 鉴权提取器（每 handler 恰一次 `db.lock()`）→ `main`=clap。`db::open`=WAL+迁移+迁移前热备（`<stem>.bak-pre1`）；`doctor`=只读体检，承诺零写入。
- `webhook.rs`=outbox worker：1s tokio tick；**两个取锁段**（SELECT due 段 / 回写结果段）之间绝不持锁——中间只跑 `spawn_blocking` 网络投递，绝不持锁跨 sleep；两个锁段也禁与 handler 的锁临界区交叉持锁（单写者锁全局唯一）。settings 校验在 `http/routes.rs` 内联（无独立 store/settings.rs 模块）。
- GUI=`http/static/index.html` 单文件，`include_str!` 编入二进制（零外联资源，no-store 下发）；DOM id 契约由 `tests/scenarios/p2_static.rs` 的 IDS 数组锁死——**只增不删**，删改 id=契约破坏。

## 已知坑（勿重踩）
- macOS VM 并发上限 2；VM 内 rustup 走 rsproxy.cn 镜像；新 VM 需注公钥（expect_ssh_copy.exp）+`vmsh refresh` 刷 IP——权威步骤在 docs/TESTING.md（旧 setup-test-vm.sh 已不在盘上）。
- 测试里 tempdir helper：先 `d.path().join()` 再 `std::mem::forget(d)`（forget 移动 d 后不可再借用）。
- rusqlite 无 `From<io::Error>`（手工映射 SQLITE_IOERR）；ErrorCode 变体名是 `ConstraintViolation`。
- cargo 1.100 新 lint：Cargo.toml 的 `[lints.cargo] unused_dependencies="allow"` 为骨架期遗留，依赖全部就位后评估移除。
- 报告必须**commit 落盘后**才发（曾有报告早于落盘事故）；报告附防伪三件套逐字输出：`git log -2` + `git show --stat HEAD` + vrun 全量计数行。
- browser MCP 会被本会话 GUI 页劫持（导航到 harness 自己的页面），GUI 视觉验证不走 browser MCP，走 TESTING.md 人工自测清单。
- settings 五键校验逻辑在 `src/http/routes.rs` 的 PATCH handler 内，不在 store 层；加键改这里+INV09 测试。
