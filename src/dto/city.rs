use serde::{Deserialize, Serialize};

use crate::dto::place::PlaceStatus;

// ── Request DTOs ──────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CityPicksQuery {
    /// top (default) | first | parents | kids | couple | friends | solo | repeat
    pub view: Option<String>,
    /// Comma-separated theme names: places of any of them. Those of the most themes come first,
    /// then those of which the most people mention the themes
    pub themes: Option<String>,
    /// 0 (default) = the chosen list, 1 and up = the other places of the city
    pub page: Option<i64>,
    /// Size of the pages after the chosen list
    pub page_size: Option<i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CityRoutesQuery {
    /// parents | kids | couple | friends | solo
    pub companion: Option<String>,
    /// Comma-separated theme names: articles that have all of them
    pub themes: Option<String>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
}

// ── Response DTOs ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CityOverviewItem {
    pub city: String,
    pub country: Option<String>,
    /// The middle of the places its articles visit
    pub lat: f64,
    pub lng: f64,
    pub article_count: i64,
    pub author_count: i64,
    pub place_count: usize,
    pub views: Vec<ViewStatus>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewStatus {
    pub view: &'static str,
    pub open: bool,
    /// None when the view is open
    pub closed_reason: Option<ClosedReason>,
    /// Authors whose articles the view is made from
    pub author_count: i64,
    /// Length of the chosen list, also when the view is closed. An open view can have fewer than
    /// it needs to open: that counts facilities such as supermarkets and places that closed for
    /// good, the list leaves them out
    pub place_count: usize,
    /// Only there when true, in an open `top`: the city is known for a few places, and some of the
    /// chosen list can have less than the usual number of authors
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub few_places: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedReason {
    /// NO_DATA | NOT_ENOUGH_AUTHORS | NOT_ENOUGH_PLACES
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CityPicksResponse {
    pub city: String,
    pub view: ViewStatus,
    /// Every theme that can be asked for, whatever `themes` asks. Empty = not known: the view is
    /// closed, or no run of aurora-collector is active
    pub themes: Vec<ThemeCount>,
    pub places: Vec<CityPlaceItem>,
    /// Places of the city by the time of the year they are best at, those outside of the chosen
    /// list too, the same on every page. With `themes`, only places that surely have one of them.
    /// Only in `top`, and only when the city has two or more such places, whatever `themes` asks
    pub seasonal: Vec<SeasonalPlaces>,
    pub has_more: bool,
    /// Places on all pages
    pub total: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeCount {
    pub name: &'static str,
    /// Length of the chosen list of this view with only this theme
    pub place_count: usize,
}

#[derive(Debug, Serialize)]
pub struct SeasonalPlaces {
    /// 봄 | 여름 | 가을 | 겨울
    pub when: &'static str,
    pub what: String,
    /// The most people who say so first, then the most authors of the place
    pub places: Vec<CityPlaceItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CityPlaceItem {
    pub id: i32,
    pub name: String,
    pub category: String,
    pub lat: f64,
    pub lng: f64,
    pub author_count: i64,
    /// A line written for the place, from no single post. Most places have none
    pub line: Option<String>,
    /// Never closed: such places are in no list. None for most places
    pub status: Option<PlaceStatus>,
    /// Always there in the chosen list
    pub reason: Option<PlaceReason>,
    pub companions: Vec<CompanionStat>,
    /// In the order of the year. Empty for most places
    pub seasons: Vec<PlaceSeason>,
    /// Only there for a sight outside of the city that its travellers go to for a day
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day_trip: Option<DayTrip>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayTrip {
    /// From the middle of the city, in a straight line
    pub distance_km: i64,
    /// How people get there, the most usual way first: at most two of "tour", "car", "train" and
    /// "bus". Not there when unknown
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<&'static [&'static str]>,
}

/// A time of the year at which a place is best
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceSeason {
    /// 봄 | 여름 | 가을 | 겨울
    pub when: &'static str,
    pub what: String,
    /// One sentence to show
    pub line: String,
    /// People who say so
    pub author_count: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceReason {
    pub text: String,
    pub article_id: i64,
    pub source_url: String,
    /// Who the author went with, if the article says so
    pub companions: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionStat {
    pub companion: &'static str,
    pub author_count: i64,
    /// How much more often these authors name the place than all who say who they went with.
    /// None when too few of them do to tell it from chance
    pub lift: Option<f64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CityRoutesResponse {
    pub city: String,
    pub routes: Vec<CityRouteItem>,
    pub has_more: bool,
    pub total: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CityRouteItem {
    pub article_id: i64,
    pub title: String,
    pub source_url: String,
    pub thumbnail: Option<String>,
    pub companions: Vec<String>,
    pub duration: Option<String>,
    pub themes: Vec<String>,
    /// In the order of the article
    pub stops: Vec<RouteStop>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteStop {
    pub sequence: i32,
    /// None when the article's place is not known: only its text is left
    pub place: Option<StopPlace>,
    pub review_context: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StopPlace {
    pub id: i32,
    pub name: String,
    pub category: String,
    pub lat: f64,
    pub lng: f64,
}
