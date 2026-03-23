use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use validator::Validate;

use crate::{
    dto::bookmark::{
        BookmarkFolderResponse, BookmarkListResponse, BookmarkResponse, CreateBookmarkRequest,
        CreateFolderRequest, ListBookmarksQuery, UpdateFolderRequest,
    },
    error::{AppError, AppResult},
    middleware::auth::AuthUser,
    services,
    AppState,
};

pub async fn get_folders(
    State(state): State<AppState>,
    auth_user: AuthUser,
) -> AppResult<Json<Vec<BookmarkFolderResponse>>> {
    let folders = services::bookmark::get_folders(&state.db, auth_user.user_id).await?;
    Ok(Json(folders))
}

pub async fn create_folder(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Json(payload): Json<CreateFolderRequest>,
) -> AppResult<(StatusCode, Json<BookmarkFolderResponse>)> {
    payload
        .validate()
        .map_err(|e| AppError::Validation(e.to_string()))?;

    let folder =
        services::bookmark::create_folder(&state.db, auth_user.user_id, payload).await?;
    Ok((StatusCode::CREATED, Json(folder)))
}

pub async fn update_folder(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(folder_id): Path<i64>,
    Json(payload): Json<UpdateFolderRequest>,
) -> AppResult<Json<BookmarkFolderResponse>> {
    payload
        .validate()
        .map_err(|e| AppError::Validation(e.to_string()))?;

    let folder =
        services::bookmark::update_folder(&state.db, auth_user.user_id, folder_id, payload)
            .await?;
    Ok(Json(folder))
}

pub async fn delete_folder(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(folder_id): Path<i64>,
) -> AppResult<StatusCode> {
    services::bookmark::delete_folder(&state.db, auth_user.user_id, folder_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_bookmarks(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Query(params): Query<ListBookmarksQuery>,
) -> AppResult<Json<BookmarkListResponse>> {
    let result = services::bookmark::list_bookmarks(
        &state.db,
        auth_user.user_id,
        params.bookmark_type.as_deref(),
        params.folder_id,
        params.page.unwrap_or(0),
        params.page_size.unwrap_or(20),
    )
    .await?;
    Ok(Json(result))
}

pub async fn delete_bookmark(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Path(id): Path<i64>,
) -> AppResult<StatusCode> {
    services::bookmark::delete_bookmark(&state.db, auth_user.user_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn create_bookmark(
    State(state): State<AppState>,
    auth_user: AuthUser,
    Json(payload): Json<CreateBookmarkRequest>,
) -> AppResult<(StatusCode, Json<BookmarkResponse>)> {
    let bookmark =
        services::bookmark::create_bookmark(&state.db, auth_user.user_id, payload).await?;
    Ok((StatusCode::CREATED, Json(bookmark)))
}
