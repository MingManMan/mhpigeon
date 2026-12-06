# mhpigeon 交接书（HANDOVER）

> 读者=**任何新会话/新 agent（零上下文）**。恢复工作的阅读顺序：本文件 → `AGENTS.md`（维护红线与地图）→ `docs/DECISIONS.md`（决策账本）→ `git log --oneline -25`。
> 通用工作方法（为何这样做）见 `docs/METHODS.md`；用户全局偏好在 `~/.dsh/AGENTS.md`。

## 一句话
Rust 单二进制"多 agent 群聊服务器"（自建 aiteam 替代，用户因 aiteam 概念过重而立项）：群/成员/消息三概念、租约哨兵、per-成员已读、webhook 推送、中英双语单文件 GUI、CLI 全命令面、三平台可发布。**spec 四里程碑 P0–P4 全部完成并实战验证**（2026-12-06 单日完成）。

## 当前状态快照（2026-12-06 21:40 +08 实测）
- 分支 `main = fe3ebb6`，工作树净；tags 七个：v0.1.0-p0 / v0.2.0-p1 / v0.3.0-p2 / v0.4.0-p3 / v0.4.1 / v0.4.2 / **v0.5.0**。
- 测试 **187 全绿**（必须 VM 内跑：`./vrun.sh --full`）；clippy `-D warnings` 零警。
- GitHub：**github.com/MingManMan/mhpigeon**（用户账号 MingManMan，**公开仓=用户明示决定**）。全史+全 tag 已推；CI 三平台全绿；**Draft Release v0.5.0 四资产已生成**（linux 3.98MB / macos-aarch64 3.56MB / windows 7.56MB / SHA256SUMS），**等用户点 Publish**。
- 用户手上挂办：①Publish 草稿（或删）②Revoke 一次性 PAT（名 mypush）③可选：仓库转 Private（仅网页可操作）。

## 资产地图
| 资产 | 位置 | 备注 |
|---|---|---|
| 上位规格 | `docs/SPEC.md`（已入库） | v0.2 终审稿，编号条款=R/D/M/INV/§节 |
| 里程碑计划 | `specs/2026-12-06-mhpigeon-p{0..4}-plan.md` | 任务级拆解+钉死签名，历史决策依据 |
| 决策账本 | `docs/DECISIONS.md` | 含四次"勘误"记录（幻觉事故如实入账） |
| 不变量 | `docs/INVARIANTS.md` | INV01–14 每条挂命名测试 |
| 待办台账 | `docs/BACKLOG.md` | **B-01/B-02 = 下一批小任务**（mini 走查抓到） |
| 文档七件套 | README + `docs/{api,cli,TESTING,TROUBLESHOOTING,from-aiteam,notify,SECURITY,LICENSES}` | TESTING.md 含 VM 重建步骤+GUI 人工清单 13-16 步 |
| 状态快照 | `docs/STATE-2026-12-06.md` | 含 P4 流水线实测关账记录 |
| 测试 VM | Lume：`pigeon-test`(192.168.64.5)+`pigeon-node2`(.4)；备胎 `pigeon-dev` | macOS 并发 VM 上限 2；重建=TESTING.md |
| 编排工具 | `.lab/`（vmsh/provision/expect）+ 仓内 `vrun.sh`/`tools/vmsh-lite` | VM 内 lite 版由 vrun.sh 自动部署，仓库自含 |
| 验收/协作群 | 本机 8470 服务器，库 `.pigeon-test/collab3.sqlite`，gid `47b396e4b6eb427d` | lead=member1，凭证 `.pigeon-test/lead3.json`（键=gid/member/secret）；ack 端点=POST `/acks` body `{"message_id":N}`；stream 拉历史=零位点通道 |
| 外部协作者 mini | 用户 Windows 11 真机（Tailscale 网内）上的 agent | **已收工归档**；召回=群内 @lead 老凭证即回；三件差事全交卷（T3 黑盒验收→催生 msg_reads 重构；W1-b Win 编译；W1-a GUI 走查→B-01/B-02） |
| 用户通讯 | 电脑 DSH 会话 + 手机微信（send_wechat 桥，微信发 /next 捞 queued 消息） | 手机可远程开工/拍板 |

**人用说明书**：`docs/USER-GUIDE.md`（用户问"怎么用"指这份；终端用户勿读 AGENTS/api.md）。

## 继续工作怎么开工
1. 先读本页+AGENTS.md；跑 `./vrun.sh --full` 确认 187 绿基线（勿在本机 cargo test——红线 1）。
2. 领 BACKLOG：B-01（MessageOut 增 `acked_by_me` 布尔=msg_reads EXISTS，GUI 回执态刷新持久化；新字段向后兼容，记 DECISIONS）→ B-02（本人行「未读 N」文案=待回执语义错位，改前先核 store::status 本人行字段真语义）。
3. P5 方向候选（等用户定夺）：notify per-group 化、GUI E2E 自动化（IDS 契约已 37 枚只增不删）、Windows exe 体积优化（strip）、限额 per-group（翻案条件=多租户）、更多 agent 端接入（teleagent/pi/移动端 webhook）。
4. 关键端点速查：join=POST `/v1/groups/{gid}/members` body `{"invite","name","kind"}` 三者必填，响应含 `secret`（仅回显一次）；发=POST `/messages`；拉=GET `/messages?after=`（推进位点）或 `/stream`（零位点）；状态=GET `/status`。

## 铁律（血泪版，详版在 METHODS §八）
- **行动以证据不以叙事**：merge/tag/complete/“已完成”声明前强制独立原始查询（git cat-file 全 40 位 / sqlite 只读 / gh run view）。本项目曾四次把预期当事实，全靠此律止损。
- 子代理报告=线索非事实；防伪三件套缺失=不收。
- 用户偏好：诚实坦白错误 > 防御性解释；里程碑粒度微信汇报；"不需要我确认的你自己判断就去做"；重复纪律提醒（测试不上本机）已内化勿嫌烦。
- GitHub 推送凭据：设备流 OAuth token **不能推 workflow 文件**（GitHub 对 OAuth App 硬限制）；需用户建 classic PAT（勾 workflow）一次性 URL 推送（`git push https://x-access-token:TK@github.com/... --all`），用完提醒 Revoke。
- 本机网络玄学：GitHub 多接入点一坏一好（DNS 轮转），推送失败先重试再怀疑配置；`http.version HTTP/1.1` 已全局配好勿动。
