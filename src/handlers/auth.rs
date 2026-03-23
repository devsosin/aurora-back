use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::Redirect,
    Json,
};
use serde::Deserialize;
use validator::Validate;

use crate::{
    dto::auth::{AuthResponse, LoginRequest, OAuthCallbackQuery, SignupRequest},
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

#[derive(Deserialize)]
pub struct OAuthUrlQuery {
    pub redirect_uri: String,
}

/// Redirects the browser to the provider's OAuth authorization page.
/// `redirect_uri` (frontend callback URL) is stored in the OAuth `state` param.
pub async fn oauth_url(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Query(params): Query<OAuthUrlQuery>,
) -> AppResult<Redirect> {
    let auth_url =
        services::oauth::get_auth_url(&provider, &params.redirect_uri, &state.config)?;
    Ok(Redirect::temporary(&auth_url))
}

/// Provider redirects here with ?code=&state=.
/// Exchanges the code for a JWT and redirects to the frontend with
/// ?access_token=JWT&user=URL_ENCODED_JSON.
pub async fn oauth_callback(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Query(params): Query<OAuthCallbackQuery>,
) -> Redirect {
    // `state` holds the frontend redirect URI set in oauth_url
    let frontend_uri = params
        .state
        .as_deref()
        .unwrap_or(&state.config.frontend_redirect_url);

    match services::oauth::handle_callback(&provider, &params.code, &state.config, &state.db).await
    {
        Ok(auth) => {
            let user_json = serde_json::to_string(&auth.user).unwrap_or_default();
            Redirect::temporary(&format!(
                "{}?access_token={}&user={}",
                frontend_uri,
                auth.access_token,
                urlencoding::encode(&user_json),
            ))
        }
        Err(e) => {
            tracing::error!("OAuth callback error: {:?}", e);
            Redirect::temporary(&format!(
                "{}?error={}",
                frontend_uri,
                urlencoding::encode(&e.to_string()),
            ))
        }
    }
}
