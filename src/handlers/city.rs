use axum::{
    extract::{Path, Query, State},
    Json,
};

use crate::{
    dto::city::{
        CityOverviewItem, CityPicksQuery, CityPicksResponse, CityRoutesQuery, CityRoutesResponse,
    },
    error::AppResult,
    services, AppState,
};

pub async fn list_cities(State(state): State<AppState>) -> AppResult<Json<Vec<CityOverviewItem>>> {
    let cities = services::city::list_cities(&state.db, &state.map).await?;
    Ok(Json(cities))
}

pub async fn get_city_picks(
    State(state): State<AppState>,
    Path(city): Path<String>,
    Query(query): Query<CityPicksQuery>,
) -> AppResult<Json<CityPicksResponse>> {
    let picks = services::city::get_city_picks(&state.db, &state.map, &city, query).await?;
    Ok(Json(picks))
}

pub async fn get_city_routes(
    State(state): State<AppState>,
    Path(city): Path<String>,
    Query(query): Query<CityRoutesQuery>,
) -> AppResult<Json<CityRoutesResponse>> {
    let routes = services::city::get_city_routes(&state.db, &city, query).await?;
    Ok(Json(routes))
}
