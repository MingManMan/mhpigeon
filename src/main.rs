use clap::{Parser, Subcommand};
use mhpigeon::cli::PostCmd;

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
    }
    Ok(())
}
