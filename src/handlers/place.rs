use axum::{
    extract::{Path, Query, State},
    Json,
};

use crate::{
    dto::place::{
        MapPlacesRequest, PaginationQuery, PlaceArticlesResponse, PlaceDetailResponse,
        PlaceMentionResponse, PlacePinResponse, PlaceQuery, PlaceReasonsQuery,
        PlaceReasonsResponse, PlaceSearchItem, SearchPlacesQuery,
    },
    error::AppResult,
    middleware::auth::OptionalAuthUser,
    services, AppState,
};

pub async fn get_map_places(
    State(state): State<AppState>,
    OptionalAuthUser(auth): OptionalAuthUser,
    Json(payload): Json<MapPlacesRequest>,
) -> AppResult<Json<Vec<PlacePinResponse>>> {
    let user_id = auth.map(|u| u.user_id);
    let places = services::place::get_map_places(&state.db, payload, user_id).await?;
    Ok(Json(places))
}

pub async fn get_place(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    Query(query): Query<PlaceQuery>,
) -> AppResult<Json<PlaceDetailResponse>> {
    let companion = query.companion.as_deref();
    let place = services::place::get_place(&state.db, &state.map, id, companion).await?;
    Ok(Json(place))
}

pub async fn get_place_reasons(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    Query(query): Query<PlaceReasonsQuery>,
) -> AppResult<Json<PlaceReasonsResponse>> {
    let reasons = services::place::get_place_reasons(
        &state.db,
        id,
        query.companion.as_deref(),
        query.page.unwrap_or(0),
        query
            .page_size
            .unwrap_or(services::place::DEFAULT_TEXT_PAGE),
    )
    .await?;
    Ok(Json(reasons))
}

pub async fn get_place_articles(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    Query(pagination): Query<PaginationQuery>,
) -> AppResult<Json<PlaceArticlesResponse>> {
    let page = pagination.page.unwrap_or(0);
    let page_size = pagination
        .page_size
        .unwrap_or(services::place::DEFAULT_TEXT_PAGE);

    let articles = services::place::get_place_articles(&state.db, id, page, page_size).await?;
    Ok(Json(articles))
}

pub async fn get_place_mentions(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    Query(pagination): Query<PaginationQuery>,
) -> AppResult<Json<Vec<PlaceMentionResponse>>> {
    let page = pagination.page.unwrap_or(0);
    let page_size = pagination.page_size.unwrap_or(10);

    let mentions = services::place::get_place_mentions(&state.db, id, page, page_size).await?;
    Ok(Json(mentions))
}

pub async fn search_places(
    State(state): State<AppState>,
    Query(query): Query<SearchPlacesQuery>,
) -> AppResult<Json<Vec<PlaceSearchItem>>> {
    let places =
        services::place::search_places(&state.db, &query.name, query.city.as_deref()).await?;
    Ok(Json(places))
}
