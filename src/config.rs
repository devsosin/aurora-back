use anyhow::{Context, Result};

#[derive(Clone)]
pub struct AppConfig {
    pub database_url: String,
}

impl AppConfig {
    pub fn from_env() -> Result<Self> {
        Ok(AppConfig {
            database_url: std::env::var("DATABASE_URL").context("DATABASE_URL must be set")?,
        })
    }
}
