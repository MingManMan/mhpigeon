//! post 子命令：给不会写 HTTP 的 agent/脚本一个发信入口，成功在本地留一行镜像。
//! 镜像=便利品非事实源（消息已进服务器账本后，本地写失败只 stderr 警告不改 exit 语义）。
pub mod backup;
pub mod cleanup;
pub mod client;

use std::io::Write;
use std::path::Path;

use clap::Subcommand;
use serde_json::json;

use crate::clock::{Clock, SystemClock};

/// `mhpigeon post` 子命令组（main.rs 挂载）。
#[derive(Subcommand)]
pub enum PostCmd {
    /// 发一条消息；成功时在本地 ./.mhpigeon/mirror-<gid>.md 追加一行镜像
    Send {
        /// 服务器 base URL，如 http://127.0.0.1:8470
        #[arg(long)]
        url: String,
        #[arg(long)]
        group: String,
        #[arg(long)]
        member: i64,
        #[arg(long)]
        secret: String,
        #[arg(long)]
        body: String,
        /// DM 收件成员 id；缺省=广播
        #[arg(long)]
        to: Option<i64>,
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(i64).range(0..=2))]
        level: i64,
    },
    /// 补录一条发送失败的消息（镜像行尾标 SEND-FAILED，不触网）
    RecordFailure {
        #[arg(long)]
        group: String,
        #[arg(long)]
        member: i64,
        /// DM 收件人：all 或成员 id
        #[arg(long, default_value = "all")]
        to: String,
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(i64).range(0..=2))]
        level: i64,
        #[arg(long)]
        body: String,
    },
}

/// 执行 `post send`，返回进程 exit code（0=成功含镜像写失败警告；1=任何发送失败）。
pub fn cmd_send(
    url: &str,
    group: &str,
    member: i64,
    secret: &str,
    body: &str,
    to: Option<i64>,
    level: i64,
) -> i32 {
    let full = format!("{}/v1/groups/{}/messages", url.trim_end_matches('/'), group);
    let result = ureq::post(&full)
        .set("X-Pigeon-Member", &member.to_string())
        .set("X-Pigeon-Secret", secret)
        .send_json(json!({ "body": body, "to": to, "level": level }));
    match result {
        // ureq blocking 默认语义：2xx→Ok，非 2xx→Err(Status)（见任务书已知坑）。
        Ok(resp) => {
            // ts 源=响应 created_at；现状 send 响应仅 message_id → 客户端 now_ms 兜底（DECISIONS）。
            let v: serde_json::Value = resp.into_json().unwrap_or_default();
            let ts = v
                .get("created_at")
                .and_then(|c| c.as_i64())
                .filter(|c| *c >= 0)
                .map(|c| c as u64)
                .unwrap_or_else(|| SystemClock.now_ms());
            let line = mirror_line(ts, member, to, level, body);
            // 镜像=便利品：写失败仅警告不改 exit（消息已进服务器账本，本地非事实源）。
            if let Err(e) = write_mirror(Path::new("."), group, &line) {
                eprintln!("mirror-write-failed: {e}");
            }
            0
        }
        Err(e) => {
            let reason = match e {
                ureq::Error::Status(code, r) => {
                    let detail = r.into_string().unwrap_or_default().replace(['\n', '\r'], " ");
                    format!("HTTP {code} {detail}")
                }
                ureq::Error::Transport(t) => format!("transport error: {t}"),
            };
            eprintln!("send-failed: {reason}");
            // 补录命令独占一行、原文输出=可整行复制。
            eprintln!("{}", failure_cmd(group, member, to, level, body));
            1
        }
    }
}

/// 执行 `post record-failure`（纯本地）。--to 非法 → clap 值错误语义 exit 2。
pub fn cmd_record_failure(group: &str, member: i64, to: &str, level: i64, body: &str) -> i32 {
    let to = match to {
        "all" => None,
        n => match n.parse::<i64>() {
            Ok(v) => Some(v),
            Err(_) => {
                eprintln!("error: invalid value '{n}' for '--to <ID|all>'");
                return 2;
            }
        },
    };
    let ts = SystemClock.now_ms();
    let line = format!("{} SEND-FAILED", mirror_line(ts, member, to, level, body));
    if let Err(e) = write_mirror(Path::new("."), group, &line) {
        // 本命令唯一职责就是写镜像行：写失败=命令失败（与 send 的"便利品"语义有别）。
        eprintln!("mirror-write-failed: {e}");
        return 1;
    }
    0
}

/// body 单行化：连续空白（空格/\t/\r/\n 等）压成单空格，首尾空白消除。
fn flatten(body: &str) -> String {
    body.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 镜像一行的纯格式化（无 IO，供单测逐字节钉死格式）。to=None → `all`。
pub fn mirror_line(ts: u64, from: i64, to: Option<i64>, level: i64, body: &str) -> String {
    let to_s = match to {
        Some(t) => t.to_string(),
        None => "all".to_string(),
    };
    format!("- ts={ts} from={from} to={to_s} level={level} body={}", flatten(body))
}

/// 追加一行到 `<base>/.mhpigeon/mirror-<gid>.md`（O_APPEND create；P1 单进程假设无 flock）。
pub fn write_mirror(base: &Path, gid: &str, line: &str) -> std::io::Result<()> {
    let dir = base.join(".mhpigeon");
    std::fs::create_dir_all(&dir)?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("mirror-{gid}.md")))?;
    writeln!(f, "{line}")
}

/// 发送失败时的可整行复制补录命令（body 单行化后单引号包裹；内嵌 ' 走 POSIX '\'' 转义）。
pub fn failure_cmd(group: &str, member: i64, to: Option<i64>, level: i64, body: &str) -> String {
    let to_s = match to {
        Some(t) => t.to_string(),
        None => "all".to_string(),
    };
    let quoted = format!("'{}'", flatten(body).replace('\'', r#"'\''"#));
    format!(
        "mhpigeon post record-failure --group {group} --member {member} --to {to_s} --level {level} --body {quoted}"
    )
}

#[cfg(test)]
mod tests {
    use super::{failure_cmd, mirror_line, write_mirror};

    #[test]
    fn mirror_line_format_exact() {
        // 格式逐字钉死（任务书 P1-8）：- ts=<t> from=<id> to=<id|all> level=<n> body=<空白压缩后原文>
        assert_eq!(
            mirror_line(123, 7, None, 2, "你好 世界"),
            "- ts=123 from=7 to=all level=2 body=你好 世界"
        );
        // \r\n\t 等连续空白压成单空格
        assert_eq!(
            mirror_line(1, 2, None, 0, "a\r\n\t b"),
            "- ts=1 from=2 to=all level=0 body=a b"
        );
        // 首尾空白同样消除（单行化）
        assert_eq!(
            mirror_line(9, 1, None, 0, "  pad  ing  "),
            "- ts=9 from=1 to=all level=0 body=pad ing"
        );
        // 绝不产出内嵌换行（镜像一消息一行）
        assert!(!mirror_line(1, 1, None, 0, "x\ny").contains('\n'));
    }

    #[test]
    fn mirror_line_to_id() {
        assert_eq!(
            mirror_line(5, 7, Some(3), 1, "hi"),
            "- ts=5 from=7 to=3 level=1 body=hi"
        );
    }

    #[test]
    fn failure_cmd_is_copyable_one_liner() {
        // 补录命令可整行复制：单引号包裹 body，内嵌 ' 走 POSIX '\'' 转义
        let c = failure_cmd("g1", 7, None, 2, "it's\n broken  msg");
        assert_eq!(
            c,
            r#"mhpigeon post record-failure --group g1 --member 7 --to all --level 2 --body 'it'\''s broken msg'"#
        );
        assert!(!c.contains('\n'));
        assert_eq!(
            failure_cmd("g1", 7, Some(4), 0, "b"),
            "mhpigeon post record-failure --group g1 --member 7 --to 4 --level 0 --body 'b'"
        );
    }

    #[test]
    fn write_mirror_creates_dir_and_appends() {
        let d = tempfile::tempdir().unwrap();
        write_mirror(d.path(), "gX", "- ts=1 from=1 to=all level=0 body=a").unwrap();
        write_mirror(d.path(), "gX", "- ts=2 from=1 to=all level=0 body=b").unwrap();
        let t = std::fs::read_to_string(d.path().join(".mhpigeon/mirror-gX.md")).unwrap();
        assert_eq!(t.lines().count(), 2);
        assert!(t.ends_with('\n'));
    }
}
