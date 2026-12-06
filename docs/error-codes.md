# mhpigeon 错误码全表

HTTP 错误统一契约：`{"error":"<稳定码>"}`（红线4；实现 = `src/error.rs::ApiError`）。

**本表是人类可读源**。机器锁死 = `src/error.rs` 测试 `all_error_variants_match_docs_table`
内硬编码的同一张表（穷尽 match 的 rank 函数 + 行数断言 + 逐行 code/status 比对）：
新增/删改错误码变体而漏改本表（或反之）→ 一致性测试必红。改任何一行，两处同改。

| code | HTTP | 触发场景 | 重试建议 |
|---|---|---|---|
| bad_request | 400 | 请求参数校验失败：poll `?ack` 非 true/false；路径 id 非数字；PATCH settings 空 body 或值越界（INV09 整体拒绝原值不变）；audit limit 非法等 | 不重试，先修正参数 |
| kind_invalid | 400 | join 的 `kind` 不是 `"human"`/`"agent"` | 不重试，改字段值 |
| message_too_large | 400 | send 的 body 字节数超 `message_max_bytes`（出厂 65536；PATCH settings 运行时可调） | 不重试，压缩正文或调高限额 |
| member_secret_invalid | 401 | 鉴权头 `X-Pigeon-Member`/`X-Pigeon-Secret` 缺失、非数字或与库中凭证不符（跨群/查无此 member → 404 member_not_found，见下行） | 不重试，修正凭据（secret 仅入群响应一次性返回） |
| invite_invalid | 401 | join 的 `invite` token 不存在 | 不重试，向群主办重新要 invite |
| admin_unauthorized | 401 | GET /v1/audit：`Authorization: Bearer` 缺失或比对不符 | 不重试，向管理员核对 token（settings 键 `admin_token`） |
| forbidden | 403 | INV06：释放他人登记的资源位（唯一入口=登记人本人） | 不重试，由登记人本人操作 |
| group_not_found | 404 | 路径 `{gid}` 不存在（鉴权提取失败；lease 行 gid/持有组不符同码） | 不重试，核对群 ID |
| member_not_found | 404 | 成员 id 不存在或不在该群（鉴权按 (gid, member_id) 联合查询） | 不重试，核对成员 ID |
| message_not_found | 404 | 消息 id 不存在，或请求者非参与方（acks；统一码不分"存在但无权"防泄漏） | 不重试，核对消息 ID |
| resource_not_found | 404 | INV06：资源 id 不存在 / gid 不符 / 已释放（统一 404 不分泄漏细分） | 不重试，先 GET /v1/groups/{gid}/locks 查活跃清单 |
| name_taken | 409 | 成员名在同群内重复（UNIQUE(group_id,name)） | 不重试，换名 |
| lease_held | 409 | watch 租约被他人活跃持有未过期（acquire）；release 时 holder_id 与持有者不符 | 可重试：等租约 TTL 过期或现 holder 释放后 |
| slot_taken | 409 | 资源 (type,value) 同组已有活跃持有者（INV06 单持有位） | 不重试，先 GET /v1/groups/{gid}/locks 查现持有者 |
| rate_limited | 429 | send 滚动窗计数超 `rate_limit_per_min`（出厂 60；PATCH settings 运行时可调） | 退避重试（下一分钟后，或调高限额） |
| db_error | 500 | 内部 SQLite/存储错误（rusqlite 映射；IO 类手工映射 SQLITE_IOERR） | 退避重试；持续出现请运维跑 `mhpigeon doctor` |
| admin_not_configured | 503 | GET /v1/audit：settings 未配置 `admin_token`，审计面未启用（先于 Bearer 鉴权判定） | 不重试，管理员配置 admin_token 后再调用 |
