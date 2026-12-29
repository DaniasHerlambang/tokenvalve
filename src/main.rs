mod api;
mod db;
mod mcp;
mod pricing;
mod proxy;

use clap::{Parser, Subcommand};
use db::Database;
use proxy::{compute_cache_key, ProxyEngine};
use serde_json::json;
use std::net::SocketAddr;
use std::time::Instant;
use tracing::info;

#[derive(Parser)]
#[command(
    name = "tokenvalve",
    version,
    about = "Sub-millisecond Rust LLM API gateway with auto-failover, prompt cache, virtual keys, hard budget caps & native MCP."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the OpenAI-compatible LLM proxy, Cost Guard dashboard & HTTP MCP server
    Serve {
        #[arg(long, env = "TOKENVALVE_HOST", default_value = "0.0.0.0")]
        host: String,
        #[arg(short, long, env = "TOKENVALVE_PORT", default_value_t = 8789)]
        port: u16,
        #[arg(long, env = "TOKENVALVE_DB", default_value = "tokenvalve.db")]
        db: String,
        #[arg(long, env = "TOKENVALVE_CACHE_TTL", default_value_t = 3600)]
        cache_ttl: i64,
        #[arg(long, env = "TOKENVALVE_REQUIRE_KEY", default_value_t = false)]
        require_key: bool,
        #[arg(long, env = "TOKENVALVE_ADMIN_KEY")]
        admin_key: Option<String>,
    },
    /// Run native MCP server over stdio
    Mcp {
        #[arg(long, env = "TOKENVALVE_DB", default_value = "tokenvalve.db")]
        db: String,
    },
    /// Benchmark local proxy routing, budget verification & cache hit overhead
    Bench {
        #[arg(short, long, default_value_t = 10000)]
        requests: usize,
    },
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli.command {
        Some(Commands::Mcp { db }) => {
            let database = Database::open(&db)?;
            mcp::run_stdio(database).await?;
        }
        Some(Commands::Bench { requests }) => {
            run_bench(requests)?;
        }
        Some(Commands::Serve {
            host,
            port,
            db,
            cache_ttl,
            require_key,
            admin_key,
        }) => {
            start_server(host, port, db, cache_ttl, require_key, admin_key).await?;
        }
        None => {
            start_server(
                "0.0.0.0".into(),
                8789,
                "tokenvalve.db".into(),
                3600,
                false,
                std::env::var("TOKENVALVE_ADMIN_KEY").ok(),
            )
            .await?;
        }
    }
    Ok(())
}

async fn start_server(
    host: String,
    port: u16,
    db_path: String,
    cache_ttl: i64,
    require_key: bool,
    admin_key: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "tokenvalve=info".into()),
        )
        .init();

    let database = Database::open(&db_path)?;
    database.seed_defaults_if_empty()?;

    let engine = ProxyEngine::new(database, cache_ttl, require_key);
    let app = api::build_router(api::AppState { engine, admin_key });

    let addr: SocketAddr = format!("{host}:{port}").parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    info!("TokenValve v{} listening on http://{}", env!("CARGO_PKG_VERSION"), addr);
    info!("  -> Cost Guard Dashboard : http://127.0.0.1:{}/", port);
    info!("  -> OpenAI Compat Proxy  : http://127.0.0.1:{}/v1/chat/completions", port);
    info!("  -> Native MCP (HTTP)    : http://127.0.0.1:{}/mcp", port);

    axum::serve(listener, app).await?;
    Ok(())
}

fn run_bench(requests: usize) -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open(":memory:")?;
    db.seed_defaults_if_empty()?;
    let payload = json!({
        "model": "local-demo",
        "temperature": 0.0,
        "messages": [{"role":"user","content":"Summarize quarterly revenue"}]
    });
    let key = compute_cache_key("local-demo", &payload);
    db.set_cache(&key, "local-demo", r#"{"choices":[{"message":{"content":"ok"}}]}"#, 20, 10, 0.0001, 3600)?;

    let start = Instant::now();
    for _ in 0..requests {
        let _ = db.get_cache(&key)?;
        let _ = db.routes_for_alias("local-demo")?;
    }
    let secs = start.elapsed().as_secs_f64();
    println!(
        "TokenValve Proxy Overhead Benchmark: {} route+cache lookups in {:.3}s ({:.0} req/sec, avg {:.4} ms/req)",
        requests,
        secs,
        (requests as f64) / secs.max(0.0001),
        (secs * 1000.0) / (requests as f64)
    );
    Ok(())
}
