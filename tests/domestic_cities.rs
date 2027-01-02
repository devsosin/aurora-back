//! What is different for the cities of the home country, and for 제주. Everything else is the same
//! there as abroad.

mod common;

use axum::http::StatusCode;
use serde_json::Value;
use sqlx::PgPool;

use common::{app, get_json, test_config};

const LAT: f64 = 25.0;
const LNG: f64 = 121.0;
/// One degree of longitude at `LAT`
const KM_PER_LNG: f64 = 100.77;

/// A place this far east of `(LAT, LNG)`.
async fn place(db: &PgPool, id: i32, name: &str, category: &str, km: f64) {
    sqlx::query(
        "INSERT INTO tb_place (id, name, category, geom)
         VALUES ($1, $2, $3, ST_SetSRID(ST_MakePoint($4, $5), 4326))",
    )
    .bind(id)
    .bind(name)
    .bind(category)
    .bind(LNG + km / KM_PER_LNG)
    .bind(LAT)
    .execute(db)
    .await
    .unwrap();
}

/// `authors` people, each with one article about `city` that names the places.
async fn visits(db: &PgPool, city: &str, country: &str, authors: usize, places: &[i32]) {
    for i in 0..authors {
        sqlx::query(
            "WITH a AS (
                 INSERT INTO tb_article_metadata (title, link, city, country, post_type)
                 VALUES ($1, 'https://blog.naver.com/' || $1 || '/' || (random() * 1e9)::int,
                         ARRAY[$2], ARRAY[$3], 'course')
                 RETURNING id
             )
             INSERT INTO tb_mentioned_place (article_id, place_id, review_context)
             SELECT a.id, place_id, $1 || ' was here' FROM a, unnest($4::int[]) AS place_id",
        )
        .bind(format!("{city}{i}"))
        .bind(city)
        .bind(country)
        .bind(places)
        .execute(db)
        .await
        .unwrap();
    }
}

async fn move_to(db: &PgPool, city: &str, country: &str) {
    sqlx::query("UPDATE tb_article_metadata SET city = ARRAY[$1], country = ARRAY[$2]")
        .bind(city)
        .bind(country)
        .execute(db)
        .await
        .unwrap();
}

async fn get(db: &PgPool, uri: &str) -> Value {
    // Percent-encodes what is not ASCII.
    let uri: String = uri
        .bytes()
        .map(|byte| match byte {
            0x80.. => format!("%{byte:02X}"),
            _ => char::from(byte).to_string(),
        })
        .collect();
    let (status, body) = get_json(app(db.clone(), test_config()), &uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// The chosen list of a city as sorted IDs, and those of them that are day trips.
async fn top(db: &PgPool, city: &str) -> (Vec<i64>, Vec<i64>) {
    let body = get(db, &format!("/v1/cities/{city}/picks")).await;
    let places = body["places"].as_array().unwrap();
    let sorted = |is_wanted: fn(&Value) -> bool| {
        let wanted = places.iter().filter(|p| is_wanted(p));
        let mut ids: Vec<i64> = wanted.map(|p| p["id"].as_i64().unwrap()).collect();
        ids.sort();
        ids
    };
    (sorted(|_| true), sorted(|p| p.get("dayTrip").is_some()))
}

/// Sights 1 to 8 in the middle, shops 11 to 15 there too, and sights 43 to 202 km away.
async fn seed(db: &PgPool, city: &str, country: &str) {
    for id in 1..=8 {
        place(db, id, &format!("Sight {id}"), "관광명소", 0.0).await;
    }
    let shops = [
        "성산항 터미널",
        "하늘 휴게소",
        "동문 주차장",
        "김해공항",
        "부산역",
    ];
    for (id, name) in (11..).zip(shops) {
        place(db, id, name, "기타", 0.0).await;
    }
    for km in [43, 65, 111, 131, 202] {
        place(db, km, &format!("Far {km}"), "관광명소", f64::from(km)).await;
    }
    let all: Vec<i32> = (1..=8)
        .chain(11..=15)
        .chain([43, 65, 111, 131, 202])
        .collect();
    visits(db, city, country, 10, &all).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn cities_of_the_home_country_have_shorter_day_trips_and_more_facilities(db: PgPool) {
    seed(&db, "타이베이", "대만").await;
    let abroad = top(&db, "타이베이").await;
    let all = [
        1, 2, 3, 4, 5, 6, 7, 8, 11, 12, 13, 14, 15, 43, 65, 111, 131, 202,
    ];
    assert_eq!(abroad.0, all);
    assert_eq!(abroad.1, [43, 65, 111, 131, 202]);

    for country in ["한국", "대한민국"] {
        // 부산 and not 제주: a city with the usual radius.
        move_to(&db, "부산", country).await;
        let (ids, trips) = top(&db, "부산").await;
        // A station is no facility by its name.
        assert_eq!(ids, [1, 2, 3, 4, 5, 6, 7, 8, 15, 43, 65, 111], "{country}");
        assert_eq!(trips, [43, 65, 111], "{country}");
        // They are still on the later pages.
        let more = get(&db, "/v1/cities/부산/picks?page=1").await;
        assert_eq!(more["total"], 16, "{country}");
    }

    // The same data abroad is as before.
    move_to(&db, "타이베이", "대만").await;
    assert_eq!(top(&db, "타이베이").await, abroad);
}

#[sqlx::test(migrations = "./migrations")]
async fn jeju_reaches_farther(db: PgPool) {
    seed(&db, "제주", "한국").await;
    let (ids, trips) = top(&db, "제주").await;
    assert_eq!(ids, [1, 2, 3, 4, 5, 6, 7, 8, 15, 43, 65, 111]);
    assert_eq!(trips, [65, 111]);

    // The map and the place itself say the same.
    let detail = get(&db, "/v1/places/43").await;
    assert_eq!(detail["inCity"]["city"], "제주");
    let at = |km: f64| {
        let lng = LNG + km / KM_PER_LNG;
        format!(
            "/v1/map/picks?north={}&south={}&east={}&west={}",
            LAT + 0.02,
            LAT - 0.02,
            lng + 0.02,
            lng - 0.02
        )
    };
    let near = get(&db, &at(50.0)).await;
    assert_eq!(near["center"]["city"], "제주");
    move_to(&db, "부산", "한국").await;
    assert_eq!(get(&db, &at(50.0)).await["center"]["city"], Value::Null);
}

/// The day trips of a city with sights this far from its middle.
async fn trips_of(db: &PgPool, city: &str, far: [i32; 2]) -> Vec<i64> {
    for id in 1..=8 {
        place(db, id, &format!("Sight {id}"), "관광명소", 0.0).await;
    }
    for km in far {
        place(db, km, &format!("Far {km}"), "관광명소", f64::from(km)).await;
    }
    let all: Vec<i32> = (1..=8).chain(far).collect();
    visits(db, city, "한국", 10, &all).await;
    top(db, city).await.1
}

#[sqlx::test(migrations = "./migrations")]
async fn seoul_reaches_less_far(db: PgPool) {
    assert_eq!(trips_of(&db, "서울", [19, 21]).await, [21]);
}

#[sqlx::test(migrations = "./migrations")]
async fn sokcho_reaches_farther(db: PgPool) {
    assert_eq!(trips_of(&db, "속초", [47, 51]).await, [51]);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_city_of_the_home_country_changes_no_city_abroad(db: PgPool) {
    seed(&db, "타이베이", "대만").await;
    let cities = get(&db, "/v1/cities").await;
    let picks = get(&db, "/v1/cities/타이베이/picks").await;

    for id in 301..=308 {
        place(&db, id, &format!("Korea {id}"), "관광명소", 1000.0).await;
    }
    let korean: Vec<i32> = (301..=308).collect();
    visits(&db, "부산", "한국", 6, &korean).await;

    let after = get(&db, "/v1/cities").await;
    assert_eq!(after.as_array().unwrap().len(), 2);
    assert_eq!(after[0], cities[0]);
    assert_eq!(get(&db, "/v1/cities/타이베이/picks").await, picks);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_thin_city_of_the_home_country_has_no_longer_day_trips(db: PgPool) {
    // Two in the middle, or the middle would be a day trip.
    place(&db, 1, "Harbor", "관광명소", 0.0).await;
    place(&db, 2, "Temple", "관광명소", 0.0).await;
    place(&db, 111, "Far 111", "관광명소", 111.0).await;
    place(&db, 131, "Far 131", "관광명소", 131.0).await;
    // The same people: five name the middle, three of them also the far sights.
    visits(&db, "마을", "대만", 5, &[1, 2]).await;
    visits(&db, "마을", "대만", 3, &[111, 131]).await;

    assert_eq!(top(&db, "마을").await.1, [111, 131]);
    move_to(&db, "마을", "한국").await;
    assert_eq!(top(&db, "마을").await.1, [111]);
}

#[sqlx::test(migrations = "./migrations")]
async fn the_map_leaves_out_facilities_between_the_cities_of_the_home_country(db: PgPool) {
    place(&db, 1, "시외버스 터미널", "기타", 0.0).await;
    place(&db, 2, "Lake", "관광명소", 0.0).await;
    // The same people: five name the middle, three of them also the far sights.
    visits(&db, "마을", "대만", 5, &[1, 2]).await;
    let view = "/v1/map/picks?north=25.1&south=24.9&east=121.1&west=120.9";

    assert_eq!(get(&db, view).await["total"], 2);
    move_to(&db, "마을", "한국").await;
    let korea = get(&db, view).await;
    assert_eq!(korea["total"], 1);
    assert_eq!(korea["places"][0]["id"], 2);
}
