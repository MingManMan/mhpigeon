# 决策日志（一事件一行）

- 2026-12-06 | 项目命名/许可证/兼容性 | mhpigeon / MIT / 不与 aiteam 协议兼容 | 用户拍板（spec §11）
- 2026-12-06 | 测试执行位置 | 本机可编码编译，一切 cargo test 经 vrun.sh 送 VM | 用户终裁 + spec R7.1
- 2026-12-06 | schema 版本存储 | spec 的 schema_version 单行表以 PRAGMA user_version 实现 | 少一表、SQLite 惯用法、语义等价（计划 T4）
- 2026-12-06 | Cargo.toml 加 [lints.cargo] unused_dependencies="allow" | cargo 1.100 新 lint 对骨架期未用依赖报 warn，-D warnings 门禁必挂 | 任务书预授权"按 lint 提示最小修正"；后续真实代码就位后评估移除（任务1 implementer 报告，控制者审查采纳）
- 2026-12-06 | unread_count 口径 | 可见 ∧ id>位点 ∧ 未个体 ack（acked_at IS NULL）| ack_one（block 回执）不推进位点但要计为已读；与 poll(ack=true) 位点口径共存自洽（任务7 调和，控制者采纳）
- 2026-12-06 | 错误码增补 | member_not_found(404)/kind_invalid(400)/message_not_found(404) | 实施期发现契约缺口即时定码（T6/T7），api.md 按全集写
- 2026-12-06 | ack_one 可见性含广播（to IS NULL）| smoke 暴露 T7 漏广播分支 bug；广播/DM 统一"参与者可 ack"；acked_at 为消息级全局字段（P0 block 回执=群级一次 ack 全员可见）| T8 修复+回归测试
- 2026-12-06 | 心跳口径 | 任意鉴权通过的 API 请求即心跳（更新 last_seen）| status 单独心跳的超集，实现更 DRY（T8）
- 2026-12-06 | 鉴权形态=MemberCtx FromRequestParts 提取器 | 偏离计划"显式 helper"原话，防漏端点更优（终审认可）；require_member 仍为显式函数供复用 | T8 实施，终审补记
- 2026-12-06 | store 签名强化 | join 按 invite 入群返 (Member,secret)；heartbeat/get_member +group_id 参数、返 ApiResult | 防跨群误用，终审认可，补记
- 2026-12-06 | HTTP 形态定稿 | POST 创建/入群返 200（非 201）、healthz=Json("ok")、acks={} | 计划钉死原话偏离，REST 简化取向，客户端从简；以 README API 表为准
- 2026-12-06 | `?ack` 仅认 true/false 其余 400 bad_request（新增通用码） | 终审 Important⑤：静默消费位点危险；P1 通用参数错误复用 bad_request | 终审后修复
- 2026-12-06 | doctor 只读化 | open_with_flags(READ_ONLY)+缺库 fail 短路，承诺零写入(INV04)；垃圾库报告改为逐项 4 失败（sqlite 惰性读头，detail 更全） | 终审 Important①：假阳性修复
- 2026-12-06 | 迁移事务化 | 一迁移=一事务（unchecked_transaction+execute_batch，半途失败 drop 自动 ROLLBACK 零残留）| 触发=002 前终审 Minor②要求；路线=rusqlite 0.32 unchecked_transaction，失败上抛（P1-1）
- 2026-12-06 | 热备条件收窄 | "存在+ver==0+有表"改为"存在+0<ver<SCHEMA_VERSION+有表"：ver=0 陌生库直接迁移不再热备，本体系 v1 库升级前热备不变（.bak-pre1/with_extension 现状保留）| P1-1 规格字面；既有 backup 测试随之改 legacy_v0_db_migrated_without_backup
