-- P4-1（005 / D-READ-a）：per-成员已读事实表 msg_reads——已读唯一事实源。
-- 未发布=无历史债：不回填旧消息行；messages.acked_at 列冻结（保留不删，F2 起停止读写）。
-- PK=(message_id,member_id)：重复标记天然幂等（INSERT OR IGNORE）。
CREATE TABLE msg_reads(message_id INTEGER NOT NULL, member_id INTEGER NOT NULL, read_at INTEGER NOT NULL, PRIMARY KEY(message_id,member_id));
