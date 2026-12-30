use serde::{Deserialize, Serialize};

// ── Request DTOs ──────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchArticlesRequest {
    pub filters: Option<ArticleFilters>,
    pub bounds: Option<MapBounds>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleFilters {
    pub continent: Option<String>,
    pub country: Option<String>,
    pub city: Option<String>,
    pub themes: Option<Vec<String>>,
    pub post_type: Option<String>,
    pub companion: Option<String>,
    pub duration: Option<String>,
    pub budget: Option<String>,
    pub best_season: Option<String>,
    /// Full-text search keyword
    pub keyword: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct MapBounds {
    pub north: f64,
    pub south: f64,
    pub east: f64,
    pub west: f64,
}

// ── Response DTOs ─────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceInTimeline {
    pub id: i32,
    pub name: String,
    pub lat: f64,
    pub lng: f64,
    pub category: String,
    pub formatted_address: Option<String>,
    pub rating: Option<f32>,
    pub google_name: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceTimelineItem {
    pub order: i32,
    pub place: PlaceInTimeline,
    pub review_context: Option<String>,
}

/// Slim item returned in search/list results
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleListItem {
    pub id: i64,
    pub thumbnail: Option<String>,
    pub title: String,
    pub summary: String,
    pub quality: f32,
    pub keywords: Vec<String>,
    /// Always false: there is no bookmark API
    pub is_bookmarked: bool,
}

/// Matches frontend `Article` type (used in detail response)
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleSummaryResponse {
    pub id: i64,
    pub title: String,
    pub original_url: String,
    pub quality: f32,
    pub place_timeline: Vec<PlaceTimelineItem>,
    pub keywords: Vec<String>,
    pub summary: String,
    pub themes: Vec<String>,
    pub continent: Option<String>,
    pub country: Option<String>,
    pub city: Option<String>,
    pub post_type: Option<String>,
    pub duration: Option<String>,
    pub budget: Option<String>,
    pub best_seasons: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchArticlesResponse {
    pub articles: Vec<ArticleListItem>,
    pub has_more: bool,
    pub total: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleDetailResponse {
    pub id: i64,
    pub title: String,
    pub original_url: String,
    pub summary: Option<String>,
    pub continent: Option<String>,
    pub country: Option<Vec<String>>,
    pub city: Option<Vec<String>>,
    pub post_type: Option<String>,
    pub companion: Option<String>,
    pub duration: Option<String>,
    pub budget: Option<String>,
    pub best_season: Option<String>,
    pub quality: Option<f32>,
    pub keywords: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleRouteResponse {
    pub article_id: i64,
    pub route: Vec<RoutePoint>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutePoint {
    pub sequence: i32,
    pub place_id: i32,
    pub lat: f64,
    pub lng: f64,
    pub name: String,
}
