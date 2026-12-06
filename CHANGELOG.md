# 变更日志
格式遵循 Keep a Changelog；版本遵循 SemVer（`/v1` API 前缀自 P3 起绑定 major）。

## [0.1.0-p0] - 2026-12-06
首个可运行骨架（P0 里程碑）：
- serve：7 端点（groups/members/messages/acks/status/healthz，成员头鉴权 X-Pigeon-Member/-Secret）
- 消息纪律：位点单调(INV01)、DM 参与方可见(INV02)、64KB 尺寸上限、每分钟 60 条限流、acks 回执不推位点、`?ack` 严格解析
- db：内嵌迁移(PRAGMA user_version)+迁移前热备；doctor：只读体检+JSON+退出码
- 基础设施：vrun.sh 测试门禁（VM 内执行）、MockClock 注入、验收剧本 35 项测试全绿
