//! Lines written for places, as aurora-collector loads them.

mod common;

use axum::http::StatusCode;
use serde_json::{json, Value};
use sqlx::{migrate::Migrator, PgPool};

use common::{app, get_json, test_config};

const PLACE_LINE: i64 = 17;
/// 교토
const PICKS: &str = "/v1/cities/%EA%B5%90%ED%86%A0/picks";

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn run(db: &PgPool, sql: &str) {
    sqlx::raw_sql(sql).execute(db).await.unwrap();
}

/// Sights 1 to 25, where authors 0 to 29 name 1 to 20 and only authors 0 and 1 name the others.
/// A mention says "review <place>".
async fn seed(db: &PgPool) {
    run(
        db,
        "INSERT INTO tb_place (id, name, category, geom)
             SELECT i, 'Place ' || i, '관광명소', ST_SetSRID(ST_MakePoint(135.7, 35), 4326)
             FROM generate_series(1, 25) AS i;
         INSERT INTO tb_article_metadata (id, title, link, companion, city, country, quality)
             SELECT i, 'Post', 'https://blog.naver.com/a' || i || '/1', '친구', '{교토}', '{일본}',
                 90 - i
             FROM generate_series(0, 29) AS i;
         INSERT INTO tb_mentioned_place (article_id, place_id, review_context)
             SELECT a.id, p, 'review ' || p
             FROM tb_article_metadata a, generate_series(1, 25) AS p
             WHERE p <= 20 OR a.id < 2",
    )
    .await;
}

async fn line(db: &PgPool, place: i32, line: &str, batch: &str) {
    sqlx::query(
        "INSERT INTO tb_place_line (place_id, line, batch_id, decided_by)
         VALUES ($1, $2, $3, 'test')",
    )
    .bind(place)
    .bind(line)
    .bind(batch)
    .execute(db)
    .await
    .unwrap();
}

async fn undo(db: &PgPool, batch: &str) {
    let undo = format!("UPDATE tb_place_line SET undone_at = NOW() WHERE batch_id = '{batch}'");
    run(db, &undo).await;
}

async fn get(db: &PgPool, uri: &str) -> Value {
    let (status, body) = get_json(app(db.clone(), test_config()), uri, None).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// The line of a place on a page of the city. Panics when the place is not there.
async fn listed(db: &PgPool, query: &str, id: i32) -> Value {
    let body = get(db, &format!("{PICKS}?{query}")).await;
    let places = body["places"].as_array().unwrap();
    places.iter().find(|p| p["id"] == id).unwrap()["line"].clone()
}

async fn detail(db: &PgPool, id: i32) -> Value {
    get(db, &format!("/v1/places/{id}")).await["line"].clone()
}

/// Without the lines, everything a client can see.
async fn without_lines(db: &PgPool) -> Vec<Value> {
    let mut bodies = vec![
        get(db, PICKS).await,
        get(db, &format!("{PICKS}?page=1")).await,
        get(db, "/v1/places/1").await,
        get(db, "/v1/cities").await,
    ];
    for body in &mut bodies {
        let places = body.get_mut("places").and_then(Value::as_array_mut);
        for place in places.into_iter().flatten() {
            place.as_object_mut().unwrap().remove("line").unwrap();
        }
        if let Some(body) = body.as_object_mut() {
            body.remove("line");
        }
    }
    bodies
}

#[sqlx::test(migrations = "./migrations")]
async fn a_line_comes_next_to_the_reviews_and_goes_with_its_batch(db: PgPool) {
    seed(&db).await;
    assert_eq!(listed(&db, "", 1).await, Value::Null);
    assert_eq!(detail(&db, 1).await, Value::Null);
    let before = without_lines(&db).await;

    line(&db, 1, "written 1", "b").await;
    line(&db, 21, "written 21", "b").await;
    for query in ["", "view=first"] {
        assert_eq!(listed(&db, query, 1).await, "written 1", "{query}");
    }
    // Not in the chosen list.
    assert_eq!(listed(&db, "page=1", 21).await, "written 21");
    assert_eq!(listed(&db, "", 2).await, Value::Null);
    assert_eq!(detail(&db, 1).await, "written 1");
    assert_eq!(without_lines(&db).await, before, "nothing else changes");

    undo(&db, "b").await;
    assert_eq!(listed(&db, "", 1).await, Value::Null);
    assert_eq!(detail(&db, 1).await, Value::Null);
    line(&db, 1, "again", "c").await;
    assert_eq!(listed(&db, "", 1).await, "again");
    assert_eq!(detail(&db, 1).await, "again");
}

#[sqlx::test(migrations = "./migrations")]
async fn a_merged_place_brings_its_line(db: PgPool) {
    seed(&db).await;
    line(&db, 2, "written 2", "b").await;
    run(&db, "INSERT INTO tb_place_redirect VALUES (2, 1), (3, 1)").await;
    assert_eq!(listed(&db, "", 1).await, "written 2");
    for id in [1, 2, 3] {
        assert_eq!(detail(&db, id).await, "written 2");
    }

    // The older one of two merged places, and before both the place's own.
    line(&db, 3, "written 3", "b").await;
    assert_eq!(listed(&db, "", 1).await, "written 2");
    line(&db, 1, "written 1", "b").await;
    assert_eq!(listed(&db, "", 1).await, "written 1");
    assert_eq!(detail(&db, 2).await, "written 1");

    run(&db, "DELETE FROM tb_place_redirect").await;
    for id in [1, 2, 3] {
        assert_eq!(listed(&db, "", id).await, format!("written {id}"));
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_place_has_one_line_in_use(db: PgPool) {
    seed(&db).await;
    line(&db, 1, "first", "b").await;
    let insert = |place: i32, line: &str| {
        format!(
            "INSERT INTO tb_place_line (place_id, line, batch_id, decided_by)
             VALUES ({place}, '{line}', 'c', 'test')"
        )
    };
    for refused in [insert(1, "second"), insert(2, " "), insert(99, "no place")] {
        assert!(
            sqlx::query(&refused).execute(&db).await.is_err(),
            "{refused}"
        );
    }
    undo(&db, "b").await;
    run(&db, &insert(1, "second")).await;
    assert_eq!(detail(&db, 1).await, json!("second"));

    // A manual rollback deletes the row in `_sqlx_migrations`; upgrading again must not fail.
    let forget = format!("DELETE FROM _sqlx_migrations WHERE version = {PLACE_LINE}");
    run(&db, &forget).await;
    MIGRATOR.run(&db).await.unwrap();
}
