//! The best places of a part of the map, in the cities and between them.

mod common;

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use serde_json::Value;
use sqlx::PgPool;

use common::{app, get_json, send, test_config};

const TAIPEI: (f64, f64) = (25.0, 121.5);
/// About 200 km south of Taipei
const VILLAGE: (f64, f64) = (23.2, 121.5);
const TAIPEI_VIEW: &str = "north=25.2&south=24.8&east=121.7&west=121.3";
const VILLAGE_VIEW: &str = "north=23.4&south=23.0&east=121.7&west=121.3";
const ISLAND_VIEW: &str = "north=26&south=22&east=123&west=119";

async fn place(db: &PgPool, id: i32, name: &str, category: &str, (lat, lng): (f64, f64)) {
    sqlx::query(
        "INSERT INTO tb_place (id, name, category, geom)
         VALUES ($1, $2, $3, ST_SetSRID(ST_MakePoint($5, $4), 4326))",
    )
    .bind(id)
    .bind(name)
    .bind(category)
    .bind(lat)
    .bind(lng)
    .execute(db)
    .await
    .unwrap();
}

/// An article about `cities` that names each place once.
async fn article(db: &PgPool, author: &str, cities: &[&str], places: &[i32]) {
    sqlx::query(
        "WITH a AS (
             INSERT INTO tb_article_metadata (title, link, city, country, post_type, companion)
             VALUES ($1, 'https://blog.naver.com/' || $1 || '/' || (random() * 1e9)::int,
                     $2, '{대만}', 'course', '가족(부모님동반)')
             RETURNING id
         )
         INSERT INTO tb_mentioned_place (article_id, place_id, review_context)
         SELECT a.id, place_id, $1 || ' was here' FROM a, unnest($3::int[]) AS place_id",
    )
    .bind(author)
    .bind(cities)
    .bind(places)
    .execute(db)
    .await
    .unwrap();
}

/// Taipei has sights 1 to 9 with 30 down to 22 authors.
async fn seed_city(db: &PgPool) {
    for id in 1..=9 {
        place(db, id, &format!("Sight {id}"), "관광명소", TAIPEI).await;
    }
    for i in 0..30 {
        let places: Vec<i32> = (1..=9).filter(|id| i <= 30 - id).collect();
        article(db, &format!("t{i}"), &["타이베이"], &places).await;
    }
}

/// A village with a sight (20) that two people name, one in an article about both areas.
async fn seed_village(db: &PgPool) {
    place(db, 20, "Lake", "관광명소", VILLAGE).await;
    place(db, 21, "Bridge", "관광명소", VILLAGE).await;
    article(db, "v0", &["마을"], &[20, 21]).await;
    article(db, "v1", &["마을", "타이베이"], &[20, 1]).await;
}

async fn get(db: &PgPool, uri: &str) -> Value {
    let (status, body) = get_json(app(db.clone(), test_config()), &encode(uri), None).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

async fn picks(db: &PgPool, query: &str) -> Value {
    get(db, &format!("/v1/map/picks?{query}")).await
}

/// Percent-encodes what is not ASCII.
fn encode(uri: &str) -> String {
    let encoded = uri.bytes().map(|byte| match byte {
        b' ' | 0x80.. => format!("%{byte:02X}"),
        _ => char::from(byte).to_string(),
    });
    encoded.collect()
}

fn ids(body: &Value) -> Vec<i64> {
    let places = body["places"].as_array().unwrap().iter();
    places.map(|p| p["id"].as_i64().unwrap()).collect()
}

fn find(body: &Value, id: i64) -> &Value {
    let places = body["places"].as_array().unwrap();
    places.iter().find(|p| p["id"] == id).unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn a_view_of_one_city_has_the_places_of_its_list(db: PgPool) {
    seed_city(&db).await;
    seed_village(&db).await;
    let of_city = get(&db, "/v1/cities/타이베이/picks").await;
    let of_map = picks(&db, TAIPEI_VIEW).await;
    assert_eq!(ids(&of_map), (1..=9).collect::<Vec<i64>>());
    assert_eq!(of_map["total"], 9);
    assert_eq!(of_map["hasMore"], false);
    assert_eq!(of_map["center"]["name"], "타이베이");
    assert_eq!(of_map["center"]["city"], "타이베이");

    // The same cards, with the city and the themes on top.
    let places = of_city["places"].as_array().unwrap();
    for (of_city, of_map) in places.iter().zip(of_map["places"].as_array().unwrap()) {
        for (key, value) in of_city.as_object().unwrap() {
            assert_eq!(&of_map[key], value, "{key}");
        }
        assert_eq!(of_map["city"], "타이베이");
        assert_eq!(of_map["region"], Value::Null);
        assert_eq!(of_map["themes"][0], "관광/명소");
    }

    let first = picks(&db, &format!("{TAIPEI_VIEW}&view=first")).await;
    let of_city = get(&db, "/v1/cities/타이베이/picks?view=first").await;
    assert_eq!(ids(&first), ids(&of_city));
}

#[sqlx::test(migrations = "./migrations")]
async fn an_area_without_a_city_has_its_places_and_name(db: PgPool) {
    seed_city(&db).await;
    seed_village(&db).await;
    let body = picks(&db, VILLAGE_VIEW).await;
    // One person is enough for a sight away from the cities.
    assert_eq!(ids(&body), [20, 21]);
    assert_eq!(body["center"]["name"], "마을");
    assert_eq!(body["center"]["city"], Value::Null);
    let lake = find(&body, 20);
    assert_eq!(lake["authorCount"], 2);
    assert_eq!(lake["city"], Value::Null);
    assert_eq!(lake["region"], "마을");
    assert!(lake["reason"]["text"].is_string());
    // Nobody to compare its companions with.
    assert_eq!(lake["companions"][0]["lift"], Value::Null);

    // These views need more people than such an area has, except for the sights of a first visit.
    let first = picks(&db, &format!("{VILLAGE_VIEW}&view=first")).await;
    assert_eq!(ids(&first), [20, 21]);
    let parents = picks(&db, &format!("{VILLAGE_VIEW}&view=parents")).await;
    assert_eq!(parents["total"], 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn weak_places_and_wrong_links_stay_out(db: PgPool) {
    seed_city(&db).await;
    seed_village(&db).await;
    let kinds = [
        (30, "Noodles", "식당"),
        (31, "Inn", "숙소"),
        (32, "Station", "교통시설"),
        (33, "동네 슈퍼마켓", "쇼핑몰"),
        (34, "Closed sight", "관광명소"),
        (35, "Mall", "쇼핑몰"),
        (36, "Diner", "식당"),
    ];
    for (id, name, category) in kinds {
        place(&db, id, name, category, VILLAGE).await;
    }
    article(&db, "v2", &["마을"], &[30, 31, 32, 33, 34, 36]).await;
    article(&db, "v3", &["마을"], &[31, 32, 33, 34, 35, 36]).await;
    // A mall with the same name 200 km away, and a sight on another continent.
    place(&db, 37, "Far sight", "관광명소", (48.8, 2.3)).await;
    for author in ["t0", "t1", "t2"] {
        article(&db, author, &["타이베이"], &[35, 37]).await;
    }
    // A single person is not enough close to a city.
    place(&db, 38, "Quiet sight", "관광명소", TAIPEI).await;
    article(&db, "t0", &["타이베이"], &[38]).await;
    sqlx::query(
        "INSERT INTO tb_place_fact (place_id, kind, text, source_url, source_label, source_kind,
             checked_on, recheck_on, batch_id, decided_by)
         VALUES (34, 'closed', 'Gone', 'https://example.com', 'Page', 'press',
             now(), now(), 'b', 'owner')",
    )
    .execute(&db)
    .await
    .unwrap();

    let body = picks(&db, VILLAGE_VIEW).await;
    // 30 and 35 have one person who counts.
    assert_eq!(ids(&body), [20, 36, 21]);
    let paris = picks(&db, "north=49&south=48.6&east=2.5&west=2.1").await;
    assert_eq!(paris["total"], 0);
    assert_eq!(paris["center"]["name"], Value::Null);
    assert!(!ids(&picks(&db, TAIPEI_VIEW).await).contains(&38));
}

#[sqlx::test(migrations = "./migrations")]
async fn a_large_view_is_spread_over_its_areas(db: PgPool) {
    seed_city(&db).await;
    seed_village(&db).await;
    let body = picks(&db, ISLAND_VIEW).await;
    assert_eq!(body["total"], 11);
    // 29 / 2^1.5 of the second sight of Taipei is more than the 2 of the lake, and 22 / 9^1.5 of
    // its last one less.
    assert_eq!(ids(&body)[..2], [1, 2]);
    let at = |id| ids(&body).iter().position(|other| *other == id).unwrap();
    assert!(at(20) < at(9), "{:?}", ids(&body));
    assert_eq!(body["center"]["name"], Value::Null);

    let page = |n: i64| picks_page(&db, n);
    let (first, second, last) = (page(0).await, page(1).await, page(2).await);
    assert_eq!(first["hasMore"], true);
    assert_eq!(last["hasMore"], false);
    let pages = [ids(&first), ids(&second), ids(&last)].concat();
    assert_eq!(pages, ids(&body));
}

async fn picks_page(db: &PgPool, page: i64) -> Value {
    picks(db, &format!("{ISLAND_VIEW}&pageSize=4&page={page}")).await
}

#[sqlx::test(migrations = "./migrations")]
async fn themes_and_seasons_keep_what_fits(db: PgPool) {
    seed_city(&db).await;
    seed_village(&db).await;
    place(&db, 10, "Cafe", "카페", TAIPEI).await;
    for i in 0..3 {
        article(&db, &format!("t{i}"), &["타이베이"], &[10]).await;
    }
    let cafes = picks(&db, &format!("{ISLAND_VIEW}&themes=카페투어")).await;
    assert_eq!(ids(&cafes), [10]);

    sqlx::query(
        "WITH l AS (
             INSERT INTO tb_season_label (place_id, season, what, line, batch_id, decided_by)
             VALUES (20, '가을', '단풍', 'Red leaves', 'b', 'owner') RETURNING id
         )
         INSERT INTO tb_season_evidence (label_id, article_id, mention_id)
         SELECT l.id, mp.article_id, mp.id FROM l, tb_mentioned_place mp WHERE mp.place_id = 20",
    )
    .execute(&db)
    .await
    .unwrap();
    let autumn = picks(&db, &format!("{ISLAND_VIEW}&season=가을")).await;
    assert_eq!(ids(&autumn), [20]);
    assert_eq!(autumn["places"][0]["seasons"][0]["what"], "단풍");
    assert_eq!(
        picks(&db, &format!("{ISLAND_VIEW}&season=봄")).await["total"],
        0
    );

    for wrong in ["view=x", "themes=x", "season=x"] {
        assert_eq!(status(&db, &format!("{ISLAND_VIEW}&{wrong}")).await, 422);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn bounds_are_checked_rounded_and_cross_the_date_line(db: PgPool) {
    seed_city(&db).await;
    let moved = picks(&db, "north=25.201&south=24.801&east=121.701&west=121.301").await;
    assert_eq!(moved["bounds"], picks(&db, TAIPEI_VIEW).await["bounds"]);
    let bounds = &moved["bounds"];
    assert!(bounds["north"].as_f64().unwrap() >= 25.201);
    assert!(bounds["west"].as_f64().unwrap() <= 121.301);

    place(&db, 40, "West of the line", "관광명소", (-17.0, 179.5)).await;
    place(&db, 41, "East of the line", "관광명소", (-17.0, -179.5)).await;
    article(&db, "x0", &["피지"], &[40]).await;
    article(&db, "x1", &["사모아"], &[41]).await;
    // As a map writes them that starts again at -180, counts on, or counts back.
    for lng in [
        "west=179&east=-179",
        "west=179&east=181",
        "west=-181&east=-179",
    ] {
        let body = picks(&db, &format!("north=-16&south=-18&{lng}")).await;
        assert_eq!(ids(&body), [40, 41], "{lng}");
        assert_eq!(body["bounds"]["west"], 179.0, "{lng}");
        assert_eq!(body["bounds"]["east"], 181.0, "{lng}");
    }
    let world = picks(&db, "north=85&south=-85&west=-400&east=400").await;
    assert_eq!(world["total"], 11);

    for wrong in [
        "north=24&south=25&east=122&west=121",
        "north=25&south=25&east=122&west=121",
        "north=25&south=24&east=121&west=121",
        "north=91&south=24&east=122&west=121",
        "north=25&south=24&east=1000&west=121",
        "north=NaN&south=24&east=122&west=121",
        "north=inf&south=24&east=122&west=121",
    ] {
        assert_eq!(status(&db, wrong).await, 422, "{wrong}");
    }
    assert_eq!(status(&db, "north=25&south=24&east=122").await, 400);

    let request = Request::get(format!("/v1/map/picks?{TAIPEI_VIEW}"));
    let request = request.body(Body::empty()).unwrap();
    let response = send(app(db.clone(), test_config()), request).await;
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "public, max-age=300"
    );
}

async fn status(db: &PgPool, query: &str) -> u16 {
    let uri = encode(&format!("/v1/map/picks?{query}"));
    let (status, _) = get_json(app(db.clone(), test_config()), &uri, None).await;
    status.as_u16()
}

/// A city that is listed for one sight has its name on the map, and the sights around it that only
/// one person names stay.
#[sqlx::test(migrations = "./migrations")]
async fn a_thin_city_keeps_the_lone_sights_around_it(db: PgPool) {
    seed_city(&db).await;
    seed_village(&db).await;
    for i in 2..5 {
        article(&db, &format!("v{i}"), &["마을"], &[20]).await;
    }
    let (lat, lng) = VILLAGE;
    let view = format!(
        "north={}&south={}&east={}&west={}",
        lat + 0.1,
        lat - 0.1,
        lng + 0.1,
        lng - 0.1
    );
    // One more person names the lake, in an article that does not name the village.
    article(&db, "w0", &["타이베이", "다른 마을"], &[20]).await;
    let village = picks(&db, &view).await;
    assert_eq!(village["center"]["city"], "마을");
    assert_eq!(ids(&village), [20, 21]);
    assert_eq!(village["places"][0]["city"], "마을");
    assert_eq!(village["places"][0]["authorCount"], 6);
    let of_city = get(&db, "/v1/cities/마을/picks").await;
    assert_eq!(of_city["places"][0]["authorCount"], 5);
    assert_eq!(village["places"][1]["city"], Value::Null);
}
