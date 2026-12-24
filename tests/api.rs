//! Runs against a real PostGIS database: `#[sqlx::test]` creates a fresh database
//! per test from `DATABASE_URL` and applies `migrations/`.

mod common;

use axum::http::StatusCode;
use serde_json::json;
use sqlx::PgPool;

use common::{app, post_json, test_config};

#[sqlx::test(migrations = "./migrations")]
async fn migrations_apply_with_postgis(db: PgPool) {
    let version: String = sqlx::query_scalar("SELECT postgis_lib_version()")
        .fetch_one(&db)
        .await
        .unwrap();

    assert!(!version.is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn signup_then_login(db: PgPool) {
    let app = app(db, test_config());

    let (status, _) = post_json(
        app.clone(),
        "/v1/auth/signup",
        json!({
            "email": "user@example.com",
            "nickname": "tester",
            "password": "password123",
            "passwordConfirm": "password123",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, body) = post_json(
        app,
        "/v1/auth/login",
        json!({ "email": "user@example.com", "password": "password123" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["user"]["nickname"], "tester");
}

#[sqlx::test(migrations = "./migrations")]
async fn map_search_on_empty_database(db: PgPool) {
    let (status, _) = post_json(
        app(db, test_config()),
        "/v1/map/places",
        json!({ "bounds": { "north": 38.0, "south": 37.0, "east": 128.0, "west": 126.0 } }),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
}
