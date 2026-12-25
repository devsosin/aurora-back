//! Places merged with `tb_place_redirect`, and places found by their other names.

mod common;

use axum::http::StatusCode;
use serde_json::{json, Value};
use sqlx::PgPool;

use common::{app, get_json, post_json, test_config};

/// Places 1 and 2 are one tower in Taipei, 3 is a noodle shop there, 4 is a tower in Osaka.
/// Articles: 1 visits only place 1; 2 visits only place 2; 3 visits 1, 2, 1, 3, 3; 4 visits 4.
/// No article text has the name of a place, except that article 4 says "tower".
async fn seed(db: &PgPool) {
    for sql in [
        "INSERT INTO tb_article_metadata (id, title, link, quality, city) VALUES
            (1, 'first day',   'https://example.com/1', 0.9, '{타이베이}'),
            (2, 'second day',  'https://example.com/2', 0.8, '{타이베이}'),
            (3, 'both',        'https://example.com/3', 0.7, '{타이베이}'),
            (4, 'osaka tower', 'https://example.com/4', 0.6, '{오사카}')",
        "INSERT INTO tb_place (id, google_place_id, name, category, geom) VALUES
            (1, 'g1', '타이베이 101 빌딩 전망대', '관광명소',
                ST_SetSRID(ST_MakePoint(121.56, 25.03), 4326)),
            (2, 'g2', '대만 101타워', '관광명소',
                ST_SetSRID(ST_MakePoint(121.57, 25.04), 4326)),
            (3, 'g3', '아종면선', '맛집', ST_SetSRID(ST_MakePoint(121.50, 25.04), 4326)),
            (4, 'g4', '쓰텐카쿠(통천각)', '관광명소',
                ST_SetSRID(ST_MakePoint(135.50, 34.65), 4326))",
        "INSERT INTO tb_mentioned_place (id, article_id, place_id, sequence, review_context) VALUES
            (1, 1, 1, 1, 'view'),
            (2, 2, 2, 1, 'night view'),
            (3, 3, 1, 1, NULL),
            (4, 3, 2, 2, 'lift'),
            (5, 3, 1, 3, 'again'),
            (6, 3, 3, 4, 'noodles'),
            (7, 3, 3, 5, 'more noodles'),
            (8, 4, 4, 1, 'old town')",
        "INSERT INTO tb_place_alias (place_id, name, source) VALUES
            (1, '101 전망대', 'operator'),
            (2, 'Taipei 101', 'operator'),
            (3, '이종면선', 'operator')",
    ] {
        sqlx::query(sql).execute(db).await.unwrap();
    }
}

/// Place 2 becomes place 1.
async fn merge(db: &PgPool) {
    sqlx::query("INSERT INTO tb_place_redirect VALUES (2, 1)")
        .execute(db)
        .await
        .unwrap();
}

async fn undo(db: &PgPool) {
    sqlx::query("DELETE FROM tb_place_redirect")
        .execute(db)
        .await
        .unwrap();
}

async fn get(db: &PgPool, uri: &str, token: Option<&str>) -> Value {
    let (status, body) = get_json(app(db.clone(), test_config()), uri, token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

async fn post(db: &PgPool, uri: &str, body: Value) -> Value {
    let (status, body) = post_json(app(db.clone(), test_config()), uri, body).await;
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

/// Percent-encodes everything, so names can go in a query string.
fn encode(text: &str) -> String {
    text.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

async fn articles(db: &PgPool, keyword: &str) -> Vec<i64> {
    let body = json!({ "filters": { "keyword": keyword } });
    let found = post(db, "/v1/articles/search", body).await;
    let ids = ints(&found["articles"], "/id");
    assert_eq!(found["total"], ids.len(), "{keyword}");
    ids
}

/// ID and matched alias of the places found.
async fn places(db: &PgPool, name: &str, city: Option<&str>) -> Vec<(i64, Option<String>)> {
    let mut uri = format!("/v1/places/search?name={}", encode(name));
    if let Some(city) = city {
        uri += &format!("&city={}", encode(city));
    }
    let found = get(db, &uri, None).await;
    let found = found.as_array().unwrap().iter();
    found
        .map(|place| {
            (
                place["id"].as_i64().unwrap(),
                place["matchedAlias"].as_str().map(str::to_owned),
            )
        })
        .collect()
}

async fn log_in(db: &PgPool) -> String {
    let user = json!({
        "email": "user@example.com",
        "nickname": "tester",
        "password": "password123",
        "passwordConfirm": "password123",
    });
    let app = app(db.clone(), test_config());
    let (status, _) = post_json(app.clone(), "/v1/auth/signup", user.clone()).await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, login) = post_json(app, "/v1/auth/login", user).await;
    login["accessToken"].as_str().unwrap().to_owned()
}

/// Every read that shows places, for a logged-in user.
async fn everything(db: &PgPool, token: &str) -> Vec<Value> {
    let mut all = Vec::new();
    for uri in [
        "/v1/articles/1",
        "/v1/articles/2",
        "/v1/articles/3",
        "/v1/articles/3/route",
        "/v1/places/1/mentions",
        "/v1/places/2/mentions",
        "/v1/places/search?name=101",
        "/v1/bookmarks",
    ] {
        all.push(get(db, uri, Some(token)).await);
    }
    let taipei = json!({ "north": 26.0, "south": 25.0, "east": 122.0, "west": 121.0 });
    let asia = json!({ "north": 50.0, "south": 0.0, "east": 150.0, "west": 100.0 });
    for bounds in [taipei, asia] {
        all.push(post(db, "/v1/map/places", json!({ "bounds": bounds })).await);
        all.push(post(db, "/v1/articles/search", json!({ "bounds": bounds })).await);
    }
    all
}

#[sqlx::test(migrations = "./migrations")]
async fn every_name_finds_the_articles_of_a_merged_place(db: PgPool) {
    seed(&db).await;
    assert_eq!(articles(&db, "대만 101타워").await, [2, 3]);
    assert_eq!(articles(&db, "101 전망대").await, [1, 3]);

    merge(&db).await;

    for name in [
        "타이베이 101 빌딩 전망대",
        "타이베이101빌딩전망대",
        "101 전망대",
        "101전망대",
        "대만 101타워",
        "대만101 타워",
        "Taipei 101",
        "TAIPEI-101",
    ] {
        assert_eq!(articles(&db, name).await, [1, 2, 3], "{name}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn an_article_is_found_by_the_old_and_new_name_of_a_place(db: PgPool) {
    seed(&db).await;
    assert_eq!(articles(&db, "아종면선").await, [3]);
    assert_eq!(articles(&db, "이종면선").await, [3]);
    for name in ["쓰텐카쿠", "통천각", "쓰텐카쿠(통천각)"] {
        assert_eq!(articles(&db, name).await, [4], "{name}");
    }
}

/// A word that is only a part of place names finds what it found before: texts with that word.
#[sqlx::test(migrations = "./migrations")]
async fn a_part_of_a_place_name_adds_no_articles(db: PgPool) {
    seed(&db).await;
    merge(&db).await;
    assert_eq!(articles(&db, "tower").await, [4]);
    for word in ["전망대", "타이베이", "101", "", " ", "()", "%"] {
        assert_eq!(articles(&db, word).await, [0; 0], "{word:?}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn place_search_returns_the_kept_place_and_the_alias(db: PgPool) {
    seed(&db).await;
    merge(&db).await;
    for (name, alias) in [
        ("타이베이 101 빌딩 전망대", None),
        ("타이베이 101 전망대", None),
        ("타이베이101", None),
        ("101 전망대", Some("101 전망대")),
        ("대만 101", Some("대만 101타워")),
        ("taipei", Some("Taipei 101")),
    ] {
        let expected = [(1, alias.map(str::to_owned))];
        assert_eq!(places(&db, name, None).await, expected, "{name}");
    }
    let noodles = [(3, Some("이종면선".to_owned()))];
    assert_eq!(places(&db, "이종 면선", None).await, noodles);
    assert_eq!(places(&db, "통천각", None).await, [(4, None)]);
    for nothing in ["()", "%", "타이베이 통천각"] {
        assert_eq!(places(&db, nothing, None).await, [], "{nothing}");
    }

    // The city counts for the kept place also when only the merged one has the articles.
    sqlx::query("DELETE FROM tb_mentioned_place WHERE place_id = 1")
        .execute(&db)
        .await
        .unwrap();
    let ids = |found: Vec<(i64, _)>| found.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    assert_eq!(ids(places(&db, "101", Some("타이베이")).await), [1]);
    assert_eq!(ids(places(&db, "101", Some("오사카")).await), [0; 0]);
}

#[sqlx::test(migrations = "./migrations")]
async fn place_search_ranks_whole_names_then_beginnings(db: PgPool) {
    seed(&db).await;
    sqlx::query(
        "INSERT INTO tb_place (id, google_place_id, name, category, geom)
         SELECT v.id, 'g' || v.id, v.name, '관광명소', ST_SetSRID(ST_MakePoint(135.5, 34.6), 4326)
         FROM (VALUES (5, '통천각 앞 가게'), (6, '신 통천각'), (7, 'Ａ [통천각] B')) AS v(id, name)",
    )
    .execute(&db)
    .await
    .unwrap();
    let ids = |found: Vec<(i64, _)>| found.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    // 4 has the most links of the two whole names; 5 begins with it.
    assert_eq!(ids(places(&db, "통천각", None).await), [4, 7, 5, 6]);
    // A whole name without what is in brackets.
    assert_eq!(ids(places(&db, "a b", None).await), [7]);
    assert_eq!(ids(places(&db, "가게 통천", None).await), [5]);

    // The stored name follows a rename.
    sqlx::query("UPDATE tb_place SET name = 'New Name' WHERE id = 5")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(ids(places(&db, "newname", None).await), [5]);
}

#[sqlx::test(migrations = "./migrations")]
async fn place_search_needs_a_name(db: PgPool) {
    for name in [" ".to_owned(), "x".repeat(256)] {
        let uri = format!("/v1/places/search?name={}", encode(&name));
        let (status, _) = get_json(app(db.clone(), test_config()), &uri, None).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn articles_show_the_kept_place_once_in_a_row(db: PgPool) {
    seed(&db).await;
    merge(&db).await;

    let article = get(&db, "/v1/articles/2", None).await;
    assert_eq!(article["placeTimeline"][0]["place"]["id"], 1);
    assert_eq!(
        article["placeTimeline"][0]["place"]["name"],
        "타이베이 101 빌딩 전망대"
    );

    // Stored as 1, 2, 1, 3, 3. The noodle shop was linked twice on purpose or not: not our call.
    let timeline = &get(&db, "/v1/articles/3", None).await["placeTimeline"];
    assert_eq!(ints(timeline, "/place/id"), [1, 3, 3]);
    assert_eq!(ints(timeline, "/order"), [1, 4, 5]);
    // The first row had no text, so the next one's is not lost.
    assert_eq!(timeline[0]["reviewContext"], "lift");
    let route = &get(&db, "/v1/articles/3/route", None).await["route"];
    assert_eq!(ints(route, "/placeId"), [1, 3, 3]);
    assert_eq!(ints(route, "/sequence"), [1, 4, 5]);
}

#[sqlx::test(migrations = "./migrations")]
async fn old_and_new_id_show_the_same_mentions(db: PgPool) {
    seed(&db).await;
    let uri = |id: i32| format!("/v1/places/{id}/mentions");
    assert_eq!(ints(&get(&db, &uri(2), None).await, "/articleId"), [2, 3]);
    merge(&db).await;
    for id in [1, 2] {
        let rows = get(&db, &uri(id), None).await;
        assert_eq!(ints(&rows, "/articleId"), [1, 2, 3, 3, 3], "place {id}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn the_map_has_one_pin(db: PgPool) {
    seed(&db).await;
    merge(&db).await;
    let taipei = json!({ "north": 26.0, "south": 25.0, "east": 122.0, "west": 121.0 });
    let pins = post(&db, "/v1/map/places", json!({ "bounds": taipei })).await;
    assert_eq!(ints(&pins, "/id"), [1, 3]);
    let asia = json!({ "north": 50.0, "south": 0.0, "east": 150.0, "west": 100.0 });
    let clusters = post(&db, "/v1/map/places", json!({ "bounds": asia })).await;
    assert_eq!(ints(&clusters, "/count").iter().sum::<i64>(), 3);

    // Only the place that was merged is here: its articles are at the kept pin now.
    let old_spot = json!({ "north": 25.045, "south": 25.035, "east": 121.575, "west": 121.565 });
    let found = post(&db, "/v1/articles/search", json!({ "bounds": old_spot })).await;
    assert_eq!(found["total"], 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn bookmarks_follow_the_merge(db: PgPool) {
    seed(&db).await;
    let access_token = log_in(&db).await;
    let token = Some(access_token.as_str());
    let bookmark = |id: i64, place_id: i32| {
        sqlx::query(
            "INSERT INTO tb_bookmark (id, user_id, bookmark_type, place_id, created_at)
             SELECT $1, id, 'PLACE', $2, TIMESTAMPTZ '2026-01-01' + $1 * INTERVAL '1 day'
             FROM tb_user",
        )
        .bind(id)
        .bind(place_id)
        .execute(&db)
    };
    bookmark(100, 2).await.unwrap();
    merge(&db).await;

    let list = get(&db, "/v1/bookmarks", token).await;
    assert_eq!(list["bookmarks"][0]["place"]["id"], 1);
    assert_eq!(list["bookmarks"][0]["targetId"], 1);
    let map = json!({ "bounds": { "north": 26.0, "south": 25.0, "east": 122.0, "west": 121.0 } });
    let request = axum::http::Request::post("/v1/map/places")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {access_token}"))
        .body(axum::body::Body::from(map.to_string()))
        .unwrap();
    let response = common::send(app(db.clone(), test_config()), request).await;
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let pins: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(pins[0]["id"], 1);
    assert_eq!(pins[0]["isBookmarked"], true);
    assert_eq!(pins[1]["isBookmarked"], false);

    // Both places bookmarked: one entry, and it does not come back after it is deleted.
    bookmark(101, 1).await.unwrap();
    bookmark(102, 3).await.unwrap();
    let list = get(&db, "/v1/bookmarks", token).await;
    assert_eq!(list["total"], 2);
    assert_eq!(ints(&list["bookmarks"], "/id"), [102, 101]);
    let user_id: i64 = sqlx::query_scalar("SELECT id FROM tb_user")
        .fetch_one(&db)
        .await
        .unwrap();
    backend::services::bookmark::delete_bookmark(&db, user_id, 101)
        .await
        .unwrap();
    let list = get(&db, "/v1/bookmarks", token).await;
    assert_eq!(ints(&list["bookmarks"], "/id"), [102]);
}

/// Without a merge two bookmarks of one place stay two, and deleting one leaves the other.
#[sqlx::test(migrations = "./migrations")]
async fn bookmarks_without_a_merge_are_as_before(db: PgPool) {
    seed(&db).await;
    let token = log_in(&db).await;
    sqlx::query(
        "INSERT INTO tb_bookmark (id, user_id, bookmark_type, place_id)
         SELECT b.id, u.id, 'PLACE', b.place_id
         FROM tb_user u, (VALUES (100, 1), (101, 1), (102, 2)) AS b(id, place_id)",
    )
    .execute(&db)
    .await
    .unwrap();
    let total = |list: Value| list["total"].as_i64().unwrap();
    assert_eq!(total(get(&db, "/v1/bookmarks", Some(&token)).await), 3);
    let user_id: i64 = sqlx::query_scalar("SELECT id FROM tb_user")
        .fetch_one(&db)
        .await
        .unwrap();
    backend::services::bookmark::delete_bookmark(&db, user_id, 100)
        .await
        .unwrap();
    assert_eq!(total(get(&db, "/v1/bookmarks", Some(&token)).await), 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn undo_restores_every_read(db: PgPool) {
    seed(&db).await;
    let token = log_in(&db).await;
    sqlx::query(
        "INSERT INTO tb_bookmark (user_id, bookmark_type, place_id)
         SELECT u.id, 'PLACE', p.id FROM tb_user u, tb_place p",
    )
    .execute(&db)
    .await
    .unwrap();
    let before = everything(&db, &token).await;

    merge(&db).await;
    let merged = everything(&db, &token).await;
    for (before, merged) in before.iter().zip(&merged) {
        // The searches by area have the same articles; everything else shows the merge.
        if before.get("articles").is_none() && before["id"] != 1 {
            assert_ne!(before, merged);
        }
    }

    undo(&db).await;
    assert_eq!(everything(&db, &token).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn the_tables_refuse_what_makes_no_sense(db: PgPool) {
    seed(&db).await;
    merge(&db).await;
    for rejected in [
        "INSERT INTO tb_place_redirect VALUES (3, 3)",
        "INSERT INTO tb_place_redirect VALUES (2, 3)",
        "INSERT INTO tb_place_redirect VALUES (3, 99)",
        // A merged place holds bookmarks and links: it must never go.
        "DELETE FROM tb_place WHERE id = 2",
        "INSERT INTO tb_place_alias (place_id, name, source) VALUES (3, '이종 면선', 'operator')",
        "INSERT INTO tb_place_alias (place_id, name, source) VALUES (3, '()', 'operator')",
    ] {
        let result = sqlx::query(rejected).execute(&db).await;
        assert!(result.is_err(), "accepted: {rejected}");
    }
}

/// A manual rollback deletes the row in `_sqlx_migrations`; upgrading again must not fail.
#[sqlx::test(migrations = "./migrations")]
async fn migration_can_be_applied_again(db: PgPool) {
    seed(&db).await;
    merge(&db).await;
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version IN (12, 13)")
        .execute(&db)
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    assert_eq!(articles(&db, "이종면선").await, [3]);
}
