// Each test binary uses its own part of these helpers.
#![allow(dead_code)]

pub mod post;

use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    http::{header, request::Builder, HeaderMap, Method, Request, Response, StatusCode},
    Router,
};
use backend::{config::AppConfig, routes, services::mail::Mailer, AppState};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;

pub fn test_config() -> AppConfig {
    AppConfig {
        database_url: String::new(),
        allowed_origins: Vec::new(),
    }
}

/// Without mail
pub fn app(db: PgPool, config: AppConfig) -> Router {
    app_with(db, config, None)
}

pub fn app_with_mail(db: &PgPool, mailer: Arc<Mailer>) -> Router {
    app_with(db.clone(), test_config(), Some(mailer))
}

fn app_with(db: PgPool, config: AppConfig, mailer: Option<Arc<Mailer>>) -> Router {
    routes::create_router(AppState {
        db,
        config,
        map: Default::default(),
        limits: Default::default(),
        mailer,
        notices: Default::default(),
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

pub async fn get_json(app: Router, uri: &str) -> (StatusCode, Value) {
    let request = Request::get(uri).body(Body::empty()).unwrap();
    send_json(app, request).await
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

pub const ORIGIN: &str = "https://aurora.sosin.biz";

pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

/// A page of the frontend in one browser: it keeps the cookie and has its own IP.
#[derive(Clone)]
pub struct Browser {
    /// Clones share the limits.
    pub app: Router,
    pub cookie: Option<String>,
    pub ip: String,
}

impl Browser {
    pub fn new(app: Router) -> Self {
        Browser {
            app,
            cookie: None,
            ip: "203.0.113.1".to_owned(),
        }
    }

    /// Logged in to a new account, without the time that a password takes.
    pub async fn logged_in(app: Router, db: &PgPool, email: &str) -> Self {
        let token = format!("token of {email}");
        sqlx::query(
            "WITH account AS (
                 INSERT INTO tb_user (email, oauth_provider, oauth_id, nickname, password_hash)
                 VALUES ($1, 'local', $1, 'tester', 'unused') RETURNING id
             )
             INSERT INTO tb_user_session (token_hash, user_id)
             SELECT sha256(convert_to($2, 'UTF8')), id FROM account",
        )
        .bind(email)
        .bind(&token)
        .execute(db)
        .await
        .unwrap();
        Browser {
            cookie: Some(token),
            ..Browser::new(app)
        }
    }

    pub async fn get(&mut self, uri: &str) -> Reply {
        self.request(self.builder(Method::GET, uri), Body::empty())
            .await
    }

    pub async fn send(&mut self, method: Method, uri: &str, body: Value) -> Reply {
        let request = self
            .builder(method, uri)
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/json");
        self.request(request, Body::from(body.to_string())).await
    }

    pub fn builder(&self, method: Method, uri: &str) -> Builder {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-real-ip", &self.ip);
        match &self.cookie {
            Some(token) => request.header(
                header::COOKIE,
                format!("other=1; __Host-aurora_session={token}"),
            ),
            None => request,
        }
    }

    pub async fn request(&mut self, request: Builder, body: Body) -> Reply {
        let response = send(self.app.clone(), request.body(body).unwrap()).await;
        let status = response.status();
        let headers = response.headers().clone();
        if let Some(cookie) = headers.get(header::SET_COOKIE) {
            let pair = cookie.to_str().unwrap().split(';').next().unwrap();
            let token = pair.strip_prefix("__Host-aurora_session=").unwrap();
            self.cookie = Some(token.to_owned()).filter(|token| !token.is_empty());
        }
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        Reply {
            status,
            headers,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }
}
