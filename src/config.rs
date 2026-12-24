use anyhow::{Context, Result};

/// Callback address of the live frontend; always allowed.
const PRODUCTION_REDIRECT_URL: &str = "https://aurora.sosin.biz/auth/callback";

#[derive(Clone)]
pub struct AppConfig {
    pub database_url: String,
    pub jwt_secret: String,
    pub jwt_expiry_hours: i64,
    /// Base URL of this server, used to construct OAuth callback URIs
    /// e.g. "https://api.aurora.com"
    pub oauth_redirect_base: String,
    /// Frontend URL to redirect to after OAuth with ?token= or ?error=
    pub frontend_redirect_url: String,
    /// Frontend addresses allowed in addition to the default and the production one
    pub allowed_redirect_urls: Vec<String>,
    // OAuth credentials — optional; server starts without them
    pub google_client_id: Option<String>,
    pub google_client_secret: Option<String>,
    pub kakao_client_id: Option<String>,
    pub kakao_client_secret: Option<String>,
    pub naver_client_id: Option<String>,
    pub naver_client_secret: Option<String>,
}

impl AppConfig {
    /// Returns the allowlist entry that is exactly equal to `candidate`.
    pub fn allowed_redirect(&self, candidate: &str) -> Option<&str> {
        [self.frontend_redirect_url.as_str(), PRODUCTION_REDIRECT_URL]
            .into_iter()
            .chain(self.allowed_redirect_urls.iter().map(String::as_str))
            .find(|allowed| !allowed.is_empty() && *allowed == candidate)
    }

    pub fn from_env() -> Result<Self> {
        Ok(AppConfig {
            database_url: std::env::var("DATABASE_URL").context("DATABASE_URL must be set")?,
            jwt_secret: std::env::var("JWT_SECRET").context("JWT_SECRET must be set")?,
            jwt_expiry_hours: std::env::var("JWT_EXPIRY_HOURS")
                .unwrap_or_else(|_| "24".to_string())
                .parse()
                .context("JWT_EXPIRY_HOURS must be a valid integer")?,
            oauth_redirect_base: std::env::var("OAUTH_REDIRECT_BASE")
                .unwrap_or_else(|_| "http://localhost:3001".to_string()),
            frontend_redirect_url: std::env::var("FRONTEND_REDIRECT_URL")
                .unwrap_or_else(|_| PRODUCTION_REDIRECT_URL.to_string()),
            allowed_redirect_urls: parse_url_list(
                &std::env::var("ALLOWED_REDIRECT_URLS").unwrap_or_default(),
            ),
            google_client_id: std::env::var("GOOGLE_CLIENT_ID").ok(),
            google_client_secret: std::env::var("GOOGLE_CLIENT_SECRET").ok(),
            kakao_client_id: std::env::var("KAKAO_CLIENT_ID").ok(),
            kakao_client_secret: std::env::var("KAKAO_CLIENT_SECRET").ok(),
            naver_client_id: std::env::var("NAVER_CLIENT_ID").ok(),
            naver_client_secret: std::env::var("NAVER_CLIENT_SECRET").ok(),
        })
    }
}

fn parse_url_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_comma_separated_urls() {
        assert_eq!(
            parse_url_list(" http://a/x, ,http://b/y,"),
            ["http://a/x", "http://b/y"]
        );
        assert!(parse_url_list("").is_empty());
    }
}
