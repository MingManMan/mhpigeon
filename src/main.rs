use clap::{Parser, Subcommand};
use mhpigeon::cli::{client::ClientCmd, PostCmd};

#[derive(Parser)]
#[command(name = "mhpigeon", version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 启动群聊服务器
    Serve {
        #[arg(long, default_value = "pigeon.sqlite")]
        db: std::path::PathBuf,
        #[arg(long, default_value = "127.0.0.1:8470")]
        listen: String,
    },
    /// 体检数据库并输出诊断
    Doctor {
        #[arg(long, default_value = "pigeon.sqlite")]
        db: std::path::PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// 发信与本地镜像（给不会写 HTTP 的 agent/脚本的入口）
    Post {
        #[command(subcommand)]
        sub: PostCmd,
    },
    /// 备份数据库快照（纯文件操作零 HTTP；活库请先停 serve——单实例纪律）
    Backup {
        /// 源 db 文件
        #[arg(long)]
        db: std::path::PathBuf,
        /// 快照输出路径（已存在需 --force）
        #[arg(long)]
        out: std::path::PathBuf,
        /// 覆盖已存在的输出文件
        #[arg(long)]
        force: bool,
    },
    /// 从快照恢复数据库（恢复后自动跑 doctor 体检，失败即非零退出；活库请先停 serve）
    Restore {
        /// 源备份文件
        #[arg(long)]
        db: std::path::PathBuf,
        /// 恢复目标 db 路径（已存在需 --force）
        #[arg(long)]
        into: std::path::PathBuf,
        /// 覆盖已存在的目标文件
        #[arg(long)]
        force: bool,
    },
    /// 按 retention 策略清理过期消息（默认 dry-run；INV14：未回执 block 永不删、
    /// cursors 绝不触碰；活库请先停 serve——单实例纪律）
    Cleanup {
        /// 目标 db 文件
        #[arg(long)]
        db: std::path::PathBuf,
        /// 覆盖 settings.retention_days（0=永久 no-op；缺省读 settings 键）
        #[arg(long, allow_hyphen_values(true))]
        days: Option<i64>,
        /// 真删（缺省=dry-run 只报候选）
        #[arg(long)]
        yes: bool,
    },
    // P3-5 全客户端命令面 flatten 进顶层：join/send/poll/watch/status/locks(/lock)。
    // `post send|record-failure` 别名保留于 Post 变体，零破坏共存（DECISIONS）。
    #[command(flatten)]
    Client(ClientCmd),
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();
    match Cli::parse().cmd {
        Cmd::Serve { db: db_path, listen } => {
            let conn = mhpigeon::db::open(&db_path)?;
            let state = std::sync::Arc::new(mhpigeon::state::AppState::new(
                conn,
                std::sync::Arc::new(mhpigeon::clock::SystemClock),
                std::sync::Arc::new(mhpigeon::store::notify::UreqHook),
            ));
            // P2-2（D-P2-b）：outbox worker 与进程同生命周期（_wtx/_wh 保活至 main 结束，
            // 进程退出即随 runtime 销毁；无优雅停机需求，at-least-once 容忍中断重投）。
            let (_wtx, wrx) = tokio::sync::oneshot::channel();
            let _wh = mhpigeon::webhook::spawn_outbox_worker(state.clone(), wrx);
            let listener = tokio::net::TcpListener::bind(&listen).await?;
            tracing::info!("mhpigeon serving on {listen}");
            axum::serve(listener, mhpigeon::http::router(state))
                .with_graceful_shutdown(async {
                    let _ = tokio::signal::ctrl_c().await;
                })
                .await?;
        }
        Cmd::Doctor { db, json } => {
            let report = mhpigeon::doctor::run_cli(&db);
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                for c in &report.checks {
                    println!("{} {}: {}", if c.ok { "ok" } else { "fail" }, c.name, c.detail);
                }
                println!("{}", if report.all_pass() { "ALL PASS" } else { "FAILED" });
            }
            if !report.all_pass() {
                std::process::exit(1);
            }
        }
        Cmd::Post { sub } => {
            let code = match sub {
                PostCmd::Send { url, group, member, secret, body, to, level } => {
                    mhpigeon::cli::cmd_send(&url, &group, member, &secret, &body, to, level)
                }
                PostCmd::RecordFailure { group, member, to, level, body } => {
                    mhpigeon::cli::cmd_record_failure(&group, member, &to, level, &body)
                }
            };
            if code != 0 {
                std::process::exit(code);
            }
        }
        Cmd::Backup { db, out, force } => {
            let code = mhpigeon::cli::backup::cmd_backup(&db, &out, force);
            if code != 0 {
                std::process::exit(code);
            }
        }
        Cmd::Restore { db, into, force } => {
            let code = mhpigeon::cli::backup::cmd_restore(&db, &into, force);
            if code != 0 {
                std::process::exit(code);
            }
        }
        Cmd::Cleanup { db, days, yes } => {
            let code = mhpigeon::cli::cleanup::cmd_cleanup(&db, days, yes);
            if code != 0 {
                std::process::exit(code);
            }
        }
        Cmd::Client(c) => {
            let code = mhpigeon::cli::client::run(c);
            if code != 0 {
                std::process::exit(code);
            }
        }
    }
    Ok(())
}
