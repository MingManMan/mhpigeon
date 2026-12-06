# BACKLOG（已知限制与 P2 台账）

终审/评审留档，按优先级排列。修任一条前先读 `docs/DECISIONS.md` 相关行与 `AGENTS.md` 红线。

## 行为面（P2 处理）
- ~~422 旁路~~ **P2-5 已收编**：`crate::http::json::Json` 统一包装，反序列化失败 400 bad_request（DECISIONS 2026-12-06，测试 p2_backlog + p1_locks 改写钉死）。
- ~~限额 per-group 化~~ **P3-6 裁定 close（按实况改述）**：限流实态=**per-member 全局桶**（每成员 rate_limit_per_min/分不分群——send 限额 SQL WHERE from_member_id 无群条件，P3-2 cg06 测试实证），settings 值亦全局（表无 gid 列）。维持现状（DECISIONS 2026-12-06），翻案条件=多租户需求。
- ~~settings 改动人权限~~ **P3-6 裁定 close**：维持"任何成员可改+全审计 setting_change 留痕"——单实例群内互信威胁模型（SECURITY.md §开篇）；owner/role 非 spec 设计=不发明（DECISIONS 2026-12-06），翻案条件=跨信任域部署需求。
- ~~未知键静默忽略~~ **P2-5 已收编**：flatten 收集非白名单键→400 零写痕（DECISIONS 2026-12-06，p2_backlog 钉死）。
- ~~online 窗口~~ **P2-5 已动态化**：settings.online_window_s 5..=3600 秒，缺键回退 90；`<=` 含端点语义未变（DECISIONS 2026-12-06，边界+调窗测试钉死）。

## 工程面（边缘场景，出现再修）
- ~~pragma_update 在 commit 后~~（db/mod.rs）**P3-3 已修**：版本推进入迁移同一事务原子提交（apply_migration 收 to 参，tx 内 PRAGMA user_version；DECISIONS 2026-12-06，注入回归测试钉死失败迁移零残留）。
- ~~热备时序~~ **P3-3 已修**：热备 copy 前先 wal_checkpoint(TRUNCATE) 折回 -wal 已提交页，错误吞掉继续=防御语义（DECISIONS 2026-12-06）；backup CLI 快照同形 checkpoint。
- **镜像路径 gid 含 `/`**：`write_mirror` 会建子目录（"mirror-" 前缀已防首组件穿越）；CLI 输入的 gid 来自邀请信息，攻击面自持。
- **镜像并发无 flock**：多进程同写一镜像文件行交错可能（单进程假设，DECISIONS 已记"便利品"语义）。
- **CLI exit 2**（clap 用法错）无端到端测试（代码路径存在，cli/mod.rs）。
- **vrun.sh 依赖外部 vmsh**：仓库自含性缺口，R4-M1 开源要求"陌生 AI clone 即用"——P4 发布前内置或文档化到 TESTING.md。

- ~~validate_url 内部 Err 串复用~~（终审 M-2）**P3-6 已修**：host 缺失独立返回 `Err("empty_host")`（notify.rs），对外仍统一 400 bad_request 零契约影响；validate_url_matrix 单测断言同步。
- ~~SSRF 非标字面 IP 形声明缺句~~（终审 M-3）**P3-6 已补**：SECURITY.md §2 已知限制加子情形句（`http://127.1`/`http://0x7f000001` parse::<Ipv4Addr> 失败按域名放行，仅 webhook_allow_private="0" 时相关）。
- ~~GUI 辅助 id 未入契约册~~（终审 M-4）**P3-6 已补录**：p2_static IDS 29→**37**（+secret-line/secret-copy+pane-* 视图根六枚；members tab 无独立 pane 挂 aside 常驻——终审"7 个 pane"系按 7 个 tab 误记，实数 6，lead 裁定别为凑 38 造 div）；HTML 零改动（37 id 全实存）。

## 测试环境
- pigeon-test VM 未入 git（本机资产）：TESTING.md 需含从零重建三台 VM 的步骤（P4）。
- ~~invite_token 经 GET 群详情对任意成员可见=成员可转邀~~ **P3-6 定案 close（终审错记改述）**：代码**无 GET 群详情端点**，token 明文响应面仅建群一次性+admin reset 两处（与 SECURITY.md §3 一致，"任意成员可见"不成立）。第六键 allow_invite_share（缺省开）已落地=展示策略闸（键 0 成员面恒无 token，join 不受闸=遮蔽非作废；DECISIONS 2026-12-06，p3_invite_share 钉死）| ~~P3~~ done
- [x] per-成员未读表：acked_at 为消息级全局单点，第三人先读/先 ack 会使他人行「对方未读」提前清零（GUI autoAck 后此效应更可见）；如需真 per-成员已读需新表 msg_reads(member_id,msg_id)——表结构改动，P4+ 命题，GUI 列文案已按此语义写「对方未读」 | 2026-12-06 热修偏离 2 提请知悉 | **CLOSED 0.4.2：msg_reads 表重构落地，外部 T3 18/18 验收通过（tests/external/）**
- B-01 [GUI/契约小扩] 已回执态刷新丢失（W1-a F1，mini 实证 button.ack[data-mid=83] 刷新复位）：stream/poll 消息体不含 per-成员回执态，"✓"只活内存。正解=MessageOut 增 `acked_by_me` 布尔（msg_reads EXISTS；新字段向后兼容=D-READ-d 只冻既有字段），记 DECISIONS+改 GUI 渲染。
- B-02 [GUI 文案/语义] 本人行「未读 N」实为「待我回执 level2 数」（随 pending_blocks 同步，W1-a F2）：修 bind 或改文案「待回执 N」；改前先核 store::status 本人行该字段真实语义（防 GUI 背锅服务端漂移）。
