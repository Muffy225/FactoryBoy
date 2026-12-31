#![forbid(unsafe_code)]
//! FactoryBoy engine HTTP API (local synthetic-data prototype).
//!
//! T3 adds bearer-token authentication and per-factory role memberships:
//! mutating lifecycle requests derive the actor from the authenticated token.
//! Tokens are local prototype credentials, not a production identity provider.
//! Local only; do not expose publicly.

mod config;
mod dto;
mod http;

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use config::{Config, DeploymentEnv, DEFAULT_HTTP_ADDR};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("healthcheck") => return run_healthcheck(),
        Some("create-admin") => {
            if args.len() != 2 {
                eprintln!("usage: factoryboy-api create-admin <actor_id>");
                return ExitCode::from(2);
            }
            let actor_id = match dto::parse_actor_id(&args[1]) {
                Ok(actor_id) => actor_id,
                Err(err) => {
                    eprintln!("create-admin failed: {}", err.message);
                    return ExitCode::from(2);
                }
            };
            let runtime = match build_runtime() {
                Ok(runtime) => runtime,
                Err(code) => return code,
            };
            return match runtime.block_on(run_create_admin(&actor_id)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(message) => {
                    eprintln!("factoryboy-api failed: {message}");
                    ExitCode::FAILURE
                }
            };
        }
        _ => {}
    }
    if !args.is_empty() {
        eprintln!("usage: factoryboy-api [healthcheck | create-admin <actor_id>]");
        return ExitCode::from(2);
    }

    let runtime = match build_runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    match runtime.block_on(run_server()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("factoryboy-api failed: {message}");
            ExitCode::FAILURE
        }
    }
}

fn build_runtime() -> Result<tokio::runtime::Runtime, ExitCode> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| {
            eprintln!("factoryboy-api failed to start runtime: {err}");
            ExitCode::FAILURE
        })
}

/// Production first-admin provisioning: ensures `actor_id` exists as a
/// platform admin, revokes its previous tokens, issues a fresh token, and
/// prints `{"actor":...,"token":...}` once to stdout. Uses only PostgreSQL;
/// Redis and MongoDB are not required.
async fn run_create_admin(actor_id: &str) -> Result<(), String> {
    let config = Config::from_env()?;
    let pg = factoryboy_infra::connect_postgres(&config.database_url)
        .await
        .map_err(|err| format!("failed to connect to PostgreSQL: {err}"))?;
    factoryboy_infra::run_migrations(&pg).await?;
    let issued = factoryboy_infra::bootstrap_admin(&pg, actor_id, None)
        .await
        .map_err(|err| format!("failed to provision admin actor: {err}"))?;
    let body = serde_json::json!({ "actor": issued.actor, "token": issued.token });
    println!("{body}");
    Ok(())
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}

async fn run_server() -> Result<(), String> {
    let config = Config::from_env()?;
    init_tracing();

    match config.deployment_env {
        DeploymentEnv::Development => {
            tracing::warn!(
                "prototype mode: local bearer-token auth on synthetic data only, do not expose publicly"
            );
            if config.bootstrap_token.is_some() {
                tracing::warn!(
                    "FB_BOOTSTRAP_TOKEN is set: the bootstrap admin endpoint is enabled (local dev only)"
                );
            }
        }
        DeploymentEnv::Production => {
            tracing::warn!(
                "production mode: the bootstrap admin endpoint is disabled; TLS and access restriction are expected at the reverse proxy"
            );
        }
    }

    let pg = factoryboy_infra::connect_postgres(&config.database_url)
        .await
        .map_err(|err| format!("failed to connect to PostgreSQL: {err}"))?;
    factoryboy_infra::run_migrations(&pg).await?;

    let redis = factoryboy_infra::RedisStore::new(
        &config.redis_url,
        config.event_cache_ttl_seconds,
        config.rate_limit_per_minute,
    )
    .map_err(|_| "invalid REDIS_URL configuration".to_string())?;

    let mongo =
        factoryboy_infra::MongoStore::connect(&config.mongodb_uri, &config.mongodb_database)
            .await
            .map_err(|_| "invalid MONGODB_URI or MongoDB client options".to_string())?;

    let store = factoryboy_infra::EngineStore::new(pg.clone(), redis, mongo.clone());

    let worker = tokio::spawn(factoryboy_infra::run_projection_worker(
        pg.clone(),
        mongo.clone(),
        config.projection_poll_ms,
    ));
    let escalation_worker = tokio::spawn(factoryboy_infra::run_escalation_worker(
        pg.clone(),
        config.escalation_poll_ms,
    ));
    let summary_worker = tokio::spawn(factoryboy_infra::run_owner_summary_worker(
        pg.clone(),
        config.summary_poll_ms,
    ));

    let listener = tokio::net::TcpListener::bind(&config.http_addr)
        .await
        .map_err(|err| format!("failed to bind HTTP address: {err}"))?;
    tracing::info!(addr = %config.http_addr, "factoryboy-api listening");

    let app = http::build_router(http::AppState {
        store: Arc::new(store),
        bootstrap_token: config.bootstrap_token.clone(),
    });

    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await;
    worker.abort();
    escalation_worker.abort();
    summary_worker.abort();
    serve_result.map_err(|err| format!("HTTP server error: {err}"))
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

fn healthcheck_socket(addr: &str) -> Result<SocketAddr, String> {
    let socket: SocketAddr = addr
        .trim()
        .parse()
        .map_err(|_| "FB_HTTP_ADDR must be a socket address such as host:port".to_string())?;
    let ip = match socket.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        ip => ip,
    };
    Ok(SocketAddr::new(ip, socket.port()))
}

fn run_healthcheck() -> ExitCode {
    let addr = std::env::var("FB_HTTP_ADDR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_HTTP_ADDR.to_string());
    let target = match healthcheck_socket(&addr) {
        Ok(target) => target,
        Err(message) => {
            eprintln!("healthcheck failed: {message}");
            return ExitCode::FAILURE;
        }
    };

    let timeout = Duration::from_secs(2);
    let mut stream = match TcpStream::connect_timeout(&target, timeout) {
        Ok(stream) => stream,
        Err(_) => {
            eprintln!("healthcheck failed: could not connect to {target}");
            return ExitCode::FAILURE;
        }
    };
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let request = format!("GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        eprintln!("healthcheck failed: could not send request");
        return ExitCode::FAILURE;
    }

    let mut response = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                response.extend_from_slice(&buffer[..read]);
                if response.len() >= 8192 || response.windows(4).any(|window| window == b"\r\n\r\n")
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let head = String::from_utf8_lossy(&response);
    if head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200") {
        ExitCode::SUCCESS
    } else {
        eprintln!("healthcheck failed: unexpected response from /healthz");
        ExitCode::FAILURE
    }
}
