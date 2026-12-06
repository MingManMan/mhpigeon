# BACKLOG（已知限制与 P2 台账）

终审/评审留档，按优先级排列。修任一条前先读 `docs/DECISIONS.md` 相关行与 `AGENTS.md` 红线。

## 行为面（P2 处理）
- **422 旁路**：axum `Json` 体反序列化失败回 `422 {"detail":...}`，非 ApiError `{"error":code}` 契约（全端点字段级缺失统一受影响）。方案=custom rejection 包装 Json extractor。终审 Important-5，测试已钉死现状（p1_locks.rs）。
- **限额 per-group 化**：现全局 settings（表无 gid 列）；PATCH 走群路由仅为鉴权+审计定位。DECISIONS 已记"收紧留 P2"。
- **settings 改动人权限**：P1 任何成员可改（audit 留痕即控）；P2 考虑仅群主/白名单。
- **未知键静默忽略**：PATCH settings 请求体 serde 只认两键，多余键被吞不 400。可加 `deny_unknown_fields`。
- **online 窗口**：status `online` 90s 硬编码常数（routes.rs），无负向测试；考虑进 settings。

## 工程面（边缘场景，出现再修）
- **pragma_update 在 commit 后**（db/mod.rs）：断电落在 commit~版本推进之间，重跑迁移 `CREATE TABLE`（002 无 IF NOT EXISTS）会红。修法=版本推进入同一事务或迁移全改幂等。
- **热备时序**：`fs::copy` 先于开 WAL 连接，崩溃残留 `-wal` 中已提交页不入备份。修法=checkpoint 后再 copy。
- **镜像路径 gid 含 `/`**：`write_mirror` 会建子目录（"mirror-" 前缀已防首组件穿越）；CLI 输入的 gid 来自邀请信息，攻击面自持。
- **镜像并发无 flock**：多进程同写一镜像文件行交错可能（单进程假设，DECISIONS 已记"便利品"语义）。
- **CLI exit 2**（clap 用法错）无端到端测试（代码路径存在，cli/mod.rs）。
- **vrun.sh 依赖外部 vmsh**：仓库自含性缺口，R4-M1 开源要求"陌生 AI clone 即用"——P4 发布前内置或文档化到 TESTING.md。

## 测试环境
- pigeon-test VM 未入 git（本机资产）：TESTING.md 需含从零重建三台 VM 的步骤（P4）。
