use serde::{Deserialize, Serialize};

use crate::dto::city::CityPlaceItem;

// ── Request DTOs ──────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapPicksQuery {
    pub north: f64,
    pub south: f64,
    /// Less than `west`, or more than 180, in a view across the date line
    pub east: f64,
    pub west: f64,
    /// As in `CityPicksQuery`
    pub view: Option<String>,
    /// Comma-separated theme names: places that surely have one of them
    pub themes: Option<String>,
    /// 봄 | 여름 | 가을 | 겨울: places that are best at that time
    pub season: Option<String>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
}

// ── Response DTOs ─────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MapPicksResponse {
    /// The asked bounds, rounded outwards: these are the ones the answer is about
    pub bounds: PicksBounds,
    pub center: MapCenter,
    pub places: Vec<MapPlaceItem>,
    pub has_more: bool,
    /// Places on all pages
    pub total: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PicksBounds {
    pub north: f64,
    pub south: f64,
    /// More than 180 in a view across the date line
    pub east: f64,
    /// From -180 up to, but not including, 180
    pub west: f64,
}

/// What to call the middle of the map
#[derive(Debug, Serialize)]
pub struct MapCenter {
    /// None when we have no name, or when the view is too large for one
    pub name: Option<String>,
    /// The same name when it is one of the listed cities
    pub city: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MapPlaceItem {
    /// `author_count` is that of the list of its city. Outside of the cities, and in one that only
    /// few articles are about: everyone who wrote about it. A reason is always there
    #[serde(flatten)]
    pub place: CityPlaceItem,
    /// The listed city whose articles name it most
    pub city: Option<String>,
    /// For a place without a city: the name of the area, if we have one
    pub region: Option<String>,
    /// Themes that it surely has, the surest first
    pub themes: Vec<String>,
}
