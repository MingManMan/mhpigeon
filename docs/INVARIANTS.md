# 不变量与守护测试对照表

| 编号 | 不变量 | 守护测试（文件::名） |
|---|---|---|
| INV01 | 位点单调只进不退；acks 不推位点；ack 参数严格 true/false | store/messages.rs::cursor_monotonic_no_redelivery；scenarios/two_member_chat.rs::full_acceptance_scenario(步6/11)、::ack_query_param_is_strictly_parsed；smoke_http.rs(位点默认推进断言) |
| INV02 | DM 仅参与方可见，三读路径谓词一致 | store/messages.rs::dm_visible_only_to_participants；scenarios::full_acceptance_scenario(步5/10.5) |
| INV03 | secret 明文仅 join 响应一次，库内只存 sha256，常数时间比对 | store/members.rs::join_returns_secret_once_and_auth_roundtrip |
| INV04 | doctor 零写入（缺库不建库、不触发迁移/热备） | doctor.rs::doctor_fails_on_missing_file、::doctor_reads_existing_db_without_side_effects |
| INV05 | 一格一哨：每成员至多一活跃租约（leases，PK=member_id），过期自动接管、无 force；错误 holder 不能释放，过期行释放幂等 | store/leases.rs::inv05_*（9 测试：first_acquire/same_holder_reacquire/other_holder_rejected/takeover_after_expiry/release_then_other/release_wrong_holder/expired_invisible/bad_params/member_gid_mismatch） |
| INV07 | block 回执链：level=2 消息闭环**单一事实源=messages.acked_at**（非 NULL 即闭环，无第二状态）；发方挂账（awaiting_reply）与收方欠账（pending_blocks）同源，ack 后两侧同时清空；广播 block 任何人 ack 即全局闭环；receiver 谓词与 INV02 逐字同源（第四/五处）且显式排除自发 | store/messages.rs::inv07_block_chain_closes_on_ack、::inv07_broadcast_block_closes_on_any_ack、::inv07_normal_level_never_blocks；scenarios/p1_block.rs::block_chain_visible_in_status_and_closes_on_ack |
| INV08 | 关键动作必留审计痕：group_create/join/send/ack/lease_acquire/lease_release/audit_read 七动作同步落 audit 表（写失败=整体 500，宁过报不漏报；409 被拒不落）；**detail 永不含消息正文**（send 只记 msg_id/to/level/size 四字段，size=body 字节数）；poll/watch 高频读不审计 | store/audit.rs::audit_record_then_list_desc_and_paging、::audit_record_rejects_scalar_detail_and_empty_action、::audit_gid_filter_isolates；scenarios/p1_audit.rs::audit_action_trail_order_and_self_read（action 集合+顺序）、::audit_send_detail_excludes_body（contains 正文必须 false）、::audit_lease_release_recorded_and_rejected_lease_not |
