use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{AppendHeaders, IntoResponse, Redirect},
    Json,
};
use serde::Deserialize;
use validator::Validate;

use crate::{
    config::AppConfig,
    dto::auth::{AuthResponse, LoginRequest, OAuthCallbackQuery, SignupRequest},
    error::{AppError, AppResult},
    services, AppState,
};

const STATE_COOKIE_MAX_AGE_SECS: u32 = 600;

#[derive(Deserialize)]
pub struct OAuthUrlQuery {
    pub redirect_uri: String,
}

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

/// Redirects the browser to the provider's OAuth authorization page.
/// `state` carries a random value, also set as a cookie, and the frontend callback URL.
pub async fn oauth_url(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Query(params): Query<OAuthUrlQuery>,
) -> AppResult<impl IntoResponse> {
    let redirect_uri = state
        .config
        .allowed_redirect(&params.redirect_uri)
        .ok_or_else(|| AppError::BadRequest("허용되지 않은 redirect_uri 입니다.".to_string()))?;

    let nonce = format!("{:032x}", rand::random::<u128>());
    let auth_url = services::oauth::get_auth_url(
        &provider,
        &format!("{nonce}.{redirect_uri}"),
        &state.config,
    )?;
    let cookie = state_cookie(&state.config, &nonce, STATE_COOKIE_MAX_AGE_SECS);

    Ok((
        AppendHeaders([(header::SET_COOKIE, cookie)]),
        Redirect::temporary(&auth_url),
    ))
}

/// Provider redirects here with ?code=&state=.
/// Exchanges the code for a JWT and redirects to the frontend with
/// ?access_token=JWT&user=URL_ENCODED_JSON.
pub async fn oauth_callback(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Query(params): Query<OAuthCallbackQuery>,
    headers: HeaderMap,
) -> impl IntoResponse {
    // `state` comes back from outside, so both of its parts are checked again.
    let (nonce, requested_uri) = params
        .state
        .as_deref()
        .and_then(|s| s.split_once('.'))
        .unzip();
    let frontend_uri = requested_uri
        .and_then(|uri| state.config.allowed_redirect(uri))
        .unwrap_or(&state.config.frontend_redirect_url);

    let result = if nonce.is_some_and(|n| has_state_cookie(&state.config, &headers, n)) {
        services::oauth::handle_callback(&provider, &params.code, &state.config, &state.db).await
    } else {
        Err(AppError::Unauthorized(
            "로그인 요청을 확인할 수 없습니다. 다시 시도해주세요.".to_string(),
        ))
    };

    let location = match result {
        Ok(auth) => {
            let user_json = serde_json::to_string(&auth.user).unwrap_or_default();
            format!(
                "{}?access_token={}&user={}",
                frontend_uri,
                auth.access_token,
                urlencoding::encode(&user_json),
            )
        }
        Err(e) => {
            tracing::error!("OAuth callback error: {:?}", e);
            format!(
                "{}?error={}",
                frontend_uri,
                urlencoding::encode(&e.to_string()),
            )
        }
    };

    (
        AppendHeaders([(header::SET_COOKIE, state_cookie(&state.config, "", 0))]),
        Redirect::temporary(&location),
    )
}

/// `__Host-` keeps other subdomains from setting the cookie, but requires HTTPS.
fn state_cookie_name(config: &AppConfig) -> &'static str {
    if config.oauth_redirect_base.starts_with("https://") {
        "__Host-oauth_state"
    } else {
        "oauth_state"
    }
}

fn state_cookie(config: &AppConfig, value: &str, max_age_secs: u32) -> String {
    let secure = if config.oauth_redirect_base.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    format!(
        "{}={value}; HttpOnly; SameSite=Lax; Path=/; Max-Age={max_age_secs}{secure}",
        state_cookie_name(config),
    )
}

fn has_state_cookie(config: &AppConfig, headers: &HeaderMap, nonce: &str) -> bool {
    !nonce.is_empty()
        && headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .any(|(name, value)| name == state_cookie_name(config) && value == nonce)
}
