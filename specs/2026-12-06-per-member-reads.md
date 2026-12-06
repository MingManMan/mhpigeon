# per-成员已读重构设计（fix/per-member-reads 分支）— 控制者钉死稿

背景：mini（Windows 远程 agent）报告三连 bug（msg#9，四条核实全对）：
1. 消息级单值 acked_at——谁先 ack 全组共享"已读"，发送者 ack 自己消息还能偷清接收方欠账
2. 自发消息计入自己未读（main 实际未修，旧摘要谎称已修）
3. 新端首放 stream 全量回放 + autoAck 静默清全组历史
4. GUI"对方未读"标签绑错字段（显示的是对方自己的未读账，不是"我发的他没读"）

## 核心决策（D-READ-a..e，实施者不得偏离）
- **D-READ-a 新表**：`005_p4.sql`：`CREATE TABLE msg_reads(message_id INTEGER NOT NULL, member_id INTEGER NOT NULL, read_at INTEGER NOT NULL, PRIMARY KEY(message_id,member_id));`。**未发布=无历史债：不回填**，messages.acked_at 列冻结（保留不删、停止读写），msg_reads 为唯一已读事实源。SCHEMA_VERSION=5，doctor tables 9→**10 张**。
- **D-READ-b join 默认已读**：store/members.rs join 事务内追加 `INSERT OR IGNORE INTO msg_reads SELECT id, ?new_member, ?now FROM messages WHERE group_id=? AND from_member_id != ?new AND (INV02 全形谓词)`——新人未读从入群时刻起算（mini 期望的语义）。
- **D-READ-c 谓词改造四处**（src/store/messages.rs 现行号）：
  - ack_one(L218)：`UPDATE messages SET acked_at` → `INSERT OR IGNORE INTO msg_reads(message_id,member_id,read_at) VALUES(?msg,?m,?now)`；参与者校验保留（发送者可 ack 自己=无害）；幂等；响应 {} 形态不变。
  - unread_count(L238)：`... AND id > ?pos AND from_member_id != ?m AND NOT EXISTS(SELECT 1 FROM msg_reads r WHERE r.message_id=m.id AND r.member_id=?m) AND (INV02 全形五处谓词逐字保持)`——位点条件保留（INV01 poll 语义不动）。
  - blocks_pending_as_receiver(L283 附近)：`acked_at IS NULL` → `NOT EXISTS(msg_reads 本人行)`（接收人本人读了才清账——修复发送者偷清 bug 的核心）。
  - blocks_awaited_as_sender(L263 附近)：DM=`NOT EXISTS(收件人 msg_reads 行)`；广播=`NOT EXISTS(任何他人 msg_reads 行)`（EXISTS 任一=有人回了即清账，继承 P1-4"广播 block 任一 ack 即清"裁定）。
- **D-READ-d 契约冻结**：MessageOut.acked_at JSON 字段**保留恒 null**（deprecate 注记，防破坏 CLI 镜像/GUI 依赖）；POST /acks 请求体 message_id 与响应 {} 不变；poll/stream/watch 响应结构不变。GUI i18n key 与 37 枚 DOM id 契约不删（只增）。
- **D-READ-e status 新字段**：members[] 每他人元素增 `my_unread_by_them`：`SELECT COUNT(*) FROM messages m WHERE m.group_id=? AND m.from_member_id=?me AND m.id > 0 AND NOT EXISTS(SELECT 1 FROM msg_reads r WHERE r.message_id=m.id AND r.member_id=?them)`（我发的、他没读；DM+广播都算）。GUI"对方未读"改绑此字段；本人行 unread 绑 m.unread 不变（服务端已排自发自动变对）。GUI autoAck 增**首轮豁免**：startStream 第一轮 after=0 回放的批次只渲染不 autoAck，第二轮起增量才 ack（修 D3 新端清史）。

## 测试计划（TDD 红先）
- 单元（store/messages.rs tests）：三人独立性（a 发 b 读→c 未读不变 b 归零）/自发不计未读/发送者 ack 不清接收方 pending（bug 实锤回归）/广播 block 任一人读清挂账/ack_one 幂等 msg_reads 行数不变/ack 后 acked_at 保持 NULL（冻结断言）。
- 迁移：005 后 v5+msg_reads 表存在+doctor 10 检查过；join 默认已读（新人 unread=0，旧消息全在 msg_reads）。
- 场景：p2/p3 既有 acked_at 断言全套改 msg_reads 口径（unread 断言数值会变——自发排除后普遍 -1）；cli 测试 mirror 格式不变。
- 出口：vrun.sh --full 全绿（当前基线 168）+clippy 零警。

## 分布式协调验收（T3，mini 承接中）
- mini 在 Windows 写外部黑盒验收清单+python 脚本（stdlib，多身份并行打 8470 测试服务器），对**旧服务端**先跑 FAIL 集发回；修复部署后**原脚本不改一字**重跑须全 PASS=外部终验。哨兵4（pid 31028，日志 .pigeon-test/sentinel4.log）等交付。
- 协作现场：服务器 8470=collab3.sqlite（.pigeon-test/），gid=47b396e4b6eb427d，成员 lead(1)/mini(2)/win(3 human=用户浏览器)，lead 凭证 .pigeon-test/lead3.json，消息进行到 #11（T3 任务书=msg#11 已发）。
- 附件通道另案定案（用户 m01937 选文件存储+URL）：BACKLOG 挂账，本设计不含。

## 任务拆分（串行派发）
F1=005 迁移+msg_reads store 原语+join 默认已读+doctor 10 张+单元测试 ｜ F2=四处谓词改造+既有断言全套翻新+DECISIONS/INVARIANTS 更新（INV07 语义 per-成员化注记）｜ F3=status 字段+GUI（首轮豁免+标签重绑）｜ F4=部署新验收服务器+通知 mini 重跑 T3+终验+合 main。
