# 变更日志
格式遵循 Keep a Changelog；版本遵循 SemVer（`/v1` API 前缀自 P3 起绑定 major）。

## [0.5.0] - 2026-12-06
P4 发布工程（多机实证+三平台流水线+仓库自含+运维文档到位）：
- **Lume 双 VM 六幕多机 e2e（T2 3e18f04）**：`scripts/e2e-lume.sh`——建群收发（emoji/多字节逐字节 hex 校验）/资源锁真并发（CLI×2 一胜一负 409）/租约 TTL 自动接管（kill -9 后同成员续位+过期易主）/断线位点不丢（kill driver 补读）/备份-恢复对账（sha256 一致）；实测 **RESULT PASS**（六幕全绿+二次幂等重跑，result 文件留档）；环境硬事实入账：Lume/VZ NAT 下 VM↔VM 直接 TCP 互不可达→ssh-stdio 透明中继（宿主零监听端口，两端真 TCP 语义不变）
- **CI 与发版流水线（T3 ac23fc5）**：`ci.yml` 三平台矩阵（Linux/macOS/Windows：--locked clippy -D warnings + cargo test）；`release.yml` tag 触发三平台构建+tar.gz/exe+sha256+**tag↔Cargo.toml 版本门**（错配即拒发）+draft Release；LICENSE=MIT、`LICENSES.md`=13 直接依赖许可证清单（全宽松系，一手取自 registry）、零第三方 actions 与 ruby 镜像决策入账
- **热备命名修复（T1 0b2f316，BACKLOG 收编）**：`foo.db` 备份→`foo.db.bak-pre1`（with_extension 吞扩展名根治）+撞名 `.1/.2` 递增**绝不覆盖**；迁移非幂等性=设计并立 TROUBLESHOOTING 条目（restore 语义=整文件替换非降版本重迁）
- **仓库自含（T5 82f0e23，BACKLOG L18 收编）**：`scripts/vmsh-lite.sh` 内置最小 VM 通道（`~/.pigeon-vm/hosts` 一行 ip+known_hosts，零 lume 依赖）；vrun.sh 改走 lite（`VM_SSH=` 可指回外部工具向后兼容）；TESTING.md 新增「陌生机器配 VM 测试通道」节
- **文档两件套（T4 7ef7795）**：`TROUBLESHOOTING.md` 22 条实录「症状→原因→处置」+doctor 先行原则+17 码速查；`from-aiteam.md` 六节迁移对照（命令映射/租约↔--force 锁哲学/level 0-1-2↔normal-important-block/入群模板/只迁心智 9 步/两系统并跑注记）
- 治理：控制者**勘误 #4** 入账（幻觉与真实交织事件——STATE-2026-12-06.md 逐项三重实测定锚为唯一权威态；新纪律=勘误本身须逐项实测、外部状态汇报当轮附命令原始输出）
- BACKLOG P4 三项全部闭环划账（with_extension/-wal P3-3 已修存照/GUI IDS 已补录）；测试基线 **187 全绿**；版本号对齐发布线 0.5.0
- **独立终审（只读子代理）后修复**：C1 release 打包路径漏 `--target` triple 目录（tag 触发必败，三处已正）；I1 vrun 对无 sshopt 外部工具加内置回退；I2 e2e 幕6 空快照从静默放行改记 FAIL；I3 Cargo.lock 随版本 bump 同步；M1-M5 文档行号/措辞/端口段越界 1 口/幕3 标题如实降级。修复后 **187 全绿**+clippy 零警实测

## [0.4.2] - 2026-12-06
per-成员已读重构（外部黑盒验收驱动，根治"已读三连 bug"）：
- **msg_reads 表（F1 f43e87c，D-READ-a/b）**：005 迁移（schema v5）建 `msg_reads(member_id,message_id)` 回执单一事实源；消息行 `acked_at` 列**冻结恒 null**（D-READ-d：勿删勿复用勿断言）；join 事务内回填历史默认已读=新人未读从入群起算（D-READ-b，`unchecked_transaction` 保原子）
- **四读路径 per-成员化（F2 bdb2d5b+770cdbc，D-READ-c）**：`ack_one` 两步法保 404 行为、`unread_count` 排自发+NOT EXISTS 读行、`blocks_pending` 本人行才算数、`blocks_awaited` CASE 分 DM 收件人行|广播任一他人行；**INV07 重立**为 per-成员回执语义；cleanup INV14 谓词同步迁移（广播需全部非发送者读过才可删=B 裁定，防"A 读后清理删掉 B 欠账"）
- **可观测面与 GUI（F3 0527ea5+bb530cd，D-READ-e）**：status 他人行新增 `my_unread_by_them`（我发∧对方可见∧对方无读行——"不可见不挂账"B 裁定）；GUI「对方未读」重绑该字段+stream 首轮豁免（升级不误清历史欠账）；计数 SQL 含 INV02 可见性过滤（他人间 DM 不给局外成员死账）
- **外部黑盒验收（真实交付）**：Windows 节点 mini 的 T3 脚本（18 断言纯 HTTP 面，v1 对旧服务端钉出 14P/4F FAIL 证据）对新版重跑 **18/18 PASS**（collab 群消息 #75 交付；控制者以 DB 只读交叉验证 msg_reads 独立行/回填痕迹/C 组账目后采纳）；脚本与终卷归档 `tests/external/`
- 治理：DECISIONS 三条勘误（控制者上下文记忆污染事故 #1/#2/#3）及新纪律——**报告只发落盘后+防伪三件套；收口动作前独立原始数据核对；"交付已收到"须附逐字查询证据、"执行活动"≠"交卷"**
- 测试 168 → **185 全绿**（+17：msg_reads 单元/三人独立/自发不计/第三人偷清回归/广播任一读清/幂等 404 保形/迁移/清理谓词/status 字段/GUI 契约）

## [0.4.1] - 2026-12-06
GUI 热修三连（tag v0.4.1，人工验收反馈驱动）：
- **自动已读回执**（abe0311→merge ba27d26）：GUI 经 stream 收到普通消息即后台静默 POST acks（level≥2 与自发消息除外——block 必须人工销账）；修复"界面已显示、对方未读永远挂着"的体验断裂（stream 零位点设计 × 旧未读语义的缝隙，DECISIONS）
- **进度百分比输入框可见性**（142c27c→a979c1d）：pct 输入框占位符由单 `%` 改为 `0-100` 灰字提示+窄栏加宽，消灭"找不到输入框"
- **移动端输入区适配**（233e381）：≤768px 输入行布局修正，手机键盘不再遮挡发送框
- 遗留洞（本版本引入、[0.4.2] 根治）：autoAck 走消息级 acked_at 单值，第三人先读会替全员清账——per-成员已读表命题入账 BACKLOG，外部验收脚本 T3 由此立项

## [0.4.0-p3] - 2026-12-06
机器侧集成层（跨群投递/声明面/备份清理/CLI 全面）：
- **里程碑计划**（c709e3f）：P3 六项计划落盘（windows/跨群/backup/cleanup/CLI 面/收紧），验收标准先行
- **时间窗声明面**（12db56a，DECISIONS P3-1）：`PUT/GET/DELETE .../windows`——成员声明在线时段，`spec_json` 只保证合法 JSON、语义留给生态；`(group_id,name)` UPSERT 同名覆盖、DELETE 先 404 群后 403 本人且删无行幂等 200；**纯声明面零行为耦合**（不拦截投递、不影响 online 计算，窗独立于成员生命周期）；004 迁移（schema v4）落 `windows` 表；审计只记 name 不记 spec 正文（承 INV08）
- **跨群投递**（1a34e1b，INV13）：`send.target_group` **同名即同实体**——发件人以目标群同名成员行为化身，消息只落目标群（源群零行零位点）；B 无同名→404 校验失败零留痕；双审计成对（源群 `forward` + 目标群 `send` 同形普通审计）；限额按发件成员桶（全局 per-member 无群条件 SQL）；B 侧落行 target_group=NULL=数据层防递归；webhook fan-out 只在本目标群
- **backup/restore + 时序两修**（ce4848f，DECISIONS P3-3）：`mhpigeon backup`（wal_checkpoint(TRUNCATE)→copy=单文件一致性快照，--force 覆盖护栏）+ `mhpigeon restore`（回灌+wal 边车连拷+**内联 doctor 强制体检**，不过 exit 1 绝不静默交付坏库）；修复①迁移 `PRAGMA user_version` 入迁移事务原子提交（半途失败整体回滚零残留，注入回归钉死）②迁移前热备 copy 前先 checkpoint 折回 -wal 已提交页
- **保留期清理**（b5c17fb，INV14）：`mhpigeon cleanup [--days] [--yes]`——缺省 dry-run 只报候选、`--yes` 真删；天数缺省读 settings `retention_days`（0/缺键=永久 no-op）；候选谓词唯一形 `created_at<cutoff AND NOT(level=2 AND acked_at IS NULL)`=**未回执 block 永不删**；cursors 零引用（位点单调不依赖行存在）；每删量>0 群一条 `cleanup` 审计与 DELETE 同事务，0 删群不留痕；孤儿群消息也在清理面
- **CLI 全命令面**（67be955，DECISIONS P3-5）：`join/send/poll/watch/status/locks` + `lock acquire/release`——共享 `req` helper（总超时 35s，非 2xx 打人话错误+18 项中文 hint 对照），`--json` 透传 API JSON，退出码分层 0/1/2；poll 行格式/镜像/补录命令与 post 两件套同款语义；`post send|record-failure` 别名保留零破坏共存；watch 单次形态钉死（非驻留，循环归调用方）
- **收紧包**（9c61f36，P3-6）：settings 第六键 `allow_invite_share`（缺省开；展示策略闸——键 0=invite 展示面遮蔽，join/reset 不受闸=遮蔽非作废）；BACKLOG 终审 M-2/3/4 关账（empty_host 独立 Err 串/SSRF 非标字面 IP 声明补句/GUI IDS 29→37 补录）；限额 per-member 全局桶与 settings 改动人权限两项**裁定 close 按实况改述**（DECISIONS 2026-12-06）
- **文档收口**（本提交）：`docs/cli.md`（全命令面逐条+实录样例+agent 集成模板）、`docs/api.md`（24 端点全表+跨群/windows/notify/settings 专节）、`ARCHITECTURE.md`（模块图+消息旅程+七条设计承诺各附违背后果，spec R4-M7）、INV13 立牌、AGENTS.md 分层地图/已知坑/命令区、README P3 全项、TESTING 计数与剧本表同步、全库 stale 数字收口
- 测试 136 → **168 全绿**（单元 76 + 剧本 73 + 集成/CLI e2e 19）；不变量新增 **INV13**（跨群同名即同实体）/**INV14**（cleanup 保未回执 block 不触位点），全集 INV01-14 均有命名测试挂账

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
