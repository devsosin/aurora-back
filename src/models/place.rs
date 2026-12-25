use sqlx::FromRow;

#[derive(Debug, FromRow)]
pub struct Place {
    pub id: i32,
    /// None when no Google place is known
    pub google_place_id: Option<String>,
    pub name: String,
    pub category: String,
    pub rating: Option<f32>,
    pub formatted_address: Option<String>,
}

/// Place with extracted lat/lng from PostGIS geometry
#[derive(Debug, FromRow)]
pub struct PlaceWithCoords {
    pub id: i32,
    pub name: String,
    pub google_name: Option<String>,
    pub category: String,
    pub lat: f64,
    pub lng: f64,
    pub rating: Option<f32>,
    pub formatted_address: Option<String>,
}

#[derive(Debug, FromRow)]
pub struct MentionedPlace {
    pub id: i64,
    pub article_id: i64,
    /// None when a wrong link was removed
    pub place_id: Option<i32>,
    pub sequence: Option<i32>,
    pub review_context: Option<String>,
}
