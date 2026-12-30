//! Who sends a request to the account and trip API, and whether our own page sent it.

use std::{
    convert::Infallible,
    net::{IpAddr, Ipv6Addr},
};

use axum::{
    async_trait,
    extract::{FromRequestParts, Request, State},
    http::{header, request::Parts, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};

use crate::{
    error::{AppError, AppResult},
    services::{self, auth::TokenHash},
    AppState,
};

/// `__Host-` keeps other subdomains from setting the cookie.
const SESSION_COOKIE: &str = "__Host-aurora_session";
/// Set by nginx, which must overwrite what the client sent.
const CLIENT_IP_HEADER: &str = "x-real-ip";
/// All requests without a usable IP share one limit.
const UNKNOWN_CLIENT: &str = "unknown";

/// A logged-in request; any other answers 401.
pub struct Session {
    pub user_id: i64,
    pub token: TokenHash,
}

#[async_trait]
impl FromRequestParts<AppState> for Session {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = session_token(&parts.headers).ok_or_else(logged_out)?;
        let user_id = services::auth::find_session(&state.db, &token)
            .await?
            .ok_or_else(logged_out)?;
        Ok(Session { user_id, token })
    }
}

pub fn logged_out() -> AppError {
    AppError::Unauthorized("로그인이 필요해요.".to_owned())
}

pub fn session_token(headers: &HeaderMap) -> Option<TokenHash> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == SESSION_COOKIE)
        .map(|(_, value)| TokenHash::of(value))
}

/// What the attempts of one visitor are counted by.
pub struct Client(pub String);

#[async_trait]
impl<S: Send + Sync> FromRequestParts<S> for Client {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let ip = parts
            .headers
            .get(CLIENT_IP_HEADER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok());
        Ok(Client(ip.map_or(UNKNOWN_CLIENT.to_owned(), client_key)))
    }
}

/// One connection usually has a whole /64 of IPv6.
fn client_key(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => Ipv6Addr::from(u128::from(ip) >> 64 << 64).to_string(),
    }
}

/// For every route that uses the cookie. `SameSite` alone lets the other subdomains in.
pub async fn own_page_only(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let mut response = match check_change(&state, &request) {
        Ok(()) => next.run(request).await,
        Err(e) => e.into_response(),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn check_change(state: &AppState, request: &Request) -> AppResult<()> {
    if matches!(*request.method(), Method::GET | Method::HEAD) {
        return Ok(());
    }
    let text = |name| {
        let value = request.headers().get(name)?;
        value.to_str().ok()
    };
    if !text(header::ORIGIN).is_some_and(|origin| state.config.allows_origin(origin)) {
        return Err(AppError::Forbidden(
            "이 주소에서는 요청할 수 없어요.".to_owned(),
        ));
    }
    let media_type = text(header::CONTENT_TYPE).and_then(|value| value.split(';').next());
    if !media_type.is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json")) {
        return Err(AppError::Refused {
            status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
            code: "JSON_ONLY",
            message: "요청 형식이 올바르지 않아요.",
        });
    }
    Ok(())
}

/// An empty value with an age of 0 removes the cookie.
pub fn session_cookie(value: &str, max_age_secs: u32) -> String {
    format!(
        "{SESSION_COOKIE}={value}; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age={max_age_secs}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_ipv6_by_network() {
        let key = |ip: &str| client_key(ip.parse().unwrap());
        assert_eq!(key("203.0.113.7"), "203.0.113.7");
        assert_eq!(key("::ffff:203.0.113.7"), "203.0.113.7");
        assert_eq!(key("2001:db8:1:2:3:4:5:6"), key("2001:db8:1:2::1"));
        assert_ne!(key("2001:db8:1:2::1"), key("2001:db8:1:3::1"));
    }
}
