//! store/notify（P2-2，D-P2-b/c）：webhook 通知注册（members.notify_url 复用 001 列）
//! + outbox 入队（与 send 同锁段，账本一致）+ HttpHook 端口（生产=UreqHook，测试=MockHook）。
//!   at-least-once 语义：outbox pending→sent/dead 状态机，worker 见 crate::webhook。

use crate::clock::Clock;
use crate::error::{ApiError, ApiResult};

/// HTTP 投递端口：block-on 同步签名，worker 经 spawn_blocking 调用。
pub trait HttpHook: Send + Sync {
    /// body=单行文本；headers=k-v；Ok(())=已送达(2xx)；Err(描述)=可重试失败
    fn post(&self, url: &str, body: &str, headers: &[(&str, &str)]) -> Result<(), String>;
}

/// 生产实现：connect_timeout 2s + 总 timeout 5s；2xx=Ok 其余 Err(状态码文本)。
/// Agent 无构造成本敏感问题但建一次即可——OnceLock 惰性单例（ureq::Agent 内部 Arc）。
pub struct UreqHook;

impl UreqHook {
    fn agent() -> &'static ureq::Agent {
        static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
        AGENT.get_or_init(|| {
            ureq::AgentBuilder::new()
                .timeout_connect(std::time::Duration::from_secs(2))
                .timeout(std::time::Duration::from_secs(5))
                .build()
        })
    }
}

impl HttpHook for UreqHook {
    fn post(&self, url: &str, body: &str, headers: &[(&str, &str)]) -> Result<(), String> {
        let mut req = Self::agent().post(url);
        for (k, v) in headers {
            req = req.set(k, v);
        }
        match req.send_string(body) {
            Ok(resp) => {
                let st = resp.status();
                if (200..=299).contains(&st) {
                    Ok(())
                } else {
                    Err(format!("http_{st}"))
                }
            }
            // ureq 2.x：非 2xx 走 Status 分支（此处 3xx/4xx/5xx 也归状态码文本）；
            // 传输类（DNS/连接/超时）走 Transport，to_string 含原因。
            Err(ureq::Error::Status(code, _)) => Err(format!("http_{code}")),
            Err(ureq::Error::Transport(t)) => Err(t.to_string()),
        }
    }
}

/// URL 准入（SSRF 第一道）：仅 http/https；allow_private=false 时拒**字面**私网 IP
/// （不做 DNS 解析——域名类 SSRF 属 SECURITY.md 指引层，P2-7 写）。
/// Err："bad_scheme"（非 http/https 或缺 scheme）、"empty_host"（host 段为空）、"empty"、"private_address_blocked"。
pub fn validate_url(url: &str, allow_private: bool) -> Result<(), &'static str> {
    if url.is_empty() {
        return Err("empty");
    }
    let Some((scheme, rest)) = url.split_once("://") else { return Err("bad_scheme") };
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("bad_scheme");
    }
    // host 段=authority 去 userinfo@ 去 :port；[IPv6] 取括号内。authority 终止于 / ? #。
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostish = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let host = match hostish.strip_prefix('[') {
        Some(inner) => inner.split(']').next().unwrap_or(""),
        None => hostish.split(':').next().unwrap_or(""),
    };
    if host.is_empty() {
        // M-2：独立串与 bad_scheme 分开（对外仍统一 400 bad_request，无契约影响）
        return Err("empty_host");
    }
    if !allow_private && is_private_literal(host) {
        return Err("private_address_blocked");
    }
    Ok(())
}

/// 仅字面 IP 判定（不做 DNS——域名类 SSRF 属指引层，P2-7）。
/// v4：127/8 10/8 172.16/12 192.168/16 100.64/10 169.254/16；v6：::1 fe80::/10。
fn is_private_literal(host: &str) -> bool {
    if let Ok(v4) = host.parse::<std::net::Ipv4Addr>() {
        let o = v4.octets();
        return o[0] == 127
            || o[0] == 10
            || (o[0] == 172 && (16..=31).contains(&o[1]))
            || (o[0] == 192 && o[1] == 168)
            || (o[0] == 100 && (64..=127).contains(&o[1]))
            || (o[0] == 169 && o[1] == 254);
    }
    if let Ok(v6) = host.parse::<std::net::Ipv6Addr>() {
        return v6.is_loopback() || (v6.segments()[0] & 0xffc0) == 0xfe80;
    }
    false
}

/// 注册/注销本人 webhook。成员须存在且在本群（否则 MemberNotFound）。
/// Some(u)：validate_url（allow_private 读 settings `webhook_allow_private` 回退 "1"）
/// 不过→BadRequest；UPDATE notify_url；audit notify_set。
/// None（或 Some("")）：置 NULL；audit notify_clear（原本 NULL 也允许=幂等）。
/// 返回存后的值（Some(url)|None）供端点回显。audit detail 只 {"url":u}——url 非消息正文，允许。
pub fn set_notify(
    conn: &rusqlite::Connection,
    gid: &str,
    member_id: i64,
    url: Option<&str>,
    clock: &dyn Clock,
) -> ApiResult<Option<String>> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM members WHERE id = ?1 AND group_id = ?2",
        rusqlite::params![member_id, gid],
        |r| r.get(0),
    )?;
    if n == 0 {
        return Err(ApiError::MemberNotFound);
    }
    // Some("")归一为注销；注册值去首尾空白（URL 语义空白无意义）
    let norm = url.map(str::trim).filter(|u| !u.is_empty());
    if let Some(u) = norm {
        // 缺键回退 "1"（自托管主场景）；显式 "0" 才开私网闸
        let allow_private = crate::store::setting_str(conn, "webhook_allow_private")
            .map(|v| v != "0")
            .unwrap_or(true);
        validate_url(u, allow_private).map_err(|_| ApiError::BadRequest)?;
    }
    conn.execute(
        "UPDATE members SET notify_url = ?1 WHERE id = ?2 AND group_id = ?3",
        rusqlite::params![norm, member_id, gid],
    )?;
    let action = if norm.is_some() {
        crate::store::audit::action::NOTIFY_SET
    } else {
        crate::store::audit::action::NOTIFY_CLEAR
    };
    crate::store::audit::record(
        conn,
        clock,
        gid,
        Some(member_id),
        action,
        serde_json::json!({"url": norm}),
    )?;
    Ok(norm.map(str::to_string))
}

/// fan-out 命中的新入队行（D-P2-b）。
#[derive(Debug, Clone, PartialEq)]
pub struct FanoutRow {
    pub member_id: i64,
    pub url: String,
    pub msg_id: i64,
}

/// send 成功后同锁段调用：给可见候选（本群、非发件人、已注册 notify_url、
/// DM 只命中目标本人）各插一行 outbox。
/// INV02 服务端 fan-out 视角：消息对候选可见 ⇔ 广播(to NULL)或目标本人；发件人自排除。
/// ON CONFLICT(member_id,msg_id) DO NOTHING——重入幂等；返回本次**新插**行。
pub fn enqueue_for_message(
    conn: &rusqlite::Connection,
    gid: &str,
    msg_id: i64,
    from_id: i64,
    to_id: Option<i64>,
    clock: &dyn Clock,
) -> ApiResult<Vec<FanoutRow>> {
    let now = clock.now_ms();
    let cands: Vec<(i64, String)> = {
        let mut stmt = conn.prepare(
            "SELECT id, notify_url FROM members \
             WHERE group_id = ?1 AND id != ?2 AND notify_url IS NOT NULL AND (?3 IS NULL OR id = ?3)",
        )?;
        let rows = stmt.query_map(rusqlite::params![gid, from_id, to_id], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut v = Vec::new();
        for x in rows {
            v.push(x?);
        }
        v
    };
    let mut out = Vec::new();
    for (mid, url) in cands {
        let ins = conn.execute(
            "INSERT INTO webhook_outbox(member_id, gid, msg_id, url, next_try_at, created_at) \
             VALUES(?1, ?2, ?3, ?4, ?5, ?5) ON CONFLICT(member_id, msg_id) DO NOTHING",
            rusqlite::params![mid, gid, msg_id, url, now],
        )?;
        if ins > 0 {
            out.push(FanoutRow { member_id: mid, url, msg_id });
        }
    }
    Ok(out)
}

/// settings UPSERT（字符串值形制，与 set_setting_i64 同律）——webhook_allow_private 写入用。
pub(crate) fn put_setting_str(
    conn: &rusqlite::Connection,
    key: &str,
    value: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings(key, value) VALUES(?1, ?2) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![key, value],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::MockClock;
    use crate::store::groups::create_group;
    use crate::store::members::join;

    fn setup() -> (rusqlite::Connection, String, String, MockClock) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("t.sqlite");
        std::mem::forget(d);
        let c = crate::db::open(&p).unwrap();
        let g = create_group(&c, "g", &MockClock::new(0)).unwrap();
        (c, g.id, g.invite_token, MockClock::new(1000))
    }
    fn member(c: &rusqlite::Connection, inv: &str, n: &str, ck: &MockClock) -> i64 {
        join(c, inv, n, "agent", ck).unwrap().0.id
    }
    /// 直写 notify_url（不经 set_notify——单测间解耦，enqueue 测试不依赖注册路径）。
    fn set_url(c: &rusqlite::Connection, id: i64, u: &str) {
        c.execute("UPDATE members SET notify_url = ?2 WHERE id = ?1", rusqlite::params![id, u])
            .unwrap();
    }

    #[test]
    fn validate_url_matrix() {
        // 放行面：http/https 齐格；allow_private=true（缺省语义）连字面私网也放行=自托管主场景
        for ok in [
            "http://a.com/x",
            "https://a.com",
            "http://127.0.0.1:8080/n",
            "http://localhost:9/hook",
        ] {
            assert_eq!(validate_url(ok, true), Ok(()), "allow=true 应放行 {ok}");
        }
        // 拒绝面：非 http(s)/缺 scheme/缺 host/空串
        assert_eq!(validate_url("ftp://a", true), Err("bad_scheme"));
        assert_eq!(validate_url("a.com", true), Err("bad_scheme"), "缺 scheme");
        assert_eq!(validate_url("http://", true), Err("empty_host"), "缺 host");
        assert_eq!(validate_url("", true), Err("empty"));
        // allow=false：字面私网 IP 全拦（钉死清单七段 v4 + v4-mapped 外 v6 两段）
        for bad in [
            "http://127.0.0.1",
            "http://10.1.2.3",
            "http://172.16.0.1",
            "http://192.168.4.4",
            "http://100.64.5.6",
            "http://169.254.1.1",
            "http://[::1]:80",
            "http://[fe80::1]",
        ] {
            assert_eq!(validate_url(bad, false), Err("private_address_blocked"), "{bad}");
        }
        // localhost 非字面 IP 不拦——本表只判字面 IP，域名/DNS 类属指引层（P2-7）
        assert_eq!(validate_url("http://localhost", false), Ok(()), "localhost 非字面 IP 不拦");
        // 公网字面 IP 不受 allow_private 影响
        assert_eq!(validate_url("http://8.8.8.8", false), Ok(()));
        // 私网段的边界外：172.15 / 100.63 / 128.0 不拦
        assert_eq!(validate_url("http://172.15.0.1", false), Ok(()));
        assert_eq!(validate_url("http://100.63.0.1", false), Ok(()));
        // 带端口/路径的私网同样拦；大写 scheme 归一
        assert_eq!(validate_url("http://127.0.0.2:8080/x", false), Err("private_address_blocked"));
        assert_eq!(validate_url("HTTPS://Example.COM/x", true), Ok(()));
    }

    #[test]
    fn enqueue_fanout_excludes_sender_and_invisible() {
        let (c, gid, inv, ck) = setup();
        let a = member(&c, &inv, "a", &ck);
        let b = member(&c, &inv, "b", &ck);
        let e = member(&c, &inv, "c", &ck);
        set_url(&c, a, "http://h/a");
        set_url(&c, b, "http://h/b");
        // c 不注册——永不出现在 fan-out
        // a→b DM：只命中 b（c 不可见=INV02；a 自发排除）
        let got = enqueue_for_message(&c, &gid, 1, a, Some(b), &ck).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].member_id, got[0].url.as_str(), got[0].msg_id), (b, "http://h/b", 1));
        // 广播：命中 b、c 中已注册的 b（c 未注册）；不含 a。
        // 注：本群 a/b/c 里注册者只有 a、b——广播候选=非发件人∧已注册={b}；
        // 任务书"广播返回 [b,c]"以 c 注册为前提，此处按 c 不注册语义断言 [b]，
        // 另补 c 注册后的广播断言：
        let got = enqueue_for_message(&c, &gid, 2, a, None, &ck).unwrap();
        assert_eq!(got.iter().map(|r| r.member_id).collect::<Vec<_>>(), vec![b]);
        set_url(&c, e, "http://h/c");
        let got = enqueue_for_message(&c, &gid, 3, a, None, &ck).unwrap();
        let mut ids: Vec<i64> = got.iter().map(|r| r.member_id).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec![b, e], "c 注册后广播命中 [b,c]，不含 a");
        // b→a DM：命中 a
        let got = enqueue_for_message(&c, &gid, 4, b, Some(a), &ck).unwrap();
        assert_eq!(got.iter().map(|r| r.member_id).collect::<Vec<_>>(), vec![a]);
        // 同 msg_id 重入 → UNIQUE DO NOTHING，新插 0 行
        let got = enqueue_for_message(&c, &gid, 4, b, Some(a), &ck).unwrap();
        assert!(got.is_empty(), "重入同 (member,msg) 不得双插");
        // 落库侧核对：msg 4 恰一行
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM webhook_outbox WHERE msg_id = 4", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn format_hook_line_exact() {
        // format_hook_line 定义在 crate::webhook（纯函数，worker 组包用）。
        use crate::webhook::format_hook_line;
        // DM 逐字
        assert_eq!(
            format_hook_line("g1", "alice", Some("bob"), "hi there"),
            "mhpigeon[g1]: alice→bob hi there"
        );
        // 广播 →all
        assert_eq!(
            format_hook_line("g1", "alice", None, "yo"),
            "mhpigeon[g1]: alice→all yo"
        );
        // 空白压缩（含换行/制表/多空格）
        assert_eq!(
            format_hook_line("群", "a", None, "a  b\t\nc"),
            "mhpigeon[群]: a→all a b c"
        );
        // 全空白 body → 压缩为空
        assert_eq!(format_hook_line("g", "a", None, "   "), "mhpigeon[g]: a→all ");
    }
}
