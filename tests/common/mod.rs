// Each test binary uses its own part of these helpers.
#![allow(dead_code)]

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, Response, StatusCode},
    Router,
};
use backend::{config::AppConfig, routes, AppState};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;

pub fn test_config() -> AppConfig {
    AppConfig {
        database_url: String::new(),
        jwt_secret: "test-secret".to_string(),
        jwt_expiry_hours: 1,
        oauth_redirect_base: "http://localhost:3001".to_string(),
        frontend_redirect_url: "http://localhost:3000/oauth/callback".to_string(),
        allowed_redirect_urls: Vec::new(),
        google_client_id: None,
        google_client_secret: None,
        kakao_client_id: None,
        kakao_client_secret: None,
        naver_client_id: None,
        naver_client_secret: None,
    }
}

pub fn app(db: PgPool, config: AppConfig) -> Router {
    routes::create_router(AppState {
        db,
        config,
        map: Default::default(),
    })
}

pub async fn send(app: Router, request: Request<Body>) -> Response<Body> {
    app.oneshot(request).await.expect("router is infallible")
}

pub async fn post_json(app: Router, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::post(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    send_json(app, request).await
}

pub async fn get_json(app: Router, uri: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut request = Request::get(uri);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    send_json(app, request.body(Body::empty()).unwrap()).await
}

async fn send_json(app: Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = send(app, request).await;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}
