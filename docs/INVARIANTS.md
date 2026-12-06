# 不变量与守护测试对照表

| 编号 | 不变量 | 守护测试（文件::名） |
|---|---|---|
| INV01 | 位点单调只进不退；acks 不推位点；ack 参数严格 true/false | store/messages.rs::cursor_monotonic_no_redelivery；scenarios/two_member_chat.rs::full_acceptance_scenario(步6/11)、::ack_query_param_is_strictly_parsed；smoke_http.rs(位点默认推进断言) |
| INV02 | DM 仅参与方可见，三读路径谓词一致 | store/messages.rs::dm_visible_only_to_participants；scenarios::full_acceptance_scenario(步5/10.5) |
| INV03 | secret 明文仅 join 响应一次，库内只存 sha256，常数时间比对 | store/members.rs::join_returns_secret_once_and_auth_roundtrip |
| INV04 | doctor 零写入（缺库不建库、不触发迁移/热备） | doctor.rs::doctor_fails_on_missing_file、::doctor_reads_existing_db_without_side_effects |
| INV05 | 一格一哨：每成员至多一活跃租约（leases，PK=member_id），过期自动接管、无 force；错误 holder 不能释放，过期行释放幂等 | store/leases.rs::inv05_*（9 测试：first_acquire/same_holder_reacquire/other_holder_rejected/takeover_after_expiry/release_then_other/release_wrong_holder/expired_invisible/bad_params/member_gid_mismatch） |
| INV07 | block 回执链：level=2 消息闭环**单一事实源=messages.acked_at**（非 NULL 即闭环，无第二状态）；发方挂账（awaiting_reply）与收方欠账（pending_blocks）同源，ack 后两侧同时清空；广播 block 任何人 ack 即全局闭环；receiver 谓词与 INV02 逐字同源（第四/五处）且显式排除自发 | store/messages.rs::inv07_block_chain_closes_on_ack、::inv07_broadcast_block_closes_on_any_ack、::inv07_normal_level_never_blocks；scenarios/p1_block.rs::block_chain_visible_in_status_and_closes_on_ack |
