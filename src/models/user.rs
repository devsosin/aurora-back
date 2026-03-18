use chrono::{DateTime, Utc};
use sqlx::FromRow;

#[derive(Debug, FromRow)]
pub struct User {
    pub id: i64,
    pub email: String,
    pub oauth_provider: String,
    pub oauth_id: String,
    pub nickname: String,
    pub profile_image_url: Option<String>,
    pub password_hash: Option<String>,
    pub created_at: DateTime<Utc>,
}
