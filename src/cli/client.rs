//! P3-5 CLI 全客户端命令面：join/send/poll/watch/status/locks——R6"任何 AI 窗口一条命令接入"。
//! 共享 req helper（ureq blocking，零新依赖）；人话错误面=一行 `error: <code> (HTTP <status>)`
//! +已知码中文提示（对照 docs/error-codes.md）；成功面 --json 透传原始 API JSON。
//! post send/record-failure 别名在 cli/mod.rs 原样共存（零破坏），send 镜像面复用其函数。

use std::path::Path;

use clap::{Args, Subcommand};
use serde_json::{json, Value};

use crate::cli::{failure_cmd, mirror_line, write_mirror};
use crate::clock::{Clock, SystemClock};

/// 客户端接入四参（join 之外的子命令全必填；Option 化因 join 不需要 member/secret，
/// 必填性在 need() 统一人话报错 exit 2=同 clap 参数错误惯例）。
#[derive(Args)]
pub struct ClientOpts {
    /// 服务器 base URL，如 http://127.0.0.1:8470
    #[arg(long)]
    pub url: Option<String>,
    /// 群 ID
    #[arg(long)]
    pub group: Option<String>,
    /// 成员 ID（join 输出里拿）
    #[arg(long)]
    pub member: Option<i64>,
    /// 成员 secret（join 一次性返回，本地自存）
    #[arg(long)]
    pub secret: Option<String>,
}

impl ClientOpts {
    /// 四参齐检；缺任一 → 人话报错返回 exit 2。
    fn need(&self) -> Result<(&str, &str, i64, &str), i32> {
        if self.url.is_none() {
            return Err(missing("url"));
        }
        if self.group.is_none() {
            return Err(missing("group"));
        }
        if self.member.is_none() {
            return Err(missing("member"));
        }
        if self.secret.is_none() {
            return Err(missing("secret"));
        }
        Ok((
            self.url.as_deref().unwrap(),
            self.group.as_deref().unwrap(),
            self.member.unwrap(),
            self.secret.as_deref().unwrap(),
        ))
    }
    /// 鉴权头对（X-Pigeon-Member/-Secret）。
    fn auth(&self, member: i64, secret: &str) -> [(&'static str, String); 2] {
        [
            ("X-Pigeon-Member", member.to_string()),
            ("X-Pigeon-Secret", secret.to_string()),
        ]
    }
}

/// `lock` 操作子组（API 实形：登记人=鉴权成员本人，无 holder/ttl 入参——见 DECISIONS）。
#[derive(Subcommand)]
pub enum LockSub {
    /// 登记独占锁位（key=资源类型 value=资源标识；同键活跃 409 slot_taken）
    Acquire {
        #[command(flatten)]
        opts: ClientOpts,
        #[arg(long)]
        key: String,
        #[arg(long)]
        value: String,
        #[arg(long)]
        note: Option<String>,
        /// 打印原始 API JSON
        #[arg(long)]
        json: bool,
    },
    /// 释放锁位（仅登记人本人可释放，403/404 见 error-codes）
    Release {
        #[command(flatten)]
        opts: ClientOpts,
        #[arg(long)]
        id: i64,
        /// 打印原始 API JSON
        #[arg(long)]
        json: bool,
    },
}

/// 顶层客户端子命令组（main.rs flatten 挂载；`post send` 别名共存零破坏）。
#[derive(Subcommand)]
pub enum ClientCmd {
    /// 建群（零终端路径 CLI 面）：一次性打印 群 id/邀请码/现成邀请链接
    CreateGroup {
        #[arg(long)]
        url: String,
        /// 群名（任意字符串，服务端不校验）
        #[arg(long)]
        name: String,
        /// 透传 API JSON 并附 join_url 键（group_id/invite_token/join_url 三键）
        #[arg(long)]
        json: bool,
    },
    /// 邀请码入群（member_id+secret 一次性打印，secret 请立即自存）
    Join {
        #[arg(long)]
        url: String,
        #[arg(long)]
        group: String,
        /// 邀请码（群主办发）
        #[arg(long)]
        invite: String,
        /// 成员名（同群唯一，重复 409 name_taken）
        #[arg(long)]
        name: String,
        /// 成员类型
        #[arg(long, value_parser = ["human", "agent"], default_value = "agent")]
        kind: String,
        /// 打印原始 API JSON
        #[arg(long)]
        json: bool,
    },
    /// 发消息（服务端落账+本地镜像，同 post send；--target-group 同名跨群转发）
    Send {
        #[command(flatten)]
        opts: ClientOpts,
        /// 消息正文（原样）
        #[arg(long)]
        body: String,
        /// DM 收件成员 id；缺省=广播
        #[arg(long)]
        to: Option<i64>,
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(i64).range(0..=2))]
        level: i64,
        /// 目标群 gid（同名成员=同实体，落 B 邮箱）
        #[arg(long)]
        target_group: Option<String>,
        /// 打印原始 API JSON
        #[arg(long)]
        json: bool,
    },
    /// 增量拉取（推进消费位点，INV01 单调；--no-ack=只看不推）
    Poll {
        #[command(flatten)]
        opts: ClientOpts,
        /// 不推进位点（peek；位点留给下次 ack 消费）
        #[arg(long)]
        no_ack: bool,
        /// 仅显示前 N 条（服务端无 limit 参数：ack=true 时整批仍被消费——DECISIONS）
        #[arg(long)]
        limit: Option<usize>,
        /// 打印原始 API JSON
        #[arg(long)]
        json: bool,
    },
    /// 长轮询一次：有首批即退、窗尽空也退 0（agent 自循环节拍，非驻留——DECISIONS）
    Watch {
        #[command(flatten)]
        opts: ClientOpts,
        /// 租约持有者标识（下轮续用同名=恒 Ok；换名会被未过期租约 409）
        #[arg(long)]
        holder: String,
        /// 长轮询窗秒（客户端请求总超时 35s，建议 ≤30）
        #[arg(long, default_value_t = 25)]
        timeout: u32,
        /// 打印原始 API JSON
        #[arg(long)]
        json: bool,
    },
    /// 群成员状态（每行 name kind online/offline last_seen [watching]）
    Status {
        #[command(flatten)]
        opts: ClientOpts,
        /// 打印原始 API JSON
        #[arg(long)]
        json: bool,
    },
    /// 活跃资源锁位清单（INV06 单持有位）
    Locks {
        #[command(flatten)]
        opts: ClientOpts,
        /// 打印原始 API JSON
        #[arg(long)]
        json: bool,
    },
    /// 资源锁位操作（acquire/release）
    Lock {
        #[command(subcommand)]
        sub: LockSub,
    },
}

/// CLI 入口：执行一条 client 命令返回进程 exit code（0 成功；1 HTTP/网络错误；2 缺参）。
pub fn run(cmd: ClientCmd) -> i32 {
    match cmd {
        ClientCmd::CreateGroup { url, name, json } => cmd_create_group(&url, &name, json),
        ClientCmd::Join { url, group, invite, name, kind, json } => {
            cmd_join(&url, &group, &invite, &name, &kind, json)
        }
        ClientCmd::Send { opts, body, to, level, target_group, json } => {
            cmd_send(&opts, &body, to, level, target_group, json)
        }
        ClientCmd::Poll { opts, no_ack, limit, json } => cmd_poll(&opts, no_ack, limit, json),
        ClientCmd::Watch { opts, holder, timeout, json } => cmd_watch(&opts, &holder, timeout, json),
        ClientCmd::Status { opts, json } => cmd_status(&opts, json),
        ClientCmd::Locks { opts, json } => cmd_locks(&opts, json),
        ClientCmd::Lock { sub } => match sub {
            LockSub::Acquire { opts, key, value, note, json } => {
                cmd_lock_acquire(&opts, &key, &value, note.as_deref(), json)
            }
            LockSub::Release { opts, id, json } => cmd_lock_release(&opts, id, json),
        },
    }
}

/// 共享 HTTP：connect 3s/总 35s（watch 窗 25s+余量）；非 2xx → Err(status, error 码, 原体)；
/// 传输失败 → Err(0, "network", Null)；成功=响应体 JSON（空体→Null）。
fn req(
    method: &str,
    base: &str,
    path: &str,
    headers: &[(&str, String)],
    body: Option<Value>,
) -> Result<Value, (u16, String, Value)> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(3))
        .timeout(std::time::Duration::from_secs(35))
        .build();
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let mut r = match method {
        "POST" => agent.post(&url),
        _ => agent.get(&url),
    };
    for (k, v) in headers {
        r = r.set(k, v);
    }
    let send = match body {
        Some(b) => r.send_json(b),
        None => r.call(),
    };
    match send {
        Ok(resp) => Ok(resp.into_json().unwrap_or(Value::Null)),
        Err(ureq::Error::Status(code, resp)) => {
            let v: Value = resp.into_json().unwrap_or(Value::Null);
            let ec = v.get("error").and_then(Value::as_str).unwrap_or("unknown").to_string();
            Err((code, ec, v))
        }
        Err(ureq::Error::Transport(_)) => Err((0, "network".into(), Value::Null)),
    }
}

/// 人话错误面：一行 `error: <code> (HTTP <status>)` +已知码中文提示；未知码附回显 body。
fn die(status: u16, code: &str, body: &Value) -> i32 {
    let head = if status == 0 {
        format!("error: {code}")
    } else {
        format!("error: {code} (HTTP {status})")
    };
    match hint(code) {
        Some(h) => eprintln!("{head} — {h}"),
        None => {
            eprintln!("{head}");
            if !body.is_null() {
                eprintln!("  server body: {body}");
            }
        }
    }
    1
}

/// 已知码→一句中文提示（docs/error-codes.md 的人类转写；改表两处同看）。
fn hint(code: &str) -> Option<&'static str> {
    Some(match code {
        "bad_request" => "请求参数不合法，先修正参数",
        "kind_invalid" => "--kind 只能是 human 或 agent",
        "message_too_large" => "正文超限额，压缩或调高 settings.message_max_bytes",
        "member_secret_invalid" => "凭证不符或缺失——secret 仅 join 时一次性返回，核对 member/secret",
        "invite_invalid" => "邀请码无效，向群主办重新要 invite",
        "admin_unauthorized" => "admin Bearer 不符，向管理员核对 token",
        "forbidden" => "只能释放本人登记的锁位（INV06）",
        "group_not_found" => "群不存在，核对 --group",
        "member_not_found" => "成员不存在或不在该群，核对 --member",
        "message_not_found" => "消息不存在或非参与方",
        "resource_not_found" => "锁位不存在/已释放，先 locks 查活跃清单",
        "name_taken" => "成员名同群重复，换名",
        "lease_held" => "watch 租约被他人持有——等其过期或续用同 holder 重试",
        "slot_taken" => "锁位已有活跃持有者，先 locks 查现 holder",
        "rate_limited" => "发送过快，下一分钟退避重试或调高限额",
        "db_error" => "服务端存储错误，退避重试；持续则运维跑 doctor",
        "admin_not_configured" => "服务端未配置 admin_token",
        "network" => "无法连上服务器，检查 --url 与网络",
        _ => return None,
    })
}

/// 必填公共参数缺失的人话报错（exit 2=同 clap 参数错误惯例）。
fn missing(name: &str) -> i32 {
    eprintln!("error: missing required argument --{name}");
    2
}

/// query/path 值 percent 编码（零依赖小函数；holder 是用户输入可含中文/空格/&）。
fn qenc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 人读消息行 `<id>  L<level>  <from>→<to|all>  <body>`（poll 响应实形无 name→id 代表，DECISIONS）。
fn msg_line(m: &Value) -> String {
    let to = m
        .get("to_member_id")
        .and_then(Value::as_i64)
        .map(|t| t.to_string())
        .unwrap_or_else(|| "all".to_string());
    format!(
        "{}  L{}  {}→{to}  {}",
        m["id"],
        m["level"],
        m["from_member_id"],
        m["body"].as_str().unwrap_or("")
    )
}

/// 消息数组人读输出（limit=显示层截断）；空集打 empty 行。
fn print_msgs(v: &Value, limit: Option<usize>, empty: &str) -> i32 {
    let msgs = v.get("messages").and_then(Value::as_array);
    match msgs {
        Some(a) if !a.is_empty() => {
            for m in a.iter().take(limit.unwrap_or(usize::MAX)) {
                println!("{}", msg_line(m));
            }
        }
        _ => println!("{empty}"),
    }
    0
}

/// 建群 join_url 拼接=GUI init 消费形（index.html：`/?invite=…&server=…&gid=…`，
/// server 值 percent 编码对齐 encodeURIComponent）；base 尾斜杠归一防 `//?`。
fn join_link(base: &str, tok: &str, gid: &str) -> String {
    let base = base.trim_end_matches('/');
    format!("{base}/?invite={}&server={}&gid={}", qenc(tok), qenc(base), qenc(gid))
}

fn cmd_create_group(url: &str, name: &str, as_json: bool) -> i32 {
    match req("POST", url, "/v1/groups", &[], Some(json!({ "name": name }))) {
        Ok(mut v) => {
            let gid = v["group_id"].as_str().unwrap_or_default().to_string();
            let tok = v["invite_token"].as_str().unwrap_or_default().to_string();
            let link = join_link(url, &tok, &gid);
            if as_json {
                // 透传 API 面+客户端拼的 join_url（人/AI 拿链接即用，抄录环节=零）
                v["join_url"] = json!(link);
                println!("{v}");
                return 0;
            }
            println!("group_id: {gid}");
            println!("invite_token: {tok}");
            println!("join_url: {link}");
            0
        }
        Err((s, c, b)) => die(s, &c, &b),
    }
}

fn cmd_join(url: &str, group: &str, invite: &str, name: &str, kind: &str, as_json: bool) -> i32 {
    let path = format!("/v1/groups/{}/members", qenc(group));
    match req("POST", url, &path, &[], Some(json!({"invite": invite, "name": name, "kind": kind}))) {
        Ok(v) => {
            if as_json {
                println!("{v}");
                return 0;
            }
            println!("member_id: {}", v["member_id"]);
            println!("secret: {}", v["secret"].as_str().unwrap_or(""));
            println!("secret 仅此一次返回，请立即保存");
            0
        }
        Err((s, c, b)) => die(s, &c, &b),
    }
}

/// 顶层 send：POST 走 req，成功镜像面照抄 cmd_send 语义（复用 mirror_line/write_mirror，
/// ts 兜底同款 created_at 缺→墙钟）；失败面=人话错误+可整行复制补录命令 exit 1。
fn cmd_send(
    opts: &ClientOpts,
    body: &str,
    to: Option<i64>,
    level: i64,
    target_group: Option<String>,
    as_json: bool,
) -> i32 {
    let (url, group, member, secret) = match opts.need() {
        Ok(t) => t,
        Err(c) => return c,
    };
    let mut payload = json!({ "body": body, "to": to, "level": level });
    if let Some(tg) = &target_group {
        payload["target_group"] = json!(tg);
    }
    let path = format!("/v1/groups/{}/messages", qenc(group));
    match req("POST", url, &path, &opts.auth(member, secret), Some(payload)) {
        Ok(v) => {
            let ts = v
                .get("created_at")
                .and_then(|c| c.as_i64())
                .filter(|c| *c >= 0)
                .map(|c| c as u64)
                .unwrap_or_else(|| SystemClock.now_ms());
            // 镜像=便利品：写失败仅警告不改 exit（承 cmd_send P1-8 裁定）。
            if let Err(e) = write_mirror(Path::new("."), group, &mirror_line(ts, member, to, level, body)) {
                eprintln!("mirror-write-failed: {e}");
            }
            if as_json {
                println!("{v}");
                return 0;
            }
            let mut line = format!("sent id={}", v["message_id"]);
            if let Some(ft) = v.get("forwarded_to").and_then(Value::as_str) {
                line.push_str(&format!(" forwarded_to={ft}"));
            }
            println!("{line}");
            0
        }
        Err((s, c, b)) => {
            die(s, &c, &b);
            // 补录命令行独占一行=可整行复制（跨群失败按普通本地补录，failure_cmd 形制原样）。
            eprintln!("{}", failure_cmd(group, member, to, level, body));
            1
        }
    }
}

fn cmd_poll(opts: &ClientOpts, no_ack: bool, limit: Option<usize>, as_json: bool) -> i32 {
    let (url, group, member, secret) = match opts.need() {
        Ok(t) => t,
        Err(c) => return c,
    };
    // ack 缺省 true（服务端语义）：不传参即缺省面；--no-ack 显式 false。
    let path = format!(
        "/v1/groups/{}/messages{}",
        qenc(group),
        if no_ack { "?ack=false" } else { "" }
    );
    match req("GET", url, &path, &opts.auth(member, secret), None) {
        Ok(v) => {
            if as_json {
                println!("{v}");
                return 0;
            }
            print_msgs(&v, limit, "(no new messages)")
        }
        Err((s, c, b)) => die(s, &c, &b),
    }
}

fn cmd_watch(opts: &ClientOpts, holder: &str, timeout: u32, as_json: bool) -> i32 {
    let (url, group, member, secret) = match opts.need() {
        Ok(t) => t,
        Err(c) => return c,
    };
    let path = format!(
        "/v1/groups/{}/watch?holder={}&timeout={timeout}",
        qenc(group),
        qenc(holder)
    );
    match req("GET", url, &path, &opts.auth(member, secret), None) {
        Ok(v) => {
            if as_json {
                println!("{v}");
                return 0;
            }
            // 空窗退 0=agent 自循环节拍信号，非错误（DECISIONS：watch 非驻留）。
            print_msgs(&v, None, "(no messages in window)")
        }
        Err((s, c, b)) => die(s, &c, &b),
    }
}

fn cmd_status(opts: &ClientOpts, as_json: bool) -> i32 {
    let (url, group, member, secret) = match opts.need() {
        Ok(t) => t,
        Err(c) => return c,
    };
    let path = format!("/v1/groups/{}/status", qenc(group));
    match req("GET", url, &path, &opts.auth(member, secret), None) {
        Ok(v) => {
            if as_json {
                println!("{v}");
                return 0;
            }
            for m in v["members"].as_array().cloned().unwrap_or_default() {
                let seen = m["last_seen"].to_string(); // Number→ts、Null→"null"
                let watching = if m["watching"].as_bool().unwrap_or(false) {
                    " watching"
                } else {
                    ""
                };
                println!(
                    "{}  {}  {}  last_seen={seen}{}",
                    m["name"].as_str().unwrap_or(""),
                    m["kind"].as_str().unwrap_or(""),
                    if m["online"].as_bool().unwrap_or(false) { "online" } else { "offline" },
                    watching,
                );
            }
            0
        }
        Err((s, c, b)) => die(s, &c, &b),
    }
}

fn cmd_locks(opts: &ClientOpts, as_json: bool) -> i32 {
    let (url, group, member, secret) = match opts.need() {
        Ok(t) => t,
        Err(c) => return c,
    };
    let path = format!("/v1/groups/{}/locks", qenc(group));
    match req("GET", url, &path, &opts.auth(member, secret), None) {
        Ok(v) => {
            if as_json {
                println!("{v}");
                return 0;
            }
            let rs = v["resources"].as_array().cloned().unwrap_or_default();
            if rs.is_empty() {
                println!("(no locks)");
            }
            for r in rs {
                // Resource serde 键实形 rtype/rvalue/member_id（表义列名，无 holder 字段）。
                println!(
                    "{} {}={} holder={}",
                    r["id"],
                    r["rtype"].as_str().unwrap_or(""),
                    r["rvalue"].as_str().unwrap_or(""),
                    r["member_id"],
                );
            }
            0
        }
        Err((s, c, b)) => die(s, &c, &b),
    }
}

fn cmd_lock_acquire(
    opts: &ClientOpts,
    key: &str,
    value: &str,
    note: Option<&str>,
    as_json: bool,
) -> i32 {
    let (url, group, member, secret) = match opts.need() {
        Ok(t) => t,
        Err(c) => return c,
    };
    // API 实形 LockReq{type,value,note?}：--key→type 维度（行格式 `<type>=<value>` 对齐）；
    // 持有者=鉴权成员本人（API 无 holder/ttl 参数——任务书"body 实形读 routes"裁定）。
    let mut b = json!({ "type": key, "value": value });
    if let Some(n) = note {
        b["note"] = json!(n);
    }
    let path = format!("/v1/groups/{}/locks", qenc(group));
    match req("POST", url, &path, &opts.auth(member, secret), Some(b)) {
        Ok(v) => {
            if as_json {
                println!("{v}");
                return 0;
            }
            println!("acquired id={} {}={}", v["id"], key, value);
            0
        }
        Err((s, c, b)) => die(s, &c, &b),
    }
}

fn cmd_lock_release(opts: &ClientOpts, id: i64, as_json: bool) -> i32 {
    let (url, group, member, secret) = match opts.need() {
        Ok(t) => t,
        Err(c) => return c,
    };
    let path = format!("/v1/groups/{}/locks/{}/release", qenc(group), id);
    match req("POST", url, &path, &opts.auth(member, secret), None) {
        Ok(v) => {
            if as_json {
                println!("{v}");
                return 0;
            }
            println!("released id={id}");
            0
        }
        Err((s, c, b)) => die(s, &c, &b),
    }
}

#[cfg(test)]
mod tests {
    use super::qenc;

    #[test]
    fn qenc_percent_encodes_non_unreserved() {
        // 路径/query 安全字符直通；空格/中文/&/= 全 %XX（UTF-8 字节级）
        assert_eq!(qenc("abc-123_.~"), "abc-123_.~");
        assert_eq!(qenc("a b"), "a%20b");
        assert_eq!(qenc("k=v&h"), "k%3Dv%26h");
        assert_eq!(qenc("中"), "%E4%B8%AD");
    }
}
