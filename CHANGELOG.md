# 变更日志
格式遵循 Keep a Changelog；版本遵循 SemVer（`/v1` API 前缀自 P3 起绑定 major）。

## [0.2.0-p1] - 2026-12-06
纪律层（对齐 aiteam 核心纪律并消灭其锁痛点）：
- **watch 长轮询 + 租约**（ad18e97/0e0de45）：`GET .../watch?holder=&timeout=` 挂机等消息；一格一哨（INV05），持有者死亡 TTL 过期自动接管——无 `--force`、无孤儿；`POST .../lease(+release)`；status 增 `last_seen/watching/watch_holder`
- **block 回执链**（f8d59b3，INV07）：level=2 消息未 ack 前在发送方 `awaiting_reply` 与接收方 `pending_blocks` 双侧挂账，ack 一响两边同清；广播任何人 ack 即全局闭环
- **全量审计**（bc51004，INV08）：十动作同步落 audit（409/403/404/401 被拒不落痕）；`GET /v1/audit`（admin Bearer，游标 `before_id` 倒序）；红线=消息正文永不进审计（守护测试锁死）
- **资源登记**（869eabb，INV06）：`POST/GET .../locks` + release——同键同一时刻单一持有者，释放仅限登记人本人（403 防冒抢）
- **限额动态化**（91e7036，INV09）：`PATCH .../settings` 运行时改 rate/bytes（校验先于写入无半改动态）；send 每请求实时读限额；缺键回退出厂默认（seed==const 防漂移守卫）；每次修改审计记旧值→新值
- **发信 CLI**（78d75b3）：`mhpigeon post send` 成功写本地镜像 `.mhpigeon/mirror-<gid>.md`（钉死格式），失败零残留+可复制补录命令 `post record-failure`；`docs/error-codes.md` 17 码全表 + 代码一致性锁死测试（rank 穷尽 match=漏表编译红）
- **基建**：迁移事务化（半途失败零残留）+ schema v2；热备裁定恢复 ver=0 保护（15bcdf5）；INV05 跨群串扰加固；doctor 增 leases_live 只读检查；vrun.sh `--full` 全量模式（退出码穿透）
- 测试 35 → **93 全绿**（lib 66 + scenarios 21 + CLI e2e 5 + doctor 1）；不变量 INV01-09 全部有命名测试挂账
- 已知限制台账新建：`docs/BACKLOG.md`（422 旁路、全局限额语义、边缘工程项，P2 处理）

## [0.1.0-p0] - 2026-12-06
首个可运行骨架（P0 里程碑）：
- serve：7 端点（groups/members/messages/acks/status/healthz，成员头鉴权 X-Pigeon-Member/-Secret）
- 消息纪律：位点单调(INV01)、DM 参与方可见(INV02)、64KB 尺寸上限、每分钟 60 条限流、acks 回执不推位点、`?ack` 严格解析
- db：内嵌迁移(PRAGMA user_version)+迁移前热备；doctor：只读体检+JSON+退出码
- 基础设施：vrun.sh 测试门禁（VM 内执行）、MockClock 注入、验收剧本 35 项测试全绿
