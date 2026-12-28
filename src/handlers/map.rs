use axum::{
    extract::{Query, State},
    http::header,
    response::IntoResponse,
    Json,
};

use crate::{dto::map::MapPicksQuery, error::AppResult, services, AppState};

pub async fn get_map_picks(
    State(state): State<AppState>,
    Query(query): Query<MapPicksQuery>,
) -> AppResult<impl IntoResponse> {
    let picks = services::map::get_map_picks(&state.db, &state.map, query).await?;
    let max_age = services::map::REFRESH_EVERY.as_secs();
    let cache = [(header::CACHE_CONTROL, format!("public, max-age={max_age}"))];
    Ok((cache, Json(picks)))
}
