use axum::{
    extract::{Path, State},
    Json,
};

use crate::{
    dto::article::{
        ArticleDetailResponse, ArticleRouteResponse, SearchArticlesRequest,
        SearchArticlesResponse,
    },
    error::AppResult,
    services,
    AppState,
};

pub async fn search_articles(
    State(state): State<AppState>,
    Json(payload): Json<SearchArticlesRequest>,
) -> AppResult<Json<SearchArticlesResponse>> {
    let articles = services::article::search_articles(&state.db, payload).await?;
    Ok(Json(articles))
}

pub async fn get_article(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<ArticleDetailResponse>> {
    let article = services::article::get_article(&state.db, id).await?;
    Ok(Json(article))
}

pub async fn get_article_route(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<ArticleRouteResponse>> {
    let route = services::article::get_article_route(&state.db, id).await?;
    Ok(Json(route))
}
