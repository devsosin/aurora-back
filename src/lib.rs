pub mod config;
pub mod dto;
pub mod error;
pub mod handlers;
pub mod middleware;
pub mod models;
pub mod routes;
pub mod services;

use std::sync::Arc;

use sqlx::PgPool;
use tokio::sync::Notify;

use config::AppConfig;
use services::{limit::LoginLimits, mail::Mailer, map::MapCache};

/// What is logged when `RUST_LOG` is not set.
pub const DEFAULT_LOG_FILTER: &str = "backend=debug,tower_http=debug";

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: AppConfig,
    pub map: Arc<MapCache>,
    pub limits: Arc<LoginLimits>,
    /// `None` closes sign-up and new passwords.
    pub mailer: Option<Arc<Mailer>>,
    /// Wakes the task that sends the results of consents.
    pub notices: Arc<Notify>,
}
