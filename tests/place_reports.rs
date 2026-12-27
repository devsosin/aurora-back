//! What visitors say about the information of a place.

mod common;

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use serde_json::{json, Value};
use sqlx::{migrate::Migrator, PgPool};

use common::{app, get_json, post_json, send, test_config};

const PLACE_REPORT: i64 = 19;

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn run(db: &PgPool, sql: &str) {
    sqlx::raw_sql(sql).execute(db).await.unwrap();
}

async fn seed(db: &PgPool) {
    run(
        db,
        "INSERT INTO tb_place (id, name, category, geom)
             SELECT i, 'Place ' || i, '관광명소', ST_SetSRID(ST_MakePoint(135.7, 35), 4326)
             FROM generate_series(1, 5) AS i",
    )
    .await;
}

async fn report(db: &PgPool, place: &str, body: Value) -> StatusCode {
    let uri = format!("/v1/places/{place}/reports");
    let (status, body) = post_json(app(db.clone(), test_config()), &uri, body).await;
    match status {
        StatusCode::NO_CONTENT => assert_eq!(body, Value::Null),
        _ => assert!(body["message"].is_string() && body["error_code"].is_string()),
    }
    status
}

/// Reports made this many days after 2026-12-20.
async fn reports_on(db: &PgPool, place: i32, answer: &str, day: i32, count: i32) {
    run(
        db,
        &format!(
            "INSERT INTO tb_place_report VALUES
                 ({place}, '{answer}', DATE '2026-12-20' + {day}, {count})"
        ),
    )
    .await;
}

/// A check of this place that many days after 2026-12-20.
async fn check(db: &PgPool, place: i32, kind: &str, day: i32, batch: &str) {
    run(
        db,
        &format!(
            "INSERT INTO tb_place_fact (place_id, kind, text, source_url, source_label, source_kind,
                 checked_on, recheck_on, batch_id, decided_by)
             VALUES ({place}, '{kind}', 'x', 'https://example.com', 'x', 'official',
                 DATE '2026-12-20' + {day}, '2027-12-20', '{batch}', 'test')"
        ),
    )
    .await;
}

async fn reports(db: &PgPool) -> Value {
    let (status, body) = get_json(app(db.clone(), test_config()), "/v1/reports", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[sqlx::test(migrations = "./migrations")]
async fn answers_are_counted_per_place_and_day(db: PgPool) {
    seed(&db).await;
    assert_eq!(reports(&db).await, json!([]));
    for (place, answer) in [
        ("1", "same"),
        ("2", "closed"),
        ("2", "closed"),
        ("2", "closed"),
        ("2", "open"),
        ("2", "differs"),
    ] {
        let status = report(&db, place, json!({ "answer": answer })).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }
    assert_eq!(
        reports(&db).await,
        json!([
            {"placeId": 2, "same": 0, "closed": 3, "open": 1, "differs": 1},
            {"placeId": 1, "same": 1, "closed": 0, "open": 0, "differs": 0},
        ])
    );

    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tb_place_report
         WHERE reported_on = (now() AT TIME ZONE 'Asia/Seoul')::date",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(rows, 4, "one row per place, answer and day");
    // Nothing else is stored, so nothing can say who it was.
    let columns: Vec<String> = sqlx::query_scalar(
        "SELECT column_name::text FROM information_schema.columns
         WHERE table_name = 'tb_place_report' ORDER BY ordinal_position",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(columns, ["place_id", "answer", "reported_on", "count"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn answers_at_the_same_time_all_count(db: PgPool) {
    seed(&db).await;
    let tasks: Vec<_> = (0..20)
        .map(|_| {
            let db = db.clone();
            tokio::spawn(async move { report(&db, "1", json!({"answer": "closed"})).await })
        })
        .collect();
    for task in tasks {
        assert_eq!(task.await.unwrap(), StatusCode::NO_CONTENT);
    }
    assert_eq!(reports(&db).await[0]["closed"], 20);
}

#[sqlx::test(migrations = "./migrations")]
async fn wrong_requests_store_nothing(db: PgPool) {
    seed(&db).await;
    let same = json!({"answer": "same"});
    assert_eq!(report(&db, "99", same).await, StatusCode::NOT_FOUND);
    for body in [
        json!({"answer": "moved"}),
        json!({"answer": "SAME"}),
        json!({"answer": ""}),
        json!({"answer": null}),
        json!({"answer": 1}),
        json!({}),
        json!("same"),
    ] {
        let status = report(&db, "1", body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }
    for (content_type, body) in [
        ("application/json", "{"),
        ("application/json", ""),
        ("text/plain", r#"{"answer":"same"}"#),
    ] {
        let request = Request::post("/v1/places/1/reports")
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(body))
            .unwrap();
        let response = send(app(db.clone(), test_config()), request).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
    }
    assert_eq!(reports(&db).await, json!([]));
}

#[sqlx::test(migrations = "./migrations")]
async fn a_report_changes_nothing_that_visitors_see(db: PgPool) {
    seed(&db).await;
    let place = || async {
        let app = app(db.clone(), test_config());
        let detail = get_json(app.clone(), "/v1/places/1", None).await;
        let found = get_json(app, "/v1/places/search?name=place", None).await;
        [detail, found]
    };
    let before = place().await;
    reports_on(&db, 1, "closed", 9, 1000).await;
    assert_eq!(place().await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn only_reports_after_the_last_check_count(db: PgPool) {
    seed(&db).await;
    for (day, count) in [(0, 1), (1, 10), (2, 100)] {
        reports_on(&db, 1, "closed", day, count).await;
    }
    let closed = || async { reports(&db).await[0]["closed"].clone() };
    assert_eq!(closed().await, 111, "never checked");
    check(&db, 1, "hours", 0, "a").await;
    assert_eq!(closed().await, 110, "not those of the day of the check");
    check(&db, 1, "open", 1, "b").await;
    assert_eq!(closed().await, 100);

    // A check that a later one replaced was one too.
    run(
        &db,
        "UPDATE tb_place_fact SET replaced_batch_id = 'c' WHERE batch_id = 'b'",
    )
    .await;
    assert_eq!(closed().await, 100);
    run(
        &db,
        "UPDATE tb_place_fact SET undone_at = NOW() WHERE batch_id = 'b'",
    )
    .await;
    assert_eq!(closed().await, 110, "an undone check never was");

    check(&db, 1, "fee", 2, "d").await;
    assert_eq!(reports(&db).await, json!([]));
}

#[sqlx::test(migrations = "./migrations")]
async fn merged_places_have_their_reports_and_checks_together(db: PgPool) {
    seed(&db).await;
    reports_on(&db, 1, "closed", 1, 1).await;
    reports_on(&db, 2, "closed", 1, 2).await;
    reports_on(&db, 2, "same", 3, 4).await;
    run(&db, "INSERT INTO tb_place_redirect VALUES (2, 1)").await;
    let one = |same: i32, closed: i32| json!([{"placeId": 1, "same": same, "closed": closed, "open": 0, "differs": 0}]);
    assert_eq!(reports(&db).await, one(4, 3));
    let status = report(&db, "2", json!({"answer": "same"})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(reports(&db).await, one(5, 3));
    check(&db, 2, "open", 2, "a").await;
    assert_eq!(reports(&db).await, one(5, 0));

    // Each place has its own again.
    run(&db, "DELETE FROM tb_place_redirect").await;
    let places = reports(&db).await;
    assert_eq!(places[0]["placeId"], 2);
    assert_eq!(places[0]["same"], 5);
    assert_eq!(places[1]["placeId"], 1);
    assert_eq!(places[1]["closed"], 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn the_migration_can_run_twice(db: PgPool) {
    // A manual rollback deletes the row in `_sqlx_migrations`; upgrading again must not fail.
    let forget = format!("DELETE FROM _sqlx_migrations WHERE version = {PLACE_REPORT}");
    run(&db, &forget).await;
    MIGRATOR.run(&db).await.unwrap();
}
