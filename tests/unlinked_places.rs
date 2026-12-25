//! Article-place links with an empty `place_id`, left behind by a link repair.

mod common;

use axum::http::StatusCode;
use serde_json::{json, Value};
use sqlx::{migrate::Migrator, PgPool};

use common::{app, get_json, post_json, test_config};

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");
const LINK_REPAIR: i64 = 10;

/// Applies the migrations up to and including `version`. Like the server, it accepts a DB that
/// already has newer ones.
async fn migrate_to(db: &PgPool, version: i64) {
    let migrator = Migrator {
        migrations: MIGRATOR
            .iter()
            .filter(|m| m.version <= version)
            .cloned()
            .collect::<Vec<_>>()
            .into(),
        ignore_missing: true,
        ..Migrator::DEFAULT
    };
    migrator.run(db).await.unwrap();
}

/// Articles: 1 visits places 1, 2, 3; 2 visits only place 2; 3 visits only place 3.
/// Places 1 and 3 are in Seoul, place 2 is in Paris.
async fn seed(db: &PgPool) {
    for sql in [
        "INSERT INTO tb_article_metadata (id, title, link, quality) VALUES
            (1, 'three places', 'https://example.com/1', 0.9),
            (2, 'one place',    'https://example.com/2', 0.8),
            (3, 'untouched',    'https://example.com/3', 0.7)",
        "INSERT INTO tb_place (id, google_place_id, name, category, geom) VALUES
            (1, 'g1', 'Seoul A', 'cafe', ST_SetSRID(ST_MakePoint(127.00, 37.50), 4326)),
            (2, 'g2', 'Paris',   'cafe', ST_SetSRID(ST_MakePoint(2.35, 48.85), 4326)),
            (3, 'g3', 'Seoul B', 'cafe', ST_SetSRID(ST_MakePoint(127.01, 37.51), 4326))",
        "INSERT INTO tb_mentioned_place (id, article_id, place_id, sequence, review_context) VALUES
            (1, 1, 1, 1, 'first'),
            (2, 1, 2, 2, 'second'),
            (3, 1, 3, 3, 'third'),
            (4, 2, 2, 1, 'only'),
            (5, 3, 3, 1, 'only')",
    ] {
        sqlx::query(sql).execute(db).await.unwrap();
    }
}

async fn unlink(db: &PgPool, mention_ids: &[i64]) {
    sqlx::query("UPDATE tb_mentioned_place SET place_id = NULL WHERE id = ANY($1)")
        .bind(mention_ids)
        .execute(db)
        .await
        .unwrap();
}

async fn mentions(db: &PgPool) -> Vec<(i64, i64, Option<i32>, Option<i32>, Option<String>)> {
    sqlx::query_as(
        "SELECT id, article_id, place_id, sequence, review_context
         FROM tb_mentioned_place ORDER BY id",
    )
    .fetch_all(db)
    .await
    .unwrap()
}

async fn search(db: &PgPool, body: Value) -> (Vec<i64>, i64, bool) {
    let app = app(db.clone(), test_config());
    let (status, body) = post_json(app, "/v1/articles/search", body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (
        ints(&body["articles"], "/id"),
        body["total"].as_i64().unwrap(),
        body["hasMore"].as_bool().unwrap(),
    )
}

async fn get(db: &PgPool, uri: &str) -> Value {
    let (status, body) = get_json(app(db.clone(), test_config()), uri, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn ints(rows: &Value, pointer: &str) -> Vec<i64> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row.pointer(pointer).unwrap().as_i64().unwrap())
        .collect()
}

#[sqlx::test(migrations = false)]
async fn migration_keeps_existing_links(db: PgPool) {
    migrate_to(&db, LINK_REPAIR - 1).await;
    seed(&db).await;
    let before = mentions(&db).await;
    assert!(
        sqlx::query("UPDATE tb_mentioned_place SET place_id = NULL WHERE id = 2")
            .execute(&db)
            .await
            .is_err()
    );

    migrate_to(&db, LINK_REPAIR).await;

    assert_eq!(mentions(&db).await, before);
    unlink(&db, &[2]).await;
    assert_eq!(
        mentions(&db).await[1],
        (2, 1, None, Some(2), Some("second".to_string()))
    );
}

/// A manual rollback deletes the row in `_sqlx_migrations`; upgrading again must not fail.
#[sqlx::test(migrations = "./migrations")]
async fn migration_can_be_applied_again(db: PgPool) {
    seed(&db).await;
    unlink(&db, &[2]).await;
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version = $1")
        .bind(LINK_REPAIR)
        .execute(&db)
        .await
        .unwrap();

    migrate_to(&db, LINK_REPAIR).await;

    assert_eq!(mentions(&db).await[1].2, None);
}

#[sqlx::test(migrations = "./migrations")]
async fn search_skips_unlinked_places(db: PgPool) {
    seed(&db).await;
    let paris = json!({ "bounds": { "north": 49.0, "south": 48.0, "east": 3.0, "west": 2.0 } });
    let seoul = json!({ "bounds": { "north": 38.0, "south": 37.0, "east": 128.0, "west": 126.0 } });
    assert_eq!(search(&db, json!({})).await, (vec![1, 2, 3], 3, false));
    assert_eq!(search(&db, paris.clone()).await, (vec![1, 2], 2, false));

    unlink(&db, &[2, 4]).await;

    // Article 2 has no place left, so it leaves the results and the total together.
    assert_eq!(search(&db, json!({})).await, (vec![1, 3], 2, false));
    assert_eq!(
        search(&db, json!({ "pageSize": 1 })).await,
        (vec![1], 2, true)
    );
    assert_eq!(
        search(&db, json!({ "pageSize": 1, "page": 1 })).await,
        (vec![3], 2, false)
    );
    assert_eq!(search(&db, paris).await, (vec![], 0, false));
    assert_eq!(search(&db, seoul).await, (vec![1, 3], 2, false));
}

#[sqlx::test(migrations = "./migrations")]
async fn article_detail_and_route_skip_unlinked_places(db: PgPool) {
    seed(&db).await;
    unlink(&db, &[2, 4]).await;

    let article = get(&db, "/v1/articles/1").await;
    assert_eq!(ints(&article["placeTimeline"], "/place/id"), [1, 3]);
    assert_eq!(ints(&article["placeTimeline"], "/order"), [1, 3]);
    let route = get(&db, "/v1/articles/1/route").await;
    assert_eq!(ints(&route["route"], "/placeId"), [1, 3]);

    // An article without any place left still opens.
    let article = get(&db, "/v1/articles/2").await;
    assert_eq!(article["title"], "one place");
    assert_eq!(article["placeTimeline"], json!([]));
    let route = get(&db, "/v1/articles/2/route").await;
    assert_eq!(route["route"], json!([]));
}

#[sqlx::test(migrations = "./migrations")]
async fn place_mentions_and_map_with_unlinked_places(db: PgPool) {
    seed(&db).await;
    unlink(&db, &[2]).await;

    let rows = get(&db, "/v1/places/2/mentions").await;
    assert_eq!(ints(&rows, "/articleId"), [2]);
    unlink(&db, &[4]).await;
    assert_eq!(get(&db, "/v1/places/2/mentions").await, json!([]));

    // Pins come from tb_place alone: single pins and clusters keep every place.
    let app = app(db, test_config());
    for (bounds, expected) in [
        (
            json!({ "north": 49.0, "south": 48.0, "east": 3.0, "west": 2.0 }),
            1,
        ),
        (
            json!({ "north": 60.0, "south": 30.0, "east": 130.0, "west": 0.0 }),
            3,
        ),
    ] {
        let (status, pins) =
            post_json(app.clone(), "/v1/map/places", json!({ "bounds": bounds })).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(ints(&pins, "/count").iter().sum::<i64>(), expected);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn bookmarks_survive_unlinking(db: PgPool) {
    seed(&db).await;
    let app = app(db.clone(), test_config());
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
    let (_, login) = post_json(
        app.clone(),
        "/v1/auth/login",
        json!({ "email": "user@example.com", "password": "password123" }),
    )
    .await;
    sqlx::query(
        "INSERT INTO tb_bookmark (user_id, bookmark_type, article_id, place_id)
         SELECT u.id, b.* FROM tb_user u,
             (VALUES ('ARTICLE', 2, NULL), ('PLACE', NULL, 2)) AS b(type, article_id, place_id)",
    )
    .execute(&db)
    .await
    .unwrap();

    unlink(&db, &[2, 4]).await;

    let token = login["accessToken"].as_str().unwrap();
    let (status, body) = get_json(app, "/v1/bookmarks", Some(token)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["total"], 2);
    let bookmarks = body["bookmarks"].as_array().unwrap();
    assert!(bookmarks.iter().any(|b| b["article"]["id"] == 2));
    assert!(bookmarks.iter().any(|b| b["place"]["id"] == 2));
}

/// The log alone is enough to put a batch back.
#[sqlx::test(migrations = "./migrations")]
async fn change_log_can_undo_a_batch(db: PgPool) {
    seed(&db).await;
    let before = mentions(&db).await;
    sqlx::query(
        "INSERT INTO tb_place_change_log
            (kind, batch_id, mention_id, place_id, old_place_id, new_place_id, reason, decided_by)
         VALUES ('relink', 'b1', 2, 2, 2, 1, 'wrong region', 'test'),
                ('unlink', 'b1', 4, 2, 2, NULL, 'wrong region', 'test')",
    )
    .execute(&db)
    .await
    .unwrap();
    let apply = "UPDATE tb_mentioned_place m SET place_id = l.new_place_id
                 FROM tb_place_change_log l WHERE l.batch_id = 'b1' AND l.mention_id = m.id";
    sqlx::query(apply).execute(&db).await.unwrap();
    assert_ne!(mentions(&db).await, before);

    let undone = sqlx::query(
        "UPDATE tb_mentioned_place m SET place_id = l.old_place_id
         FROM tb_place_change_log l
         WHERE l.batch_id = 'b1' AND l.mention_id = m.id
           AND m.place_id IS NOT DISTINCT FROM l.new_place_id",
    )
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(undone.rows_affected(), 2);
    assert_eq!(mentions(&db).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn change_log_rejects_rows_that_cannot_be_undone(db: PgPool) {
    let insert = "INSERT INTO tb_place_change_log
        (kind, batch_id, mention_id, place_id, old_place_id, new_place_id, reason, decided_by)
        VALUES ";
    let accepted = "('unlink', 'b1', 1, 2, 2, NULL, 'r', 'test')";
    sqlx::query(&format!("{insert}{accepted}"))
        .execute(&db)
        .await
        .unwrap();

    for rejected in [
        accepted, // same change twice in one batch
        "('unlink', NULL, 2, 2, 2, NULL, 'r', 'test')",
        "('unlink', 'b1', NULL, 2, 2, NULL, 'r', 'test')",
        "('unlink', 'b1', 2, 2, NULL, NULL, 'r', 'test')",
        "('unlink', 'b1', 2, 2, 2, NULL, NULL, 'test')",
        "('unlink', 'b1', 2, 2, 2, 3, 'r', 'test')",
        "('relink', 'b1', 2, 2, 2, NULL, 'r', 'test')",
        "('relink', 'b1', 2, 2, 2, 2, 'r', 'test')",
        "('delete', 'b1', 2, 2, 2, NULL, 'r', 'test')",
    ] {
        let result = sqlx::query(&format!("{insert}{rejected}"))
            .execute(&db)
            .await;
        assert!(result.is_err(), "accepted: {rejected}");
    }
}
