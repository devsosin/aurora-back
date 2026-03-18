use serde::{Deserialize, Serialize};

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

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleSummaryResponse {
    pub id: i64,
    pub title: String,
    pub link: String,
    pub summary: Option<String>,
    pub continent: Option<String>,
    pub country: Option<String>,
    pub city: Option<String>,
    pub quality: Option<f32>,
    pub keywords: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchArticlesResponse {
    pub articles: Vec<ArticleSummaryResponse>,
    pub has_more: bool,
    pub total: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArticleDetailResponse {
    pub id: i64,
    pub title: String,
    pub link: String,
    pub summary: Option<String>,
    pub continent: Option<String>,
    pub country: Option<String>,
    pub city: Option<String>,
    pub post_type: Option<String>,
    pub companion: Option<String>,
    pub duration: Option<String>,
    pub budget_level: Option<String>,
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
