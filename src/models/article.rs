use chrono::{DateTime, Utc};
use sqlx::FromRow;

#[derive(Debug, FromRow)]
pub struct ArticleMetadata {
    pub id: i64,
    pub title: String,
    pub link: String,
    pub summary: Option<String>,
    pub continent: Option<String>,
    pub country: Option<Vec<String>>,
    pub city: Option<Vec<String>>,
    pub post_type: Option<String>,
    pub companion: Option<String>,
    pub duration: Option<String>,
    pub budget_level: Option<String>,
    pub best_season: Option<String>,
    pub quality: Option<f32>,
    pub keywords: Option<Vec<String>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, FromRow)]
pub struct Theme {
    pub id: i16,
    pub name: String,
}
