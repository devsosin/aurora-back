use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use validator::Validate;

use crate::dto::article::ArticleListItem;

#[derive(Debug, Deserialize, Validate)]
pub struct CreateFolderRequest {
    #[validate(length(min = 1, max = 100, message = "폴더명은 1~100자여야 합니다."))]
    pub name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkFolderResponse {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBookmarkRequest {
    pub bookmark_type: String,
    pub target_id: i64,
    pub folder_id: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkResponse {
    pub id: i64,
    pub bookmark_type: String,
    pub article_id: Option<i64>,
    pub place_id: Option<i32>,
    pub folder_id: Option<i64>,
}

#[derive(Debug, Deserialize, Validate)]
pub struct UpdateFolderRequest {
    #[validate(length(min = 1, max = 100, message = "폴더명은 1~100자여야 합니다."))]
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListBookmarksQuery {
    #[serde(rename = "type")]
    pub bookmark_type: Option<String>,
    pub folder_id: Option<i64>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkedPlaceItem {
    pub id: i32,
    pub name: String,
    pub google_name: Option<String>,
    pub category: String,
    pub lat: f64,
    pub lng: f64,
    pub rating: Option<f32>,
    pub formatted_address: Option<String>,
}

/// Matches frontend `BookmarkItem`
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkItem {
    pub id: i64,
    pub bookmark_type: String,
    pub target_id: i64,
    pub folder_id: Option<i64>,
    pub saved_at: DateTime<Utc>,
    pub article: Option<ArticleListItem>,
    pub place: Option<BookmarkedPlaceItem>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkListResponse {
    pub bookmarks: Vec<BookmarkItem>,
    pub has_more: bool,
    pub total: i64,
}
