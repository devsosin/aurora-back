//! Places without a Google ID, left behind when a repair moves a wrong pin.

mod common;

use axum::http::StatusCode;
use serde_json::json;
use sqlx::PgPool;

use common::{app, get_json, post_json, test_config};

const PLACE_REPAIR: i64 = 11;

/// Article 1 visits both places. Neither has a Google ID, name, address or rating.
async fn seed(db: &PgPool) {
    for sql in [
        "INSERT INTO tb_article_metadata (id, title, link, quality) VALUES
            (1, 'two places', 'https://example.com/1', 0.9)",
        "INSERT INTO tb_place (id, name, category, geom) VALUES
            (1, 'Seoul A', 'cafe', ST_SetSRID(ST_MakePoint(127.00, 37.50), 4326)),
            (2, 'Seoul B', 'cafe', ST_SetSRID(ST_MakePoint(127.01, 37.51), 4326))",
        "INSERT INTO tb_mentioned_place (id, article_id, place_id, sequence) VALUES
            (1, 1, 1, 1), (2, 1, 2, 2)",
    ] {
        sqlx::query(sql).execute(db).await.unwrap();
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn every_place_response_works_without_google_values(db: PgPool) {
    seed(&db).await;
    let app = app(db.clone(), test_config());

    let bounds = json!({ "north": 38.0, "south": 37.0, "east": 128.0, "west": 126.5 });
    let (status, pins) =
        post_json(app.clone(), "/v1/map/places", json!({ "bounds": bounds })).await;
    assert_eq!(status, StatusCode::OK, "{pins}");
    assert_eq!(pins.as_array().unwrap().len(), 2);
    assert_eq!(pins[0]["name"], "Seoul A");

    for uri in ["/v1/articles/1", "/v1/articles/1/route"] {
        let (status, body) = get_json(app.clone(), uri, None).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert!(body.to_string().contains("Seoul B"), "{uri}: {body}");
    }
    let (status, body) = get_json(app.clone(), "/v1/places/1/mentions", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 1);

    let account = json!({
        "email": "user@example.com",
        "nickname": "tester",
        "password": "password123",
        "passwordConfirm": "password123",
    });
    let (status, _) = post_json(app.clone(), "/v1/auth/signup", account.clone()).await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, login) = post_json(app.clone(), "/v1/auth/login", account).await;
    sqlx::query(
        "INSERT INTO tb_bookmark (user_id, bookmark_type, place_id)
         SELECT id, 'PLACE', 1 FROM tb_user",
    )
    .execute(&db)
    .await
    .unwrap();
    let token = login["accessToken"].as_str().unwrap();
    let (status, body) = get_json(app, "/v1/bookmarks", Some(token)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["bookmarks"][0]["place"]["name"], "Seoul A");
}

#[sqlx::test(migrations = "./migrations")]
async fn known_google_ids_stay_unique(db: PgPool) {
    seed(&db).await;
    let set_id = "UPDATE tb_place SET google_place_id = 'g1' WHERE id = $1";
    sqlx::query(set_id).bind(1).execute(&db).await.unwrap();
    assert!(sqlx::query(set_id).bind(2).execute(&db).await.is_err());
}

/// A manual rollback deletes the row in `_sqlx_migrations`; upgrading again must not fail.
#[sqlx::test(migrations = "./migrations")]
async fn migration_can_be_applied_again_and_allows_renames(db: PgPool) {
    seed(&db).await;
    let log = "INSERT INTO tb_place_change_log (kind, place_id, batch_id, decided_by)
               VALUES ($1, 1, 'b1', 'test')";
    sqlx::query(log).bind("rename").execute(&db).await.unwrap();
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = $1")
        .bind(PLACE_REPAIR)
        .execute(&db)
        .await
        .unwrap();

    sqlx::migrate!("./migrations").run(&db).await.unwrap();

    sqlx::query(log).bind("rename").execute(&db).await.unwrap();
    assert!(sqlx::query(log).bind("delete").execute(&db).await.is_err());
}
