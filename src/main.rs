use clap::{Parser, Subcommand};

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
            ));
            let listener = tokio::net::TcpListener::bind(&listen).await?;
            tracing::info!("mhpigeon serving on {listen}");
            axum::serve(listener, mhpigeon::http::router(state))
                .with_graceful_shutdown(async {
                    let _ = tokio::signal::ctrl_c().await;
                })
                .await?;
        }
    }
    Ok(())
}
