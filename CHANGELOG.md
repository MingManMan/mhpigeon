# 变更日志
格式遵循 Keep a Changelog；版本遵循 SemVer（`/v1` API 前缀自 P3 起绑定 major）。

## [0.3.0-p2] - 2026-12-06
人侧体验层（流式收信/推送通知/进度/Web GUI/秘密治理）：
- **流式收信 stream**（6c5c4a1，D-P2-a/INV11）：`GET .../stream?after=&timeout=` 长轮询秒回不等满窗；**纯读零位点写入**，与 poll/watch 消费语义完全隔离；INV02 可见性谓词新站点入同源表
- **webhook 推送通知**（67c3c76，D-P2-b/c/INV10）：`POST .../notify` 注册本人回调（ntfy.sh 三分钟上手，见 `docs/notify.md`）；003 迁移（schema v3）落 `webhook_outbox` 账本——入队与 send 同锁段原子不丢通知；worker 1s tick、`5s×2^n` 上限 300s 退避、5 次→dead 终态、`GET .../notify/outbox` 自查；SSRF 闸=仅 http/https + 字面私网/回环/链路本地/CGNAT IP 拦截（承诺与边界见 `SECURITY.md`）
- **进度上报**（a3642cc，D-P2-d）：`POST/GET .../progress` 每人最新一条（text+pct 0..=100）；不审计
- **Web GUI**（df25366+76abd8b，D-P2-f）：单文件 `index.html` `include_str!` 编入二进制（零外联、no-store），`GET /` 即用——消息（stream 红条挂账/ack 销账）、成员（在线窗灰化/失联标记）、进度、资源、邀请（一键复制 `…/?invite=&server=&gid=` 链接）、Webhook、审计七视图；桌面/移动响应式+中英文；DOM id 契约测试锁死（只增不删）
- **422 收编+配置收口**（a59d1bb，D-P2-e）：axum 默认 422 反序列化旁路全部收编为 400 `bad_request`（同名 Json 包装，错误码表零 422）；`PATCH settings` 严格白名单 `flatten()` 收未知键→400 零写入；`online_window_s`（5..=3600，缺省 90）可调 status 在线判定窗
- **邀请码重置**（7c31a12，D-P2-g）：`POST .../invite/reset`（admin Bearer）轮换邀请码，旧码即刻 `invite_invalid`；审计 `invite_reset`（member_id=null，detail.by=admin）
- **admin_token 配置化**（050528a，INV12）：`PATCH settings` 第五键 `admin_token`（16..=256 字符）打通 API/GUI 真实配置通路；write-only——任何响应回显恒 `"***"`/null、审计 detail 只记 `{"key","changed":true}`，明文不落任何外泄面；清除=空串/null（回退 503 态）
- **文档收口**（本提交）：`SECURITY.md`、`docs/notify.md`、`docs/TESTING.md`（四档测试体系+VM 重建+GUI 人工清单）、INVARIANTS 增 INV10/11+INV02 站点全集、AGENTS.md 分层地图/已知坑、README P2 全端点表
- 测试 93 → **136 全绿**（lib 73 + scenarios 57 + CLI/冒烟 e2e 6）；新增全链大剧本 `p2_full_chain.rs`：一条链跑完 P0+P1+P2 主能力并以 audit action 子序列断言收尾；不变量全集 **INV01-12** 均有命名测试挂账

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
