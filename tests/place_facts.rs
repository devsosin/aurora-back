//! What is known about places today, as aurora-collector loads it.

mod common;

use axum::http::StatusCode;
use serde_json::{json, Value};
use sqlx::{
    migrate::Migrator,
    postgres::{PgConnectOptions, PgPoolOptions},
    PgPool,
};

use common::{app, get_json, post_json, test_config};

const PLACE_FACT: i64 = 18;
/// Today where the visitors are, as SQL
const TODAY: &str = "(now() AT TIME ZONE 'Asia/Seoul')::date";
/// Places of the seed that the tests close, pause and open in part
const CLOSED: i32 = 1;
const PAUSED: i32 = 2;
const PARTIAL: i32 = 3;

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn run(db: &PgPool, sql: &str) {
    sqlx::raw_sql(sql).execute(db).await.unwrap();
}

/// 교토 has sights 1 to `count`, all named by ten authors, and sights 31 and 32, named by one.
/// Two of the ten say that 1, 2 and 31 are best in spring.
async fn seed(db: &PgPool, count: i32) {
    run(
        db,
        &format!(
            "INSERT INTO tb_place (id, name, category, geom)
                 SELECT i, 'Sight ' || i, '관광명소',
                     ST_SetSRID(ST_MakePoint(135.7 + i * 0.001, 35), 4326)
                 FROM generate_series(1, 32) AS i WHERE i <= {count} OR i > 30;
             INSERT INTO tb_article_metadata (id, title, link, city, country, post_type, quality)
                 SELECT i, 'Post', 'https://blog.naver.com/a' || i || '/1', '{{교토}}', '{{일본}}',
                     'course', 90 - i
                 FROM generate_series(0, 9) AS i;
             INSERT INTO tb_mentioned_place (article_id, place_id, sequence, review_context)
                 SELECT a.id, p.id, p.id, 'review ' || p.id
                 FROM tb_article_metadata a, tb_place p WHERE p.id <= 30 OR a.id = 0;
             INSERT INTO tb_season_label (id, place_id, season, what, line, batch_id, decided_by)
                 SELECT id, id, '봄', '벚꽃', 'cherry', 's', 'test'
                 FROM tb_place WHERE id IN (1, 2, 31);
             INSERT INTO tb_season_evidence (label_id, article_id, line)
                 SELECT l.id, a, 'cherry' FROM tb_season_label l, generate_series(0, 1) AS a"
        ),
    )
    .await;
}

/// A fact of batch "b" about a place, with these days as SQL.
async fn fact(db: &PgPool, place: i32, kind: &str, starts: &str, ends: &str) {
    run(
        db,
        &format!(
            "INSERT INTO tb_place_fact (place_id, kind, text, starts_on, ends_on, source_url,
                 source_label, source_kind, checked_on, recheck_on, batch_id, decided_by)
             VALUES ({place}, '{kind}', '{kind} {place}', {starts}, {ends},
                 'https://example.com/{place}', '휴관을 알린 기사 보기', 'press', '2026-12-27',
                 '2027-03-27', 'b', 'test')"
        ),
    )
    .await;
}

async fn get(db: &PgPool, uri: &str) -> Value {
    let (status, body) = get_json(app(db.clone(), test_config()), &encode(uri), None).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// Percent-encodes what is not ASCII.
fn encode(uri: &str) -> String {
    let encoded = uri.bytes().map(|byte| match byte {
        b' ' | 0x80.. => format!("%{byte:02X}"),
        _ => char::from(byte).to_string(),
    });
    encoded.collect()
}

async fn picks(db: &PgPool, query: &str) -> Value {
    get(db, &format!("/v1/cities/교토/picks?{query}")).await
}

/// Pins between two longitudes. More than two degrees apart, they are clusters.
async fn pins(db: &PgPool, west: f64, east: f64) -> Value {
    let bounds = json!({"bounds": {"north": 36.0, "south": 34.5, "west": west, "east": east}});
    let (status, body) = post_json(app(db.clone(), test_config()), "/v1/map/places", bounds).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn ids(places: &Value) -> Vec<i64> {
    let places = places.as_array().unwrap().iter();
    places.map(|p| p["id"].as_i64().unwrap()).collect()
}

fn find(places: &Value, id: i32) -> &Value {
    let mut places = places.as_array().unwrap().iter();
    places.find(|p| p["id"] == id).unwrap()
}

async fn kinds(db: &PgPool, id: i32) -> Vec<String> {
    let body = get(db, &format!("/v1/places/{id}")).await;
    let facts = body["facts"].as_array().unwrap().iter();
    facts
        .map(|f| f["kind"].as_str().unwrap().to_owned())
        .collect()
}

/// Everything that shows places, for a visitor.
async fn everything(db: &PgPool) -> Vec<Value> {
    let mut all = vec![pins(db, 135.0, 136.5).await, pins(db, 130.0, 140.0).await];
    for uri in [
        "/v1/cities",
        "/v1/cities/교토/picks",
        "/v1/cities/교토/picks?page=1",
        "/v1/cities/교토/picks?view=first",
        "/v1/cities/교토/picks?themes=관광/명소",
        "/v1/cities/교토/routes",
        "/v1/places/search?name=sight",
        "/v1/places/1",
        "/v1/articles/0",
        "/v1/articles/0/route",
    ] {
        all.push(get(db, uri).await);
    }
    all
}

#[sqlx::test(migrations = "./migrations")]
async fn a_place_shows_its_facts_of_today(db: PgPool) {
    seed(&db, 9).await;
    assert_eq!(get(&db, "/v1/places/2").await["facts"], json!([]));

    fact(&db, 2, "booking", "NULL", "NULL").await;
    fact(&db, 2, "paused", "'2026-01-02'", "'2099-02-03'").await;
    let paused = json!({
        "kind": "paused",
        "text": "paused 2",
        "startsOn": "2026-01-02",
        "endsOn": "2099-02-03",
        "sourceUrl": "https://example.com/2",
        "sourceLabel": "휴관을 알린 기사 보기",
        "checkedOn": "2026-12-27",
    });
    let facts = get(&db, "/v1/places/2").await["facts"].clone();
    assert_eq!(facts[0], paused, "what stands in the way of a visit first");
    assert_eq!(facts[1]["kind"], "booking");
    assert_eq!(facts[1]["startsOn"], Value::Null);
    assert_eq!(facts[1]["endsOn"], Value::Null);
    assert_eq!(facts.as_array().unwrap().len(), 2);
}

/// The server runs in UTC. In one of these zones it is another day than in Korea at any time.
#[sqlx::test(migrations = "./migrations")]
async fn a_fact_counts_from_its_first_to_its_last_day_in_korea(
    pool: PgPoolOptions,
    connect: PgConnectOptions,
) {
    let mut is_seeded = false;
    for zone in ["Pacific/Kiritimati", "Pacific/Pago_Pago"] {
        let pool = pool.clone().after_connect(move |connection, _| {
            Box::pin(async move {
                let set = format!("SET TIME ZONE '{zone}'");
                sqlx::query(&set).execute(connection).await.map(|_| ())
            })
        });
        let db = pool.connect_with(connect.clone()).await.unwrap();
        if !is_seeded {
            seed(&db, 9).await;
            let day = |offset: i32| format!("{TODAY} + ({offset})");
            fact(&db, 1, "paused", "NULL", &day(0)).await;
            fact(&db, 2, "paused", &day(0), "NULL").await;
            fact(&db, 3, "paused", &day(-9), &day(-1)).await;
            fact(&db, 4, "paused", &day(1), &day(9)).await;
            // Closed until yesterday, open in part from today.
            fact(&db, 5, "paused", "NULL", &day(-1)).await;
            fact(&db, 5, "partial", &day(0), "NULL").await;
            is_seeded = true;
        }
        for (id, expected) in [
            (1, vec!["paused"]),
            (2, vec!["paused"]),
            (3, vec![]),
            (4, vec![]),
            (5, vec!["partial"]),
        ] {
            assert_eq!(kinds(&db, id).await, expected, "place {id} in {zone}");
        }
        let places = &picks(&db, "").await["places"];
        assert_eq!(find(places, 5)["status"]["kind"], "partial");
        assert_eq!(find(places, 4)["status"], Value::Null);
        db.close().await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn lists_show_what_is_closed_for_a_time_or_in_part(db: PgPool) {
    seed(&db, 9).await;
    fact(&db, PAUSED, "paused", "NULL", "'2099-02-03'").await;
    fact(&db, PARTIAL, "partial", "NULL", "NULL").await;
    fact(&db, 31, "paused", "NULL", "NULL").await;
    // Not reasons to stay away.
    for (place, kind) in [(4, "open"), (5, "hours"), (6, "fee"), (7, "booking")] {
        fact(&db, place, kind, "NULL", "NULL").await;
    }
    let paused = json!({"kind": "paused", "text": "paused 2", "endsOn": "2099-02-03"});
    let partial = json!({"kind": "partial", "text": "partial 3", "endsOn": null});

    let top = picks(&db, "").await;
    let near = pins(&db, 135.0, 136.5).await;
    let found = get(&db, "/v1/places/search?name=sight").await;
    for places in [
        &top["places"],
        &picks(&db, "view=first").await["places"],
        &near,
        &found,
    ] {
        assert_eq!(find(places, PAUSED)["status"], paused);
        assert_eq!(find(places, PARTIAL)["status"], partial);
        for id in 4..=9 {
            let place = find(places, id).as_object().unwrap();
            assert_eq!(place.get("status"), Some(&Value::Null), "place {id}");
        }
    }
    let spring = &top["seasonal"][0]["places"];
    assert_eq!(find(spring, PAUSED)["status"], paused);
    let more = picks(&db, "page=1").await;
    assert_eq!(find(&more["places"], 31)["status"]["kind"], "paused");

    // One place in the area is no cluster. Several have no status in common.
    run(
        &db,
        "UPDATE tb_place SET geom = ST_Translate(geom, 5, 0) WHERE id = 2",
    )
    .await;
    let clusters = pins(&db, 130.0, 145.0).await;
    let clusters = clusters.as_array().unwrap();
    assert_eq!(clusters.len(), 2);
    assert_eq!(clusters[0]["status"], Value::Null);
    assert_eq!(clusters[1]["status"], paused);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_closed_place_leaves_the_lists_and_can_still_be_found(db: PgPool) {
    seed(&db, 9).await;
    let before = everything(&db).await;
    let counts = |cities: &Value| {
        (
            cities[0]["placeCount"].clone(),
            cities[0]["views"][0]["placeCount"].clone(),
        )
    };
    let cities = get(&db, "/v1/cities").await;
    assert_eq!(counts(&cities), (json!(11), json!(9)));

    fact(&db, CLOSED, "closed", "NULL", "NULL").await;
    fact(&db, 32, "closed", "NULL", "NULL").await;
    let top = picks(&db, "").await;
    assert_eq!(ids(&top["places"]), [2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(top["view"]["placeCount"], 8);
    assert_eq!(top["total"], 9);
    assert_eq!(top["hasMore"], true);
    assert_eq!(ids(&top["seasonal"][0]["places"]), [2, 31]);
    let more = picks(&db, "page=1").await;
    assert_eq!(ids(&more["places"]), [31]);
    assert_eq!(more["hasMore"], false);
    let themed = picks(&db, "themes=관광/명소").await;
    assert_eq!(ids(&themed["places"]), [2, 3, 4, 5, 6, 7, 8, 9]);
    let theme = &themed["themes"];
    assert!(theme
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["placeCount"] != 9));
    assert_eq!(
        ids(&pins(&db, 135.0, 136.5).await),
        [2, 3, 4, 5, 6, 7, 8, 9, 31]
    );
    assert_eq!(pins(&db, 130.0, 140.0).await[0]["count"], 9);
    let cities = get(&db, "/v1/cities").await;
    assert_eq!(counts(&cities), (json!(9), json!(8)));

    // The search has it after places that match worse or that fewer articles name.
    let found = get(&db, "/v1/places/search?name=sight 1").await;
    assert_eq!(ids(&found), [31, 1]);
    assert_eq!(found[1]["status"]["kind"], "closed");
    let found = get(&db, "/v1/places/search?name=sight").await;
    assert_eq!(ids(&found), [2, 3, 4, 5, 6, 7, 8, 9, 31, 1, 32]);
    // The place itself has all it had.
    let mut detail = get(&db, "/v1/places/1").await;
    assert_eq!(detail["facts"][0]["kind"], "closed");
    detail["facts"] = json!([]);
    assert_eq!(detail, before[9]);
    // And routes still go there.
    let after = everything(&db).await;
    for same in [7, 10, 11] {
        assert_eq!(after[same], before[same]);
    }

    run(&db, "UPDATE tb_place_fact SET undone_at = NOW()").await;
    assert_eq!(everything(&db).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_closed_place_stays_saved(db: PgPool) {
    seed(&db, 9).await;
    let user = json!({
        "email": "user@example.com",
        "nickname": "tester",
        "password": "password123",
        "passwordConfirm": "password123",
    });
    let app = app(db.clone(), test_config());
    post_json(app.clone(), "/v1/auth/signup", user.clone()).await;
    let (_, login) = post_json(app.clone(), "/v1/auth/login", user).await;
    let token = login["accessToken"].as_str();
    run(
        &db,
        "INSERT INTO tb_bookmark (user_id, bookmark_type, place_id)
             SELECT id, 'PLACE', 1 FROM tb_user",
    )
    .await;
    let (_, before) = get_json(app.clone(), "/v1/bookmarks", token).await;
    assert_eq!(before["bookmarks"][0]["place"]["id"], CLOSED);
    fact(&db, CLOSED, "closed", "NULL", "NULL").await;
    let (_, after) = get_json(app, "/v1/bookmarks", token).await;
    assert_eq!(after, before);
}

/// Eight places are just enough for a city, and seven for a chosen list with one facility.
#[sqlx::test(migrations = "./migrations")]
async fn a_city_does_not_disappear_when_places_close(db: PgPool) {
    seed(&db, 8).await;
    run(
        &db,
        "UPDATE tb_place SET name = '삿포로 약국', category = '쇼핑몰' WHERE id = 8",
    )
    .await;
    let city = get(&db, "/v1/cities").await[0].clone();
    assert_eq!(city["views"][0]["placeCount"], 7);

    fact(&db, CLOSED, "closed", "NULL", "NULL").await;
    fact(&db, 2, "closed", "NULL", "NULL").await;
    let after = get(&db, "/v1/cities").await;
    assert_eq!(after[0]["city"], "교토");
    let open = |city: &Value| -> Vec<Value> {
        let views = city["views"].as_array().unwrap().iter();
        views.map(|v| v["open"].clone()).collect()
    };
    assert_eq!(open(&after[0]), open(&city));
    assert_eq!(after[0]["views"][0]["placeCount"], 5);
    let top = picks(&db, "").await;
    assert_eq!(top["view"]["open"], true);
    assert_eq!(ids(&top["places"]), [3, 4, 5, 6, 7]);
    // The label of place 31 needed another labelled place to be shown, and still has it.
    assert_eq!(ids(&top["seasonal"][0]["places"]), [31]);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_merged_place_brings_its_facts(db: PgPool) {
    seed(&db, 9).await;
    fact(&db, 5, "closed", "NULL", "NULL").await;
    fact(&db, 4, "partial", "NULL", "NULL").await;
    fact(&db, 4, "fee", "NULL", "NULL").await;
    run(&db, "INSERT INTO tb_place_redirect VALUES (5, 4)").await;
    for id in [4, 5] {
        assert_eq!(kinds(&db, id).await, ["closed", "partial", "fee"]);
    }
    assert!(!ids(&picks(&db, "").await["places"]).contains(&4));
    let found = get(&db, "/v1/places/search?name=sight 4").await;
    assert_eq!(found[0]["status"]["text"], "closed 5");

    run(&db, "DELETE FROM tb_place_redirect").await;
    assert_eq!(kinds(&db, 4).await, ["partial", "fee"]);
    let places = &picks(&db, "").await["places"];
    assert_eq!(find(places, 4)["status"]["kind"], "partial");
    assert!(!ids(places).contains(&5));
}

#[sqlx::test(migrations = "./migrations")]
async fn a_new_fact_replaces_the_old_one_and_can_be_undone(db: PgPool) {
    seed(&db, 9).await;
    fact(&db, 1, "closed", "NULL", "NULL").await;
    run(
        &db,
        "UPDATE tb_place_fact SET replaced_batch_id = 'c' WHERE place_id = 1;
         INSERT INTO tb_place_fact (place_id, kind, text, source_url, source_label, source_kind,
             checked_on, recheck_on, batch_id, decided_by)
         VALUES (1, 'open', 'again', 'https://example.com', 'x', 'official', '2026-12-28',
             '2027-12-28', 'c', 'test')",
    )
    .await;
    assert_eq!(kinds(&db, 1).await, ["open"]);
    assert!(ids(&picks(&db, "").await["places"]).contains(&1));

    run(
        &db,
        "UPDATE tb_place_fact SET undone_at = NOW() WHERE batch_id = 'c';
         UPDATE tb_place_fact SET replaced_batch_id = NULL WHERE replaced_batch_id = 'c'",
    )
    .await;
    assert_eq!(kinds(&db, 1).await, ["closed"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn the_table_takes_known_values_only(db: PgPool) {
    seed(&db, 9).await;
    let insert = |place: i32, kind: &str, text: &str, days: &str, url: &str, source: &str| {
        format!(
            "INSERT INTO tb_place_fact (place_id, kind, text, starts_on, ends_on, source_url,
                 source_label, source_kind, checked_on, recheck_on, batch_id, decided_by)
             VALUES ({place}, '{kind}', '{text}', {days}, '{url}', 'x', '{source}', '2026-12-27',
                 '2027-03-27', 'b', 'test')"
        )
    };
    let (none, url) = ("NULL, NULL", "https://example.com");
    run(&db, &insert(1, "paused", "x", none, url, "press")).await;
    // Another period of the same kind.
    run(
        &db,
        &insert(1, "paused", "x", "'2027-05-01', NULL", url, "press"),
    )
    .await;
    for refused in [
        insert(1, "paused", "again", none, url, "press"),
        insert(2, "moved", "x", none, url, "press"),
        insert(2, "paused", " ", none, url, "press"),
        insert(2, "paused", "x", "'2027-05-02', '2027-05-01'", url, "press"),
        insert(2, "paused", "x", none, "javascript:alert(1)", "press"),
        insert(2, "paused", "x", none, url, "blog"),
        insert(99, "paused", "x", none, url, "press"),
    ] {
        assert!(
            sqlx::query(&refused).execute(&db).await.is_err(),
            "{refused}"
        );
    }

    // A manual rollback deletes the row in `_sqlx_migrations`; upgrading again must not fail.
    let forget = format!("DELETE FROM _sqlx_migrations WHERE version = {PLACE_FACT}");
    run(&db, &forget).await;
    MIGRATOR.run(&db).await.unwrap();
}
