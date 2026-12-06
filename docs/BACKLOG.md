# BACKLOG（已知限制与 P2 台账）

终审/评审留档，按优先级排列。修任一条前先读 `docs/DECISIONS.md` 相关行与 `AGENTS.md` 红线。

## 行为面（P2 处理）
- ~~422 旁路~~ **P2-5 已收编**：`crate::http::json::Json` 统一包装，反序列化失败 400 bad_request（DECISIONS 2026-12-06，测试 p2_backlog + p1_locks 改写钉死）。
- **限额 per-group 化**：现全局 settings（表无 gid 列）；PATCH 走群路由仅为鉴权+审计定位。DECISIONS 已记"收紧留 P2"。
- **settings 改动人权限**：P1 任何成员可改（audit 留痕即控）；P2 考虑仅群主/白名单。
- ~~未知键静默忽略~~ **P2-5 已收编**：flatten 收集非白名单键→400 零写痕（DECISIONS 2026-12-06，p2_backlog 钉死）。
- ~~online 窗口~~ **P2-5 已动态化**：settings.online_window_s 5..=3600 秒，缺键回退 90；`<=` 含端点语义未变（DECISIONS 2026-12-06，边界+调窗测试钉死）。

## 工程面（边缘场景，出现再修）
- ~~pragma_update 在 commit 后~~（db/mod.rs）**P3-3 已修**：版本推进入迁移同一事务原子提交（apply_migration 收 to 参，tx 内 PRAGMA user_version；DECISIONS 2026-12-06，注入回归测试钉死失败迁移零残留）。
- ~~热备时序~~ **P3-3 已修**：热备 copy 前先 wal_checkpoint(TRUNCATE) 折回 -wal 已提交页，错误吞掉继续=防御语义（DECISIONS 2026-12-06）；backup CLI 快照同形 checkpoint。
- **镜像路径 gid 含 `/`**：`write_mirror` 会建子目录（"mirror-" 前缀已防首组件穿越）；CLI 输入的 gid 来自邀请信息，攻击面自持。
- **镜像并发无 flock**：多进程同写一镜像文件行交错可能（单进程假设，DECISIONS 已记"便利品"语义）。
- **CLI exit 2**（clap 用法错）无端到端测试（代码路径存在，cli/mod.rs）。
- **vrun.sh 依赖外部 vmsh**：仓库自含性缺口，R4-M1 开源要求"陌生 AI clone 即用"——P4 发布前内置或文档化到 TESTING.md。

- **validate_url 内部 Err 串复用**（终审 M-2）：host 缺失返回 `Err("bad_scheme")`（notify.rs:72-74），对外统一映射 400 无契约影响；P3 加 `empty_host` 串提升可读性。
- **SSRF 非标字面 IP 形声明缺句**（终审 M-3）：`http://127.1`/`http://0x7f000001` 在 is_private_literal parse 失败按域名放行（inet_aton 家族可解为回环）；属"只做字面 IP 判定"已声明限制的子情形，P3 SECURITY.md §2 加一句点名。
- **GUI 辅助 id 未入契约册**（终审 M-4）：secret-line/secret-copy 与 7 个 pane-* 视图根不在 p2_static IDS[29]；P3 上 GUI E2E 时补录。

## 测试环境
- pigeon-test VM 未入 git（本机资产）：TESTING.md 需含从零重建三台 VM 的步骤（P4）。
- [ ] invite_token 经 GET 群详情对任意成员可见=成员可转邀（产品语义选择，GUI 邀请复制区依赖此）；P3 收紧为群设置 allow_invite_share（默认开），终审已知 | P3
