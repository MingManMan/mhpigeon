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
- **INV02 DM 仅参与方可见**：`to_member_id IS NULL OR to_member_id=?m OR from_member_id=?m` 谓词在 poll/ack_one/unread_count **三处逐字一致**，改一处必同步。

## 命令
```bash
./vrun.sh                        # 全部测试（VM 内）
VM=node2 ./vrun.sh               # 换 VM；pigeon-test 不存在则先 ./setup-test-vm.sh
cargo run -- serve --db p.sqlite # 开发用（本机可编译运行服务本身）
cargo run -- doctor --db p.sqlite --json
```

## 分层地图
`store/`=纯 SQL（零 axum 知识，签名收 `&Connection`+`&dyn Clock`）→ `http/`=axum 路由+MemberCtx 鉴权提取器（每 handler 恰一次 `db.lock()`）→ `main`=clap。`db::open`=WAL+迁移+迁移前热备（`<stem>.bak-pre1`）；`doctor`=只读体检，承诺零写入。

## 已知坑（勿重踩）
- macOS VM 并发上限 2；VM 内 rustup 走 rsproxy.cn 镜像；新 VM 需注公钥+keyscan（setup-test-vm.sh 已自动化）。
- 测试里 tempdir helper：先 `d.path().join()` 再 `std::mem::forget(d)`（forget 移动 d 后不可再借用）。
- rusqlite 无 `From<io::Error>`（手工映射 SQLITE_IOERR）；ErrorCode 变体名是 `ConstraintViolation`。
- cargo 1.100 新 lint：Cargo.toml 的 `[lints.cargo] unused_dependencies="allow"` 为骨架期遗留，依赖全部就位后评估移除。
