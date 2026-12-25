use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Deserialize)]
pub struct MapPlacesRequest {
    pub bounds: MapBounds,
    pub categories: Option<Vec<String>>,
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
pub struct PlacePinResponse {
    /// None when this entry represents a cluster of multiple places
    pub id: Option<i32>,
    pub name: Option<String>,
    pub category: Option<String>,
    pub lat: f64,
    pub lng: f64,
    /// Number of places in this cluster (1 = individual place)
    pub count: i32,
    pub is_bookmarked: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceMentionResponse {
    pub article_id: i64,
    pub article_title: String,
    pub article_link: String,
    pub summary: Option<String>,
    pub quality_score: Option<f32>,
    pub review_context: Option<String>,
    pub sequence: Option<i32>,
}

#[derive(Debug, Deserialize)]
pub struct PaginationQuery {
    pub page: Option<i64>,
    #[serde(rename = "pageSize")]
    pub page_size: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct SearchPlacesQuery {
    /// Part of a current or other name of the place
    pub name: String,
    /// A city as the articles spell it: keeps places that an article about it visits
    pub city: Option<String>,
}

#[derive(Debug, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PlaceSearchItem {
    pub id: i32,
    pub name: String,
    pub category: String,
    pub lat: f64,
    pub lng: f64,
    /// The other name that matched. None when the current name did
    pub matched_alias: Option<String>,
}
