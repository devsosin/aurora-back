use axum::{
    extract::State,
    http::{header, HeaderMap, HeaderName, StatusCode},
    response::{AppendHeaders, IntoResponse},
    Json,
};

use crate::{
    dto::auth::{
        AccountResponse, ChangePasswordRequest, CodeRequest, CodeSentResponse, Credentials,
        DeleteAccountRequest, PasswordCodeRequest, ResendRequest, ResetPasswordRequest,
        SignupRequest,
    },
    error::AppResult,
    middleware::{
        auth::{session_cookie, session_token, Client, Session},
        json::JsonBody,
    },
    services::{self, auth::MAX_SESSION_DAYS},
    AppState,
};

const COOKIE_MAX_AGE_SECS: u32 = MAX_SESSION_DAYS as u32 * 24 * 60 * 60;

type SetCookie = AppendHeaders<[(HeaderName, String); 1]>;

pub async fn signup(
    State(state): State<AppState>,
    Client(client): Client,
    JsonBody(payload): JsonBody<SignupRequest>,
) -> AppResult<(StatusCode, Json<CodeSentResponse>)> {
    let mailer = state.mailer.as_deref();
    let sent =
        services::auth::start_signup(&state.db, &state.limits, mailer, &client, payload).await?;
    Ok((StatusCode::ACCEPTED, Json(sent)))
}

pub async fn resend_signup_code(
    State(state): State<AppState>,
    Client(client): Client,
    JsonBody(payload): JsonBody<ResendRequest>,
) -> AppResult<(StatusCode, Json<CodeSentResponse>)> {
    let sent = services::auth::resend_signup_code(
        &state.db,
        &state.limits,
        state.mailer.as_deref(),
        &client,
        &payload.request_id,
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(sent)))
}

pub async fn finish_signup(
    State(state): State<AppState>,
    JsonBody(payload): JsonBody<CodeRequest>,
) -> AppResult<impl IntoResponse> {
    let (account, token) =
        services::auth::finish_signup(&state.db, state.mailer.clone(), payload).await?;
    state.notices.notify_one();
    Ok((StatusCode::CREATED, logged_in(&token), Json(account)))
}

pub async fn send_password_code(
    State(state): State<AppState>,
    Client(client): Client,
    JsonBody(payload): JsonBody<PasswordCodeRequest>,
) -> AppResult<(StatusCode, Json<CodeSentResponse>)> {
    let mailer = state.mailer.clone();
    let sent = services::auth::send_password_code(
        &state.db,
        &state.limits,
        mailer,
        &client,
        &payload.email,
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(sent)))
}

pub async fn reset_password(
    State(state): State<AppState>,
    JsonBody(payload): JsonBody<ResetPasswordRequest>,
) -> AppResult<impl IntoResponse> {
    let (account, token) =
        services::auth::reset_password(&state.db, &state.limits, payload).await?;
    Ok((logged_in(&token), Json(account)))
}

pub async fn login(
    State(state): State<AppState>,
    Client(client): Client,
    JsonBody(payload): JsonBody<Credentials>,
) -> AppResult<impl IntoResponse> {
    let (account, token) =
        services::auth::login(&state.db, &state.limits, &client, payload).await?;
    Ok((logged_in(&token), Json(account)))
}

/// Also without a session, so that the cookie always goes.
pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> AppResult<impl IntoResponse> {
    if let Some(token) = session_token(&headers) {
        services::auth::end_session(&state.db, &token).await?;
    }
    Ok((StatusCode::NO_CONTENT, logged_out()))
}

pub async fn logout_everywhere(
    State(state): State<AppState>,
    session: Session,
) -> AppResult<impl IntoResponse> {
    services::auth::end_all_sessions(&state.db, session.user_id).await?;
    Ok((StatusCode::NO_CONTENT, logged_out()))
}

pub async fn get_me(
    State(state): State<AppState>,
    session: Session,
) -> AppResult<Json<AccountResponse>> {
    let account = services::auth::get_account(&state.db, session.user_id).await?;
    Ok(Json(account))
}

pub async fn change_password(
    State(state): State<AppState>,
    Client(client): Client,
    session: Session,
    JsonBody(payload): JsonBody<ChangePasswordRequest>,
) -> AppResult<StatusCode> {
    services::auth::change_password(&state.db, &state.limits, &client, &session, payload).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_me(
    State(state): State<AppState>,
    Client(client): Client,
    session: Session,
    JsonBody(payload): JsonBody<DeleteAccountRequest>,
) -> AppResult<impl IntoResponse> {
    services::auth::delete_account(
        &state.db,
        &state.limits,
        &client,
        session.user_id,
        payload.password,
    )
    .await?;
    Ok((StatusCode::NO_CONTENT, logged_out()))
}

fn logged_in(token: &str) -> SetCookie {
    AppendHeaders([(
        header::SET_COOKIE,
        session_cookie(token, COOKIE_MAX_AGE_SECS),
    )])
}

fn logged_out() -> SetCookie {
    AppendHeaders([(header::SET_COOKIE, session_cookie("", 0))])
}
