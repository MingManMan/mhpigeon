# SECURITY.md — mhpigeon 安全模型与承诺

mhpigeon 的定位是**内网/个人自托管**的单实例群聊服务器：威胁模型假定"群内成员互信、网络边界可信"，防的是**误暴露与外部攻击**，不防群内成员互害（任何成员可发消息/改 settings，均有审计留痕）。公网部署前请通读本文。

## 1. 网络暴露与 TLS

- 二进制**不含 TLS 栈**（设计取舍，依赖白名单外）：`serve` 只出明文 HTTP。
- **内网/回环直连**是默认口径（同 aiteam）。任何跨信任边界的部署必须挂 TLS 反代：
  - **Caddy**（最省事）：`caddy reverse-proxy --from your.domain --to localhost:8470` 自动 HTTPS。
  - **nginx**：`proxy_pass http://127.0.0.1:8470;` + certbot；`/v1/audit`、`/v1/groups/*/settings` 等敏感路径可再加 basic auth/源 IP 限制（应用层鉴权已见下，反代层是纵深）。
  - **Tailscale**：`tailscale serve`/`funnel` 把端口包进私有 mesh，适合小团队；注意 `100.64.0.0/10` 网段在 webhook 闸里按私网对待（见 §2）。
- 明文 HTTP 裸奔公网=成员 secret、admin_token、消息正文全部可被中间人截获。**禁止**。

## 2. Webhook 与 SSRF

注册回调 URL 时服务端会向该地址发起 POST——这是内建的 SSRF 面，第一道闸 `validate_url`（`src/store/notify.rs`，闸在注册时执行；worker 只投已入队行）：

**已实现拦截**（仅当 settings 键 `webhook_allow_private="0"`）：
- scheme 非 `http`/`https`、缺 host、空串 → 400 `bad_request`（此项不受开关控制，恒拦截）。
- **字面 IP** 主机：`127.0.0.0/8`、`10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`、`100.64.0.0/10`（Tailscale/运营商 CGNAT）、`169.254.0.0/16`（链路本地/云元数据）、IPv6 `::1`、`fe80::/10` → 400。

**已知限制（如实声明）**：
- 缺省 `webhook_allow_private="1"`：**自托管主场景刻意放行私网**（本机快捷指令/内网服务是目标用户），此时仅拦非法 scheme。给不可信成员开放的部署应把它设 `"0"`。
- 闸门**只做字面 IP 判定，不做 DNS 解析**：域名指向内网（含 `localhost` 本身）不拦。域名白名单请在反代/防火墙层做。
- 上条的子情形（终审 M-3 点名，P3-6）：**非标字面 IP 形**——短写 `http://127.1`、十六进制 `http://0x7f000001` 等在 `parse::<Ipv4Addr>` 判定失败，按**域名**放行；而部分解析器（inet_aton 家族）会把它们解析为回环地址。仅 `webhook_allow_private="0"` 时相关，对策同上（出方向防火墙是根本解）。
- 投递客户端（ureq，connect 2s/总 5s 超时）默认**跟随 HTTP 重定向**：外部端点可用 3xx 把后续请求拐进内网，与上两条组合构成已知绕过面。公网暴露注册面时按"webhook 可打内网任意处"最坏情况设防（防火墙出方向限制是根本解）。

**数据泄露面**：投递 body=**消息正文明文**（单行 `mhpigeon[群名]: 从→{to|all} 正文`）。注册第三方 URL（如 ntfy.sh 公共实例）=主动把发给你/你广播的消息内容送往该服务。语义为 at-least-once（可能重复，消费端按 `X-Pigeon-Msg-Id` 幂等），失败重试至多 5 次（5s×2ⁿ，上限 300s）后进 `dead`，本人 `GET /v1/groups/{gid}/notify/outbox` 可查每一次尝试。

## 3. 凭据与保管责任

| 凭据 | 发放 | 存储 | 丢失后果 |
|---|---|---|---|
| `invite_token` | 建群响应一次性返回（**无成员详情回显面**：不存在 GET 群详情端点，P3-6 定案） | 库内明文；settings 第六键 `allow_invite_share="0"`=展示策略闸（键 0=成员面恒无 token，reset 回显保留；**持旧 token 者仍可 join=列遮蔽非作废**） | admin 可 `POST /v1/groups/{gid}/invite/reset` 轮换，旧码立即失效；封失效外泄码只能 reset |
| 成员 `secret` | join 响应**仅一次性**返回，之后任何接口不回显（INV03/INV12 同族语义） | 库内仅 sha256，常数时间比对 | **无法找回**，只能重新 join 换新 secret |
| `admin_token` | 无预置；群成员 `PATCH settings {"admin_token":...}` 配置（16..=256 字符） | **库内明文**（settings 表）——守住 `.sqlite` 文件=守住 admin | 可再次 PATCH 覆盖；清除=PATCH 空串/null（admin 面回退 503） |

- `admin_token` 守护 `GET /v1/audit` 与 `invite/reset`（Bearer）。配置动作本身以 member 身份进行并逐次落 `setting_change` 审计（INV12：审计与响应均无明文，只记 `{"key","changed":true}`）。
- **现实权衡**：P2 阶段"任何成员可改 settings/admin_token"是刻意设计（群内互信+审计追责）。若你的部署不满足这一前提，把服务端文件权限收紧（库文件 0600、独立用户运行），并把审计日志导出到群外可信处。
- 全部请求鉴权走 `X-Pigeon-Member/Secret` 头（secret 明文过 TLS 反代即安全；无 cookie、无浏览器会话）。

## 4. 存储、备份与体检

- 全部状态=**单个 SQLite 文件**（WAL 模式）：`cp` 该文件（含 `-wal/-shm` 边文件或先停服）即完整备份；恢复=换回文件。
- 迁移前自动热备 `<db>.bak-pre1`，迁移在事务内（半途失败零残留）。
- `mhpigeon doctor --db <path> [--json]` **承诺只读**：不建库、不触发迁移/热备、零写入（INV04 有命名测试锁死）——可放心对生产备份文件跑。
- 审计表 `detail` 永不包含消息正文（INV08 红线，守护测试锁死）；正文只在 `messages` 表内。

## 5. 其他已实现防护

- 发信限额每分钟 `rate_limit_per_min`（默认 60）与单条 `message_max_bytes`（默认 64KB），PATCH 实时生效（INV09）。
- JSON 反序列化失败统一 400 `bad_request`（无 422 旁路，无错误信息回显内部类型）。
- DM 仅参与方可见（INV02，五读路径谓词逐字同源）；audit/invite-reset 鉴权先于资源存在性（不泄露群存在性差异）。
- 已知非目标：无 fail2ban 式防爆破（依赖反代层）、无 per-group 限额、无速率区分角色（BACKLOG 台账）。

## 报告漏洞

在仓库开标注 "security" 的 issue。未修补的细节请先私下联系维护者，勿公开贴出。
