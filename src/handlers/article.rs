use axum::{
    extract::{Path, State},
    Json,
};

use crate::{
    dto::article::{
        ArticleRouteResponse, ArticleSummaryResponse, SearchArticlesRequest,
        SearchArticlesResponse,
    },
    error::AppResult,
    middleware::auth::OptionalAuthUser,
    services,
    AppState,
};

pub async fn search_articles(
    State(state): State<AppState>,
    OptionalAuthUser(auth): OptionalAuthUser,
    Json(payload): Json<SearchArticlesRequest>,
) -> AppResult<Json<SearchArticlesResponse>> {
    let user_id = auth.map(|u| u.user_id);
    let articles = services::article::search_articles(&state.db, payload, user_id).await?;
    Ok(Json(articles))
}

pub async fn get_article(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> AppResult<Json<ArticleSummaryResponse>> {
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
