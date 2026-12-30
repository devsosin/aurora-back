use std::{net::SocketAddr, sync::Arc};

use anyhow::{bail, Context};
use backend::{
    config::{AppConfig, MailConfig},
    routes,
    services::{self, mail::Mailer, map::MapCache},
    AppState, DEFAULT_LOG_FILTER,
};
use dotenvy::dotenv;
use sqlx::postgres::PgPoolOptions;
use tokio::sync::Notify;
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

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => serve().await,
        ["send-test-mail", address] => send_test_mail(address).await,
        _ => bail!("usage: backend [send-test-mail <e-mail>]"),
    }
}

/// Run by the operator to see whether the mail settings work.
async fn send_test_mail(address: &str) -> anyhow::Result<()> {
    let config =
        MailConfig::from_env()?.context("SMTP_HOST, SMTP_USER and SMTP_PASSWORD are not set")?;
    Mailer::new(&config)?.send_test(address).await?;
    println!("sent");
    Ok(())
}

async fn serve() -> anyhow::Result<()> {
    let config = AppConfig::from_env()?;
    let db = PgPoolOptions::new()
        .max_connections(10)
        .connect(&config.database_url)
        .await?;

    // An older image must still start after a newer one has migrated the database.
    let mut migrator = sqlx::migrate!("./migrations");
    migrator.set_ignore_missing(true);
    migrator.run(&db).await?;

    let map = Arc::new(MapCache::default());
    tokio::spawn(services::map::keep_fresh(db.clone(), map.clone()));

    let mailer = read_mailer();
    let notices = Arc::new(Notify::new());
    tokio::spawn(services::consent::keep_up(
        db.clone(),
        mailer.clone(),
        notices.clone(),
    ));

    let state = AppState {
        db,
        config,
        map,
        limits: Arc::default(),
        mailer,
        notices,
    };
    let app = routes::create_router(state);

    let addr = SocketAddr::from(([0, 0, 0, 0], 3000));
    info!("listening on {}", addr);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

/// Without mail, or with wrong settings for it, the rest of the service still works.
fn read_mailer() -> Option<Arc<Mailer>> {
    match MailConfig::from_env().and_then(|config| config.as_ref().map(Mailer::new).transpose()) {
        Ok(Some(mailer)) => Some(Arc::new(mailer)),
        Ok(None) => {
            tracing::warn!("no mail settings: sign-up and new passwords are closed");
            None
        }
        Err(e) => {
            tracing::error!("wrong mail settings, sign-up and new passwords are closed: {e:#}");
            None
        }
    }
}
