use std::{net::SocketAddr, sync::Arc};

use anyhow::bail;
use backend::{
    config::AppConfig,
    routes,
    services::{self, map::MapCache},
    AppState, DEFAULT_LOG_FILTER,
};
use dotenvy::dotenv;
use sqlx::{postgres::PgPoolOptions, PgPool};
use tracing::info;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenv().ok();

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| DEFAULT_LOG_FILTER.into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let config = AppConfig::from_env()?;

    let db = PgPoolOptions::new()
        .max_connections(10)
        .connect(&config.database_url)
        .await?;

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => serve(db, config).await,
        ["reset-password", email] => reset_password(&db, email).await,
        _ => bail!("usage: backend [reset-password <e-mail>]"),
    }
}

/// Run by the operator on the server for someone who has forgotten the password.
async fn reset_password(db: &PgPool, email: &str) -> anyhow::Result<()> {
    let Some(password) = services::auth::reset_password(db, email).await? else {
        bail!("no account with a password has this address");
    };
    println!("{password}");
    Ok(())
}

async fn serve(db: PgPool, config: AppConfig) -> anyhow::Result<()> {
    // An older image must still start after a newer one has migrated the database.
    let mut migrator = sqlx::migrate!("./migrations");
    migrator.set_ignore_missing(true);
    migrator.run(&db).await?;

    let map = Arc::new(MapCache::default());
    tokio::spawn(services::map::keep_fresh(db.clone(), map.clone()));

    let state = AppState {
        db,
        config,
        map,
        limits: Arc::default(),
    };
    let app = routes::create_router(state);

    let addr = SocketAddr::from(([0, 0, 0, 0], 3000));
    info!("listening on {}", addr);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}
