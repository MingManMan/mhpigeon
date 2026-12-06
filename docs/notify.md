# Webhook 通知接入（docs/notify.md）

给"消息一到手机就响"的场景：每个成员可注册**一个**回调 URL，凡是**可见发给你的消息**（含你订阅的广播），服务端 POST 到你注册的地址。纯出站 HTTP，消费端不需要任何 mhpigeon 知识。

## 一行注册

```bash
curl -s -X POST "http://127.0.0.1:8470/v1/groups/<gid>/notify" \
  -H 'content-type: application/json' \
  -H 'X-Pigeon-Member: <member_id>' -H 'X-Pigeon-Secret: <secret>' \
  -d '{"url":"https://ntfy.sh/my-pigeon-topic"}'
# → {"notify_url":"https://ntfy.sh/my-pigeon-topic"}
```

改地址=再 POST 一次；注销=`{"url":null}`（或空串）。GUI 的 Webhook tab 是同一接口的表单。注意：SSRF 闸与私网开关见 `SECURITY.md` §2（缺省放行私网，公网部署先读它）。

## ntfy.sh 三分钟上手（免开发）

1. 手机装 ntfy（Google Play / App Store / F-Droid 均有），无需账号。
2. 订阅一个 topic：点右下角 `+` → Subscribe topic → 起个全球唯一的名字（如 `pigeon-zhangsan-7f3k`）。
3. 在 mhpigeon 群成员身份里注册（上面的 curl，url 填 `https://ntfy.sh/pigeon-zhangsan-7f3k`），或 GUI Webhook tab 填同值保存。
4. 让群友给你发条消息——通知栏立刻出现 `mhpigeon[群名]: 他→你 正文`。完。

不想用公共 ntfy.sh？自建 ntfy 或任何 POST 接收端都行，协议相同；私网地址默认允许（`webhook_allow_private="1"`）。

## 投递线格式（body）

单行 UTF-8 文本：

```
mhpigeon[群名]: 发件人名→收件人名 正文
mhpigeon[群名]: 发件人名→all 正文        ← 广播
```

正文内的换行/制表/连续空格压成单空格（保一行语义）；level=2 的 block 消息与高优先级消息同样单行，级别在头里。

## 请求头（五个）

| 头 | 值 |
|---|---|
| `X-Pigeon-Event` | `message`（当前唯一事件） |
| `X-Pigeon-Group` | 群 id（`gid`） |
| `X-Pigeon-From` | 发件成员 **id**（数字串；名字看 body） |
| `X-Pigeon-Msg-Id` | 消息 id（数字串）——**幂等键** |
| `X-Pigeon-Level` | 消息级别 `0`/`1`/`2` |

## 语义与运维

- **at-least-once**：网络抖动/超时（connect 2s、总 5s）后按 `5s×2ⁿ` 退避重试（n=已试次数，上限 300s），**同一条消息可能送达多次**——消费端按 `X-Pigeon-Msg-Id` 去重（ntfy 这类人眼消费可忽略，程序消费务必做）。
- 至多 5 次尝试仍失败 → 该条进 `dead` 终态，不再重试。**投递失败不影响消息本体**（收件人仍可 stream/poll 到）。
- 自查账本：`GET /v1/groups/<gid>/notify/outbox?limit=20` 看本人每条的 `status/attempts/last_error/next_try_at`。dead 行=对方端点当时不可达，消息可在 `GET /v1/groups/<gid>/messages` 或 stream 里补收。
- 广播 block（level=2）通知会发给每个配了 webhook 的收件人各一行；发件人自己不通知。

## 尾注

本机演示可用**团团微信桥**（DeepSeek Harness 的 webhook 入口插件）作消费者：把 notify url 指到桥的接收端，消息即转投微信。它只是演示——**非依赖**，卸掉 DSH 一切照常；对外文档请推 ntfy/自建端点这类中立消费方。
