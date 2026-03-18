use axum::{extract::State, http::StatusCode, Json};
use validator::Validate;

use crate::{
    dto::auth::{AuthResponse, LoginRequest, SignupRequest},
    error::{AppError, AppResult},
    services,
    AppState,
};

pub async fn signup(
    State(state): State<AppState>,
    Json(payload): Json<SignupRequest>,
) -> AppResult<(StatusCode, Json<AuthResponse>)> {
    payload
        .validate()
        .map_err(|e| AppError::Validation(e.to_string()))?;

    if payload.password != payload.password_confirm {
        return Err(AppError::Validation(
            "비밀번호가 일치하지 않습니다.".to_string(),
        ));
    }

    let response = services::auth::signup(&state.db, &state.config, payload).await?;
    Ok((StatusCode::CREATED, Json(response)))
}

pub async fn login(
    State(state): State<AppState>,
    Json(payload): Json<LoginRequest>,
) -> AppResult<Json<AuthResponse>> {
    payload
        .validate()
        .map_err(|e| AppError::Validation(e.to_string()))?;

    let response = services::auth::login(&state.db, &state.config, payload).await?;
    Ok(Json(response))
}
