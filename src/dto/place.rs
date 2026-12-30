use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sqlx::{types::Json, FromRow};

use crate::dto::city::{CompanionStat, PlaceReason, PlaceSeason};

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
    /// Always false: there is no bookmark API
    pub is_bookmarked: bool,
    /// Never closed: such places are not on the map. None for a cluster of several places
    pub status: Option<PlaceStatus>,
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
pub struct PlaceQuery {
    /// parents | kids | couple | friends | solo: reasons of articles with this companion first
    pub companion: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceReasonsQuery {
    /// As in `PlaceQuery`
    pub companion: Option<String>,
    pub page: Option<i64>,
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
    /// Closed places come last
    pub status: Option<Json<PlaceStatus>>,
}

/// Why a place cannot be visited as usual today
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceStatus {
    pub kind: StatusKind,
    pub text: String,
    /// The last day of it. None when it is not known, or for good
    pub ends_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusKind {
    /// For good
    Closed,
    /// For a time
    Paused,
    /// Only a part can be visited
    Partial,
}

/// Something that is true about a place today, with the page that says so
#[derive(Debug, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct PlaceFact {
    /// closed | paused | partial | open | hours | fee | booking
    pub kind: String,
    pub text: String,
    pub starts_on: Option<NaiveDate>,
    pub ends_on: Option<NaiveDate>,
    pub source_url: String,
    /// The text of the link to `source_url`
    pub source_label: String,
    pub checked_on: NaiveDate,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceDetailResponse {
    /// The kept place, also when the ID of a merged one was asked for
    pub id: i32,
    pub name: String,
    /// Other names, former ones and those of merged places included
    pub aliases: Vec<String>,
    pub category: String,
    pub lat: f64,
    pub lng: f64,
    /// As in the city lists
    pub line: Option<String>,
    /// What stands in the way of a visit first. Empty for most places
    pub facts: Vec<PlaceFact>,
    pub themes: Vec<PlaceTheme>,
    /// People who wrote about the place, in any article
    pub author_count: i64,
    /// The numbers of the city lists. None for a place outside of a city, like a day trip
    pub in_city: Option<PlaceInCity>,
    /// In the order of the year. Empty for most places
    pub seasons: Vec<PlaceSeasonDetail>,
    /// The first page, in the order of the line that the city lists show
    pub reasons: Vec<PlaceReason>,
    /// On all pages
    pub reason_count: usize,
    /// The first page, the best first
    pub articles: Vec<PlaceArticle>,
    pub article_count: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceReasonsResponse {
    pub reasons: Vec<PlaceReason>,
    pub has_more: bool,
    /// Reasons on all pages
    pub total: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceArticlesResponse {
    pub articles: Vec<PlaceArticle>,
    pub has_more: bool,
    /// Articles on all pages
    pub total: usize,
}

#[derive(Debug, Serialize)]
pub struct PlaceTheme {
    pub name: String,
    /// 2 or more: the place is surely one of this theme
    pub score: i16,
}

#[derive(Debug, Serialize)]
pub struct PlaceSeasonDetail {
    #[serde(flatten)]
    pub season: PlaceSeason,
    /// What the posts say about the place at that time
    pub reasons: Vec<PlaceReason>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceInCity {
    pub city: String,
    /// Of articles about this city only
    pub author_count: i64,
    pub companions: Vec<CompanionStat>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceArticle {
    pub id: i64,
    pub title: String,
    pub source_url: String,
    pub thumbnail: Option<String>,
    pub companions: Vec<String>,
}
