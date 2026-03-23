use anyhow::{Context, Result};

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
    // OAuth credentials — optional; server starts without them
    pub google_client_id: Option<String>,
    pub google_client_secret: Option<String>,
    pub kakao_client_id: Option<String>,
    pub kakao_client_secret: Option<String>,
    pub naver_client_id: Option<String>,
    pub naver_client_secret: Option<String>,
}

impl AppConfig {
    pub fn from_env() -> Result<Self> {
        Ok(AppConfig {
            database_url: std::env::var("DATABASE_URL")
                .context("DATABASE_URL must be set")?,
            jwt_secret: std::env::var("JWT_SECRET")
                .context("JWT_SECRET must be set")?,
            jwt_expiry_hours: std::env::var("JWT_EXPIRY_HOURS")
                .unwrap_or_else(|_| "24".to_string())
                .parse()
                .context("JWT_EXPIRY_HOURS must be a valid integer")?,
            oauth_redirect_base: std::env::var("OAUTH_REDIRECT_BASE")
                .unwrap_or_else(|_| "http://localhost:3001".to_string()),
            frontend_redirect_url: std::env::var("FRONTEND_REDIRECT_URL")
                .unwrap_or_else(|_| "http://localhost:3000/oauth/callback".to_string()),
            google_client_id: std::env::var("GOOGLE_CLIENT_ID").ok(),
            google_client_secret: std::env::var("GOOGLE_CLIENT_SECRET").ok(),
            kakao_client_id: std::env::var("KAKAO_CLIENT_ID").ok(),
            kakao_client_secret: std::env::var("KAKAO_CLIENT_SECRET").ok(),
            naver_client_id: std::env::var("NAVER_CLIENT_ID").ok(),
            naver_client_secret: std::env::var("NAVER_CLIENT_SECRET").ok(),
        })
    }
}
