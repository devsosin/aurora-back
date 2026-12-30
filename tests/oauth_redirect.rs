//! Redirect address and `state` checks. Providers are never called: the start step only
//! builds a URL, and the callbacks run without provider credentials.

mod common;

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use backend::config::AppConfig;
use reqwest::Url;
use sqlx::PgPool;

use common::{app, send, test_config};

const PRODUCTION: &str = "https://aurora.sosin.biz/auth/callback";
const DEFAULT: &str = "http://localhost:3000/oauth/callback";
const EXTRA: &str = "http://localhost:5173/auth/callback";
const NONCE: &str = "0123456789abcdef0123456789abcdef";

struct Redirected {
    target: String,
    error: Option<String>,
}

fn config() -> AppConfig {
    AppConfig {
        allowed_redirect_urls: vec![EXTRA.to_string()],
        google_client_id: Some("test-client".to_string()),
        login_providers: vec!["google".to_string()],
        ..test_config()
    }
}

async fn start(db: PgPool, redirect_uri: &str) -> axum::http::Response<Body> {
    let uri = format!(
        "/v1/auth/oauth/google?redirect_uri={}",
        urlencoding::encode(redirect_uri)
    );
    send(
        app(db, config()),
        Request::get(uri).body(Body::empty()).unwrap(),
    )
    .await
}

/// Callback with no client secret configured, so it fails before reaching the provider.
async fn callback(db: PgPool, state: Option<&str>, cookie: Option<&str>) -> Redirected {
    let mut uri = "/v1/auth/oauth/google/callback?code=abc".to_string();
    if let Some(state) = state {
        uri.push_str(&format!("&state={}", urlencoding::encode(state)));
    }
    let mut request = Request::get(uri);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let response = send(app(db, config()), request.body(Body::empty()).unwrap()).await;
    assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);

    let location = response.headers()[header::LOCATION].to_str().unwrap();
    let url = Url::parse(location).unwrap();
    Redirected {
        target: location.split('?').next().unwrap().to_string(),
        error: url
            .query_pairs()
            .find(|(key, _)| key == "error")
            .map(|(_, value)| value.into_owned()),
    }
}

fn cookie() -> String {
    format!("other=1; oauth_state={NONCE}")
}

#[sqlx::test(migrations = "./migrations")]
async fn start_accepts_allowed_addresses(db: PgPool) {
    for allowed in [PRODUCTION, DEFAULT, EXTRA] {
        let response = start(db.clone(), allowed).await;

        assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn start_binds_state_to_a_cookie(db: PgPool) {
    let secure = AppConfig {
        oauth_redirect_base: "https://aurora.sosin.biz".to_string(),
        ..config()
    };
    let uri = format!(
        "/v1/auth/oauth/google?redirect_uri={}",
        urlencoding::encode(PRODUCTION)
    );
    let response = send(
        app(db, secure),
        Request::get(uri).body(Body::empty()).unwrap(),
    )
    .await;

    let set_cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    let (pair, attributes) = set_cookie.split_once("; ").unwrap();
    let nonce = pair.strip_prefix("__Host-oauth_state=").unwrap();
    assert_eq!(nonce.len(), 32);
    for attribute in ["HttpOnly", "SameSite=Lax", "Secure", "Path=/"] {
        assert!(attributes.contains(attribute), "{attribute}");
    }

    let location = response.headers()[header::LOCATION].to_str().unwrap();
    let state = Url::parse(location)
        .unwrap()
        .query_pairs()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1
        .into_owned();
    assert_eq!(state, format!("{nonce}.{PRODUCTION}"));
}

#[sqlx::test(migrations = "./migrations")]
async fn start_rejects_other_addresses(db: PgPool) {
    for rejected in [
        "",
        "https://example.com/auth/callback",
        "https://aurora.sosin.biz.example.com/auth/callback",
        "https://aurora-sosin.biz/auth/callback",
        "https://aurora.sosin.biz@example.com/auth/callback",
        "https://example.com/https://aurora.sosin.biz/auth/callback",
        "https://aurora.sosin.biz/auth/callback/extra",
        "https://aurora.sosin.biz/auth/callbackx",
        "https://aurora.sosin.biz/auth",
        "https://aurora.sosin.biz/auth/callback?next=x",
        "https://aurora.sosin.biz/auth/callback#x",
        "https://aurora.sosin.biz:8443/auth/callback",
        "http://aurora.sosin.biz/auth/callback",
        "//aurora.sosin.biz/auth/callback",
    ] {
        let response = start(db.clone(), rejected).await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{rejected}");
    }

    let request = Request::get("/v1/auth/oauth/google")
        .body(Body::empty())
        .unwrap();
    let response = send(app(db, config()), request).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "./migrations")]
async fn callback_returns_to_allowed_address(db: PgPool) {
    let state = format!("{NONCE}.{PRODUCTION}");

    let redirected = callback(db, Some(&state), Some(&cookie())).await;

    assert_eq!(redirected.target, PRODUCTION);
    // Passed the state check and reached the provider step.
    assert!(redirected.error.unwrap().contains("Google OAuth"));
}

#[sqlx::test(migrations = "./migrations")]
async fn callback_ignores_tampered_address(db: PgPool) {
    for tampered in [
        "https://example.com/auth/callback",
        "https://aurora.sosin.biz.example.com/auth/callback",
        "https://aurora.sosin.biz/auth/callback/../x",
    ] {
        let state = format!("{NONCE}.{tampered}");

        let redirected = callback(db.clone(), Some(&state), Some(&cookie())).await;

        assert_eq!(redirected.target, DEFAULT, "{tampered}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn callback_without_state_uses_default_address(db: PgPool) {
    for state in [None, Some(""), Some("https://example.com/auth/callback")] {
        let redirected = callback(db.clone(), state, Some(&cookie())).await;

        assert_eq!(redirected.target, DEFAULT);
        assert!(redirected.error.unwrap().contains("다시 시도"));
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn callback_requires_matching_cookie(db: PgPool) {
    let state = format!("{NONCE}.{PRODUCTION}");
    let empty = format!(".{PRODUCTION}");
    for (state, cookie) in [
        (&state, None),
        (&state, Some("oauth_state=ffffffffffffffffffffffffffffffff")),
        (&empty, Some("oauth_state=")),
    ] {
        let redirected = callback(db.clone(), Some(state), cookie).await;

        assert_eq!(redirected.target, PRODUCTION);
        assert!(redirected.error.unwrap().contains("다시 시도"));
    }
}
