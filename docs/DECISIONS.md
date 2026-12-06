# 决策日志（一事件一行）

- 2026-12-06 | 项目命名/许可证/兼容性 | mhpigeon / MIT / 不与 aiteam 协议兼容 | 用户拍板（spec §11）
- 2026-12-06 | 测试执行位置 | 本机可编码编译，一切 cargo test 经 vrun.sh 送 VM | 用户终裁 + spec R7.1
- 2026-12-06 | schema 版本存储 | spec 的 schema_version 单行表以 PRAGMA user_version 实现 | 少一表、SQLite 惯用法、语义等价（计划 T4）
- 2026-12-06 | Cargo.toml 加 [lints.cargo] unused_dependencies="allow" | cargo 1.100 新 lint 对骨架期未用依赖报 warn，-D warnings 门禁必挂 | 任务书预授权"按 lint 提示最小修正"；后续真实代码就位后评估移除（任务1 implementer 报告，控制者审查采纳）
