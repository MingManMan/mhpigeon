# 不变量与守护测试对照表

| 编号 | 不变量 | 守护测试（文件::名） |
|---|---|---|
| INV01 | 位点单调只进不退；acks 不推位点；ack 参数严格 true/false | store/messages.rs::cursor_monotonic_no_redelivery；scenarios/two_member_chat.rs::full_acceptance_scenario(步6/11)、::ack_query_param_is_strictly_parsed；smoke_http.rs(位点默认推进断言) |
| INV02 | DM 仅参与方可见，三读路径谓词一致 | store/messages.rs::dm_visible_only_to_participants；scenarios::full_acceptance_scenario(步5/10.5) |
| INV03 | secret 明文仅 join 响应一次，库内只存 sha256，常数时间比对 | store/members.rs::join_returns_secret_once_and_auth_roundtrip |
| INV04 | doctor 零写入（缺库不建库、不触发迁移/热备） | doctor.rs::doctor_fails_on_missing_file、::doctor_reads_existing_db_without_side_effects |
