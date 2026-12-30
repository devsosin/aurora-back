//! The login API that no screen uses is gone, and social login is closed unless
//! `LOGIN_PROVIDERS` names the provider. None of these requests reaches the database.

mod common;

use std::process::Command;

use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use sqlx::PgPool;

use common::{app, send, test_config};

async fn status(method: Method, uri: &str) -> StatusCode {
    let db = PgPool::connect_lazy("postgres://unset@127.0.0.1:1/unset").unwrap();
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    send(app(db, test_config()), request).await.status()
}

#[tokio::test]
async fn removed_routes_answer_not_found() {
    for (method, uri) in [
        (Method::POST, "/v1/auth/signup"),
        (Method::POST, "/v1/auth/login"),
        (Method::GET, "/v1/bookmarks"),
        (Method::POST, "/v1/bookmarks"),
        (Method::DELETE, "/v1/bookmarks/1"),
        (Method::GET, "/v1/bookmarks/folders"),
        (Method::POST, "/v1/bookmarks/folders"),
        (Method::PUT, "/v1/bookmarks/folders/1"),
        (Method::DELETE, "/v1/bookmarks/folders/1"),
    ] {
        let found = status(method.clone(), uri).await;

        assert_eq!(found, StatusCode::NOT_FOUND, "{method} {uri}");
    }
}

#[tokio::test]
async fn closed_providers_answer_not_found() {
    // Also without the parameters the handlers ask for, and for names that do not exist.
    for provider in ["google", "kakao", "naver", "other"] {
        for uri in [
            format!("/v1/auth/oauth/{provider}"),
            format!(
                "/v1/auth/oauth/{provider}?redirect_uri=https://aurora.sosin.biz/auth/callback"
            ),
            format!("/v1/auth/oauth/{provider}/callback"),
            format!("/v1/auth/oauth/{provider}/callback?code=abc&state=x"),
        ] {
            let found = status(Method::GET, &uri).await;

            assert_eq!(found, StatusCode::NOT_FOUND, "{uri}");
        }
    }
}

#[test]
fn unknown_provider_name_stops_the_server() {
    let output = Command::new(env!("CARGO_BIN_EXE_backend"))
        // Away from the repository, so that no local settings file is read.
        .current_dir(std::env::temp_dir())
        .envs([
            ("DATABASE_URL", "postgres://unset@127.0.0.1:1/unset"),
            ("JWT_SECRET", "test-secret"),
            ("LOGIN_PROVIDERS", "kakao,apple"),
        ])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    for part in ["LOGIN_PROVIDERS", "apple", "kakao, google, naver"] {
        assert!(message.contains(part), "{message}");
    }
}
