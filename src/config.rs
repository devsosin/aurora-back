use anyhow::{Context, Result};

/// Where the live frontend runs; always allowed.
const PRODUCTION_ORIGIN: &str = "https://aurora.sosin.biz";

#[derive(Clone)]
pub struct AppConfig {
    pub database_url: String,
    /// Origins, in addition to the production one, whose pages may change accounts and trips
    pub allowed_origins: Vec<String>,
}

impl AppConfig {
    pub fn from_env() -> Result<Self> {
        Ok(AppConfig {
            database_url: std::env::var("DATABASE_URL").context("DATABASE_URL must be set")?,
            allowed_origins: parse_list(&std::env::var("ALLOWED_ORIGINS").unwrap_or_default()),
        })
    }

    pub fn allows_origin(&self, origin: &str) -> bool {
        origin == PRODUCTION_ORIGIN || self.allowed_origins.iter().any(|allowed| allowed == origin)
    }
}

fn parse_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_the_production_origin_and_listed_ones_only() {
        let config = AppConfig {
            database_url: String::new(),
            allowed_origins: parse_list(" http://localhost:5173, ,"),
        };
        for allowed in [PRODUCTION_ORIGIN, "http://localhost:5173"] {
            assert!(config.allows_origin(allowed), "{allowed}");
        }
        for other in [
            "",
            "null",
            "http://aurora.sosin.biz",
            "https://other.sosin.biz",
            "https://aurora.sosin.biz.example.com",
            "https://aurora.sosin.biz:8443",
            "http://localhost:5174",
        ] {
            assert!(!config.allows_origin(other), "{other}");
        }
    }
}
