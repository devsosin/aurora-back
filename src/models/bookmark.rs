use chrono::{DateTime, Utc};
use sqlx::FromRow;

#[derive(Debug, FromRow)]
pub struct BookmarkFolder {
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, FromRow)]
pub struct Bookmark {
    pub id: i64,
    pub user_id: i64,
    pub folder_id: Option<i64>,
    pub bookmark_type: String,
    pub article_id: Option<i64>,
    pub place_id: Option<i32>,
    pub created_at: DateTime<Utc>,
}
