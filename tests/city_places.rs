//! The chosen lists, place details and real routes of a city.

mod common;

use axum::http::StatusCode;
use serde_json::Value;
use sqlx::PgPool;

use common::{app, get_json, test_config};

const PARENTS: &str = "가족(부모님동반)";
const FRIENDS: &str = "친구";

/// 30 authors went with parents (p0..) and 30 with friends (f0..). They all name hotel 50.
/// Sights 1 to 9 have 10 authors with parents and these many with friends: the lift for parents
/// goes from 2.0 (place 1) down to 1.33 (places 6 to 8) and 1.25 (place 9).
const WITH_FRIENDS: [i64; 9] = [0, 1, 2, 3, 4, 5, 5, 5, 6];

async fn run(db: &PgPool, sql: &str) {
    sqlx::raw_sql(sql).execute(db).await.unwrap();
}

async fn place(db: &PgPool, id: i32, name: &str, category: &str, lng: f64) {
    sqlx::query(
        "INSERT INTO tb_place (id, name, category, geom)
         VALUES ($1, $2, $3, ST_SetSRID(ST_MakePoint($4, 25.0), 4326))",
    )
    .bind(id)
    .bind(name)
    .bind(category)
    .bind(lng)
    .execute(db)
    .await
    .unwrap();
}

/// An article about `cities` that names each place once, with "<author> at <place>" as its text.
async fn article(
    db: &PgPool,
    author: &str,
    companion: Option<&str>,
    cities: &[&str],
    places: &[i32],
) -> i64 {
    // Friends write the better articles.
    let quality = if author.starts_with('f') { 90.0 } else { 50.0 };
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO tb_article_metadata (title, link, companion, city, country, post_type, quality)
         VALUES ($1, 'https://blog.naver.com/' || $1 || '/' || (random() * 1e9)::int,
                 $2, $3, '{대만}', 'course', $4)
         RETURNING id",
    )
    .bind(author)
    .bind(companion)
    .bind(cities)
    .bind(quality as f32)
    .fetch_one(db)
    .await
    .unwrap();
    for (sequence, place) in places.iter().enumerate() {
        sqlx::query(
            "INSERT INTO tb_mentioned_place (article_id, place_id, sequence, review_context)
             VALUES ($1, $2, $3, $4 || ' at ' || $2)",
        )
        .bind(id)
        .bind(place)
        .bind(sequence as i32 + 1)
        .bind(author)
        .execute(db)
        .await
        .unwrap();
    }
    id
}

async fn seed(db: &PgPool) {
    for id in 1..=9 {
        place(db, id, &format!("Sight {id}"), "관광명소", 121.5).await;
    }
    place(db, 50, "Hotel", "숙소", 121.5).await;
    for i in 0..30 {
        let sights = (1..=9).zip(WITH_FRIENDS);
        let parents: Vec<i32> = if i < 10 { (1..=9).collect() } else { vec![] };
        let parents = [parents, vec![50]].concat();
        let friends = sights.filter(|(_, friends)| i < *friends);
        let friends: Vec<i32> = friends.map(|(id, _)| id).chain([50]).collect();
        article(db, &format!("p{i}"), Some(PARENTS), &["타이베이"], &parents).await;
        // The other spelling of the city is the same city.
        article(db, &format!("f{i}"), Some(FRIENDS), &["타이페이"], &friends).await;
    }
}

async fn get(db: &PgPool, uri: &str) -> Value {
    let (status, body) = get_json(app(db.clone(), test_config()), &encode(uri)).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

async fn status(db: &PgPool, uri: &str) -> StatusCode {
    let (status, body) = get_json(app(db.clone(), test_config()), &encode(uri)).await;
    if status != StatusCode::OK {
        assert!(body["message"].is_string() && body["error_code"].is_string());
    }
    status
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
    get(db, &format!("/v1/cities/타이베이/picks?{query}")).await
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
async fn top_counts_authors_and_leaves_out_what_is_no_place_to_visit(db: PgPool) {
    seed(&db).await;
    place(&db, 10, "Four authors", "관광명소", 121.5).await;
    place(&db, 11, "Far restaurant", "식당", 122.5).await;
    place(&db, 12, "Station", "교통시설", 121.5).await;
    for i in 0..4 {
        article(&db, &format!("p{i}"), Some(PARENTS), &["타이베이"], &[10]).await;
    }
    // Neither the same person again, in another case, nor an article about two cities.
    article(&db, "P0", Some(PARENTS), &["타이베이"], &[10]).await;
    article(&db, "new", None, &["타이베이", "가오슝"], &[10]).await;
    for i in 0..6 {
        article(&db, &format!("p{i}"), None, &["타이베이"], &[11, 12]).await;
    }

    let top = picks(&db, "").await;
    assert_eq!(ids(&top), [9, 6, 7, 8, 5, 4, 3, 2, 1]);
    assert_eq!(top["view"]["view"], "top");
    assert_eq!(top["view"]["open"], true);
    assert_eq!(top["view"]["authorCount"], 60);
    assert_eq!(top["places"][0]["authorCount"], 16);
    assert_eq!(top["places"][0]["name"], "Sight 9");
    assert_eq!(top["places"][0]["category"], "관광명소");
    assert_eq!(top["places"][0]["lat"], 25.0);
    assert_eq!(top["places"][0]["lng"], 121.5);

    assert_eq!(top["total"], 10);
    assert_eq!(top["hasMore"], true);
    let more = picks(&db, "page=1").await;
    assert_eq!(ids(&more), [10]);
    assert_eq!(more["places"][0]["authorCount"], 4);
    assert_eq!(more["hasMore"], false);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_companion_view_ranks_by_lift(db: PgPool) {
    seed(&db).await;
    // The highest lift, but of four authors only.
    place(&db, 10, "Four parents", "관광명소", 121.5).await;
    for i in 0..4 {
        article(&db, &format!("p{i}"), Some(PARENTS), &["타이베이"], &[10]).await;
    }

    let parents = picks(&db, "view=parents").await;
    assert_eq!(ids(&parents), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(parents["view"]["authorCount"], 30);
    let first = &parents["places"][0];
    let with = &first["companions"][0];
    assert_eq!(with["companion"], "parents");
    assert_eq!(with["authorCount"], 10);
    assert_eq!(with["lift"], 2.0);
    assert_eq!(
        parents["places"][7]["companions"][0]["lift"], 1.33,
        "(10/30) / (15/60)"
    );
    // Too few friends to say anything.
    assert_eq!(first["companions"][3]["companion"], "friends");
    assert_eq!(first["companions"][3]["lift"], Value::Null);

    // What did not pass comes later, the most authors first.
    assert_eq!(ids(&picks(&db, "view=parents&page=1").await), [9, 10]);

    // People with a companion that has no view are in what a lift compares with.
    for i in 0..60 {
        article(&db, &format!("g{i}"), Some("단체"), &["타이베이"], &[50]).await;
    }
    let parents = picks(&db, "view=parents").await;
    assert_eq!(parents["places"][0]["companions"][0]["lift"], 4.0);
}

#[sqlx::test(migrations = "./migrations")]
async fn the_reason_is_from_the_view_if_it_can(db: PgPool) {
    seed(&db).await;
    let top = picks(&db, "").await;
    let reason = &find(&top, 6)["reason"];
    assert!(reason["text"].as_str().unwrap().starts_with('f'));
    assert_eq!(reason["companions"][0], "friends");
    assert!(reason["articleId"].is_i64());
    assert!(reason["sourceUrl"]
        .as_str()
        .unwrap()
        .starts_with("https://"));

    let parents = picks(&db, "view=parents").await;
    let reason = &find(&parents, 6)["reason"];
    assert!(reason["text"].as_str().unwrap().starts_with('p'));
    assert_eq!(reason["companions"][0], "parents");

    // Without any reason a place is not chosen, but it is still there.
    run(
        &db,
        "UPDATE tb_mentioned_place SET review_context = NULL WHERE place_id = 9",
    )
    .await;
    assert!(!ids(&picks(&db, "").await).contains(&9));
    let more = picks(&db, "page=1").await;
    assert_eq!(ids(&more), [9]);
    assert_eq!(more["places"][0]["reason"], Value::Null);
}

#[sqlx::test(migrations = "./migrations")]
async fn views_with_too_little_data_are_closed(db: PgPool) {
    seed(&db).await;
    // Places to eat make no city.
    for id in 60..67 {
        place(&db, id, &format!("Food {id}"), "식당", 121.5).await;
    }
    for i in 0..6 {
        let named: Vec<i32> = (60..67).collect();
        article(&db, &format!("s{i}"), None, &["서울"], &named).await;
    }

    let cities = get(&db, "/v1/cities").await;
    assert_eq!(cities.as_array().unwrap().len(), 1);
    let city = &cities[0];
    assert_eq!(city["city"], "타이베이");
    assert_eq!(city["country"], "대만");
    assert_eq!(city["articleCount"], 60);
    assert_eq!(city["authorCount"], 60);
    assert_eq!(city["placeCount"], 9);
    let views: Vec<_> = city["views"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            (
                v["view"].as_str().unwrap(),
                v["open"].as_bool().unwrap(),
                v["closedReason"]["code"].as_str(),
            )
        })
        .collect();
    let few_authors = Some("NOT_ENOUGH_AUTHORS");
    assert_eq!(
        views,
        [
            ("top", true, None),
            ("first", true, None),
            ("parents", true, None),
            ("kids", false, few_authors),
            ("couple", false, few_authors),
            ("friends", false, Some("NOT_ENOUGH_PLACES")),
            ("solo", false, few_authors),
            ("repeat", false, Some("NO_DATA")),
        ]
    );

    for query in ["view=friends", "view=friends&page=1", "view=repeat"] {
        let closed = picks(&db, query).await;
        assert_eq!(closed["view"]["open"], false, "{query}");
        assert!(closed["view"]["closedReason"]["message"].is_string());
        assert_eq!(ids(&closed), [0; 0]);
        assert_eq!(closed["hasMore"], false);
    }
    let seoul = get(&db, "/v1/cities/서울/picks").await;
    assert_eq!(seoul["view"]["closedReason"]["code"], "NOT_ENOUGH_PLACES");
}

#[sqlx::test(migrations = "./migrations")]
async fn first_visit_has_sights_and_a_few_places_to_eat(db: PgPool) {
    seed(&db).await;
    for (id, category) in [
        (20, "식당"),
        (21, "카페"),
        (22, "식당"),
        (23, "식당"),
        (24, "쇼핑몰"),
    ] {
        place(&db, id, &format!("Stop {id}"), category, 121.5).await;
        // 11, 10, 9, 8 and 7 authors.
        for i in 0..31 - id {
            article(&db, &format!("p{i}"), None, &["타이베이"], &[id]).await;
        }
    }
    assert_eq!(
        ids(&picks(&db, "view=first").await),
        [9, 6, 7, 8, 5, 4, 3, 2, 20, 1, 21, 22]
    );
    assert_eq!(ids(&picks(&db, "view=first&page=1").await), [23, 24]);

    // 5% of 340 people is 17: more than any of these places has.
    for i in 0..280 {
        article(&db, &format!("x{i}"), None, &["타이베이"], &[50]).await;
    }
    let first = picks(&db, "view=first").await;
    assert_eq!(first["view"]["open"], false);
    assert_eq!(first["view"]["placeCount"], 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_merged_place_is_one_place_and_its_authors_count_once(db: PgPool) {
    seed(&db).await;
    place(&db, 10, "Tower", "관광명소", 121.5).await;
    place(&db, 11, "Old Tower", "관광명소", 121.5).await;
    for i in 0..4 {
        article(&db, &format!("p{i}"), Some(PARENTS), &["타이베이"], &[10]).await;
    }
    // Three of the same people, and one more.
    for i in 1..5 {
        article(&db, &format!("p{i}"), Some(PARENTS), &["타이베이"], &[11]).await;
    }
    run(
        &db,
        "INSERT INTO tb_place_alias (place_id, name, source) VALUES
             (10, 'Big Tower', 'operator'), (11, 'OLD-TOWER', 'operator'),
             (11, 'Former Tower', 'operator')",
    )
    .await;
    assert_eq!(ids(&picks(&db, "page=1").await), [10, 11]);

    run(&db, "INSERT INTO tb_place_redirect VALUES (11, 10)").await;

    let top = picks(&db, "").await;
    assert_eq!(ids(&top), [9, 6, 7, 8, 5, 4, 3, 2, 1, 10]);
    assert_eq!(top["total"], 10);
    let tower = find(&top, 10);
    assert_eq!(tower["name"], "Tower");
    assert_eq!(tower["authorCount"], 5);
    assert_eq!(tower["companions"][0]["authorCount"], 5);

    let detail = get(&db, "/v1/places/10").await;
    assert_eq!(get(&db, "/v1/places/11").await, detail);
    assert_eq!(detail["id"], 10);
    assert_eq!(detail["name"], "Tower");
    assert_eq!(
        detail["aliases"],
        serde_json::json!(["Old Tower", "Big Tower", "Former Tower"])
    );
    assert_eq!(detail["authorCount"], 5);
    assert_eq!(detail["inCity"]["city"], "타이베이");
    assert_eq!(detail["inCity"]["authorCount"], 5);
    assert_eq!(detail["inCity"]["companions"], tower["companions"]);
    assert_eq!(get(&db, "/v1/places/11/reasons").await["total"], 8);
    assert_eq!(get(&db, "/v1/places/11/articles").await["total"], 8);
    assert_eq!(detail["reasons"].as_array().unwrap().len(), 8);
    assert_eq!(detail["articles"].as_array().unwrap().len(), 8);
    assert_eq!(detail["themes"][0]["name"], "관광/명소");
    assert_eq!(detail["themes"][0]["score"], 3);
}

/// 13 authors with friends wrote better articles than the one with parents. The best one of all
/// advises against the place.
#[sqlx::test(migrations = "./migrations")]
async fn a_place_comes_with_a_first_page_and_useful_reasons_first(db: PgPool) {
    place(&db, 1, "Tower", "관광명소", 121.5).await;
    let mut friends = Vec::new();
    for i in 0..12 {
        friends.push(article(&db, &format!("f{i}"), Some(FRIENDS), &["타이베이"], &[1]).await);
    }
    // Named twice with the same text: one reason.
    let against = article(&db, "f99", Some(FRIENDS), &["타이베이"], &[1, 1]).await;
    run(
        &db,
        "UPDATE tb_mentioned_place SET review_context = '비추천' WHERE article_id =
             (SELECT max(article_id) FROM tb_mentioned_place)",
    )
    .await;
    run(
        &db,
        "UPDATE tb_article_metadata SET quality = 99 WHERE link LIKE '%/f99/%'",
    )
    .await;
    let parents = article(&db, "p0", Some(PARENTS), &["타이베이"], &[1]).await;

    let detail = get(&db, "/v1/places/1").await;
    let of = |rows: &Value, key: &str| -> Vec<i64> {
        let rows = rows.as_array().unwrap().iter();
        rows.map(|row| row[key].as_i64().unwrap()).collect()
    };
    assert_eq!(of(&detail["reasons"], "articleId"), friends[..10]);
    assert_eq!(detail["reasonCount"], 14);
    assert_eq!(detail["articleCount"], 14);
    assert_eq!(detail["authorCount"], 14);
    assert_eq!(detail["articles"].as_array().unwrap().len(), 10);
    assert_eq!(detail["articles"][0]["id"], against);

    // The next page has the rest: the one against comes last.
    let next = get(&db, "/v1/places/1/reasons?page=1").await;
    let rest = [friends[10], friends[11], parents, against];
    assert_eq!(of(&next["reasons"], "articleId"), rest);
    assert_eq!(
        (&next["total"], &next["hasMore"]),
        (&14.into(), &false.into())
    );
    let first = get(&db, "/v1/places/1/reasons").await;
    assert_eq!(first["reasons"], detail["reasons"]);
    assert_eq!(first["hasMore"], true);

    let articles = get(&db, "/v1/places/1/articles").await;
    assert_eq!(articles["articles"], detail["articles"]);
    assert_eq!(
        (&articles["total"], &articles["hasMore"]),
        (&14.into(), &true.into())
    );
    let last = get(&db, "/v1/places/1/articles?page=2&pageSize=5").await;
    assert_eq!(of(&last["articles"], "id").len(), 4);
    assert_eq!(last["hasMore"], false);
    let beyond = get(&db, "/v1/places/1/articles?page=9223372036854775807").await;
    assert_eq!(beyond["articles"], serde_json::json!([]));

    // With a companion, its articles come first, as in the city lists.
    let detail = get(&db, "/v1/places/1?companion=parents").await;
    assert_eq!(detail["reasons"][0]["articleId"], parents);
    let reasons = get(&db, "/v1/places/1/reasons?companion=parents&pageSize=1").await;
    assert_eq!(of(&reasons["reasons"], "articleId"), [parents]);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_chain_has_one_branch_in_the_list(db: PgPool) {
    seed(&db).await;
    place(&db, 10, "콩카페 A점", "카페", 121.5).await;
    place(&db, 11, "시내 콩카페 B점", "카페", 121.5).await;
    for i in 0..7 {
        let places: &[i32] = if i < 6 { &[10, 11] } else { &[11] };
        article(&db, &format!("p{i}"), None, &["타이베이"], places).await;
    }
    let top = ids(&picks(&db, "").await);
    assert!(top.contains(&11) && !top.contains(&10), "{top:?}");
    assert_eq!(ids(&picks(&db, "page=1").await), [10]);
}

/// An errand is no reason to travel. A mall, a sight or the bar of a hotel can be one.
#[sqlx::test(migrations = "./migrations")]
async fn facilities_are_only_on_the_later_pages(db: PgPool) {
    seed(&db).await;
    let facilities = [
        (10, "시내 롯데 마트", "쇼핑몰"),
        (11, "A 환전소", "기타"),
        (12, "메가 돈키호테", "쇼핑몰"),
        (13, "B 리조트", "기타"),
    ];
    let to_visit = [
        (20, "C 백화점", "쇼핑몰"),
        (21, "D 마트 거리", "관광명소"),
        (22, "E 호텔 루프탑 바", "기타"),
        (23, "팝마트 F점", "쇼핑몰"),
    ];
    let mut named = Vec::new();
    for (id, name, category) in facilities.into_iter().chain(to_visit) {
        place(&db, id, name, category, 121.5).await;
        named.push(id);
    }
    for i in 0..7 {
        article(&db, &format!("p{i}"), None, &["타이베이"], &named).await;
    }

    let top = picks(&db, "").await;
    assert_eq!(ids(&top)[9..], [20, 21, 22, 23]);
    assert_eq!(top["view"]["placeCount"], 13);
    assert_eq!(top["hasMore"], true);
    assert_eq!(ids(&picks(&db, "page=1").await), [10, 11, 12, 13]);
    let shopping = picks(&db, "themes=쇼핑").await;
    assert_eq!(ids(&shopping), [20, 23]);
    let found = get(&db, "/v1/places/search?name=환전소").await;
    assert!(found.to_string().contains("A 환전소"), "{found}");
}

#[sqlx::test(migrations = "./migrations")]
async fn other_shops_are_facilities(db: PgPool) {
    let shops = [
        "푸지마켓",
        "마루요시 센터",
        "울워스",
        "콜스",
        "트레이더스조",
    ];
    let others = ["이온몰 A", "록스 마켓", "다카마쓰 유메타운"];
    place(&db, 1, "Sight", "관광명소", 121.5).await;
    for (id, name) in (10..).zip(shops.into_iter().chain(others)) {
        place(&db, id, name, "쇼핑몰", 121.5).await;
    }
    for i in 0..5 {
        let named: Vec<i32> = [1].into_iter().chain(10..18).collect();
        article(&db, &format!("p{i}"), None, &["시드니"], &named).await;
    }
    let top = get(&db, "/v1/cities/시드니/picks").await;
    assert_eq!(ids(&top), [1, 15, 16, 17]);
}

/// The shops of Europe, also in the spellings the articles use, and names that only look like one.
#[sqlx::test(migrations = "./migrations")]
async fn european_shops_are_facilities(db: PgPool) {
    let shops = [
        "REWE to go",
        "독일 슈퍼 REWE",
        "dm-drogerie markt",
        "dm-drug store market",
        "DM(디엠)",
        "dm 뉘른베르크점",
        "프랑크푸르트 중앙역 dm",
        "ROSSMANN",
        "로스만 A점",
        "Migros-Supermarkt - Zermatt",
        "미그로스",
        "알버트 하인",
        "Albert Heijn (Albert Heijin)",
        "Co.opmart Cong Quynh",
        "Coop Supermarkt Luzern",
        "Carrefour Tucheng Store",
        "카르푸 익스프레스",
        "까르프",
        "ALDI SÜD",
        "독일 슈퍼 ALDI",
        "알디",
        "Lidl",
        "리들",
        "PENNY",
        "SPAR Hrvatska",
        "Sapori & Dintorni Conad",
        "Kaufland Schwedt",
        "Netto",
        "REMA 1000",
        "윰보 (Jumbo)",
        "윰보",
        "Esselunga Gignoro",
        "ICA Maxi",
        "부츠(Boots)",
        "메르카도나",
        "My Auchan",
        "Drogaria Central",
        "Matterland Souvenirs",
    ];
    let others = [
        "HEMA",
        "무스타파 센터",
        "칼디",
        "이온몰",
        "다이소",
        "미니소",
        "막스앤스펜서",
        "트레이더 조",
        "KALDI",
        "Landmark",
        "Little Creatures Brewery",
        "Cooper's Alehouse",
        "Coop's Shot Tower",
        "메르카도 센트럴",
    ];
    let mut named = Vec::new();
    for (id, name) in (1..).zip(others.iter().chain(&shops)) {
        place(&db, id, name, "쇼핑몰", 121.5).await;
        named.push(id);
    }
    for i in 0..7 {
        article(&db, &format!("p{i}"), None, &["타이베이"], &named).await;
    }

    let chosen = others.len() as i64;
    assert_eq!(ids(&picks(&db, "").await), (1..=chosen).collect::<Vec<_>>());
    let mut later = ids(&picks(&db, "page=1&pageSize=50").await);
    later.sort();
    assert_eq!(later, (chosen + 1..=named.len() as i64).collect::<Vec<_>>());
}

/// Leaving them out must not close a city that was open.
#[sqlx::test(migrations = "./migrations")]
async fn facilities_count_when_a_view_opens(db: PgPool) {
    for id in 1..=7 {
        place(&db, id, &format!("Sight {id}"), "관광명소", 121.5).await;
    }
    place(&db, 8, "G 마트", "쇼핑몰", 121.5).await;
    for i in 0..5 {
        let named: Vec<i32> = (1..=8).collect();
        article(&db, &format!("p{i}"), None, &["타이베이"], &named).await;
    }
    let top = picks(&db, "").await;
    assert_eq!(top["view"]["open"], true);
    assert_eq!(top["view"]["placeCount"], 7);
    assert_eq!(ids(&top), [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(ids(&picks(&db, "page=1").await), [8]);
}

#[sqlx::test(migrations = "./migrations")]
async fn pages_are_stable_and_complete(db: PgPool) {
    seed(&db).await;
    let others: Vec<i32> = (100..145).collect();
    for id in &others {
        place(&db, *id, &format!("Place {id}"), "기타", 121.5).await;
    }
    // All with one author: only the order of the IDs tells them apart.
    article(&db, "p0", None, &["타이베이"], &others).await;

    let mut seen = ids(&picks(&db, "").await);
    for (page, size) in [(1, 20), (2, 20), (3, 5)] {
        let uri = format!("page={page}&pageSize=20");
        let body = picks(&db, &uri).await;
        assert_eq!(body, picks(&db, &uri).await);
        assert_eq!(ids(&body).len(), size);
        assert_eq!(body["hasMore"], page < 3);
        assert_eq!(body["total"], 54);
        seen.extend(ids(&body));
    }
    let expected: Vec<i64> = [9, 6, 7, 8, 5, 4, 3, 2, 1]
        .into_iter()
        .chain(100..145)
        .collect();
    assert_eq!(seen, expected);
    assert_eq!(ids(&picks(&db, "page=4").await), [0; 0]);
    assert_eq!(ids(&picks(&db, "page=9223372036854775807").await), [0; 0]);
}

#[sqlx::test(migrations = "./migrations")]
async fn themes_filter_places(db: PgPool) {
    seed(&db).await;
    run(
        &db,
        "INSERT INTO tb_theme (id, name) VALUES (1, '식도락'), (2, '야경/도시')",
    )
    .await;
    place(&db, 20, "Noodles", "식당", 121.5).await;
    place(&db, 21, "Temple", "관광명소", 121.5).await;
    for i in 0..5 {
        article(&db, &format!("p{i}"), None, &["타이베이"], &[20]).await;
    }
    let food_trip = article(&db, "p9", None, &["타이베이"], &[21]).await;
    let theme = |article: i64, theme: i32| {
        format!("INSERT INTO tb_theme_meta (article_id, theme_id) VALUES ({article}, {theme})")
    };
    run(&db, &theme(food_trip, 1)).await;
    // All articles of place 2, and most of the other sights, are about food. That does not make
    // them places to eat: like the temple with its one article, they only come later.
    run(
        &db,
        "INSERT INTO tb_theme_meta (article_id, theme_id)
         SELECT article_id, 1 FROM tb_mentioned_place WHERE place_id = 2",
    )
    .await;
    // Half of the articles of place 1 are about the night.
    run(
        &db,
        "INSERT INTO tb_theme_meta (article_id, theme_id)
         SELECT article_id, 2 FROM tb_mentioned_place WHERE place_id = 1 ORDER BY id LIMIT 5",
    )
    .await;

    let food = picks(&db, "themes=식도락").await;
    assert_eq!(ids(&food), [20]);
    assert_eq!(food["view"]["open"], true);
    assert_eq!(food["total"], 11);
    let later = ids(&picks(&db, "themes=식도락&page=1").await);
    assert_eq!(later, [9, 6, 7, 8, 5, 4, 3, 2, 1, 21]);

    // Any of the themes is enough, but place 1 has both and goes first.
    let both = ids(&picks(&db, "themes=관광/명소,야경/도시").await);
    assert_eq!(both, [1, 9, 6, 7, 8, 5, 4, 3, 2]);

    let detail = get(&db, "/v1/places/1").await;
    assert_eq!(detail["themes"][1]["name"], "야경/도시");
    assert_eq!(detail["themes"][1]["score"], 2);
}

/// Names place `id` in articles of `authors` people about the city only.
async fn named_by(db: &PgPool, id: i32, authors: i32) {
    for i in 0..authors {
        article(db, &format!("p{i}"), None, &["타이베이"], &[id]).await;
    }
}

async fn line(db: &PgPool, id: i32) {
    run(
        db,
        &format!(
            "INSERT INTO tb_place_line (place_id, line, batch_id, decided_by)
             VALUES ({id}, 'Line {id}', 'a', 'test')"
        ),
    )
    .await;
}

fn count(body: &Value, theme: &str) -> i64 {
    let themes = body["themes"].as_array().unwrap();
    let theme = themes.iter().find(|t| t["name"] == theme).unwrap();
    theme["placeCount"].as_i64().unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn a_short_list_of_food_is_filled_up_to_eight(db: PgPool) {
    seed(&db).await;
    // Restaurant 30 is enough for the list. 31 to 39 have three or four authors, 40 has two.
    let authors = [5, 3, 4, 3, 4, 3, 3, 3, 3, 4, 2];
    for (id, authors) in (30..).zip(authors) {
        place(&db, id, &format!("Noodles {id}"), "식당", 121.5).await;
        named_by(&db, id, authors).await;
    }
    for id in [33, 37, 39, 40] {
        line(&db, id).await;
    }
    // Closed, with the most authors and a line.
    place(&db, 41, "Closed", "식당", 121.5).await;
    named_by(&db, 41, 4).await;
    line(&db, 41).await;
    run(
        &db,
        "INSERT INTO tb_place_fact (place_id, kind, text, source_url, source_label, source_kind,
             checked_on, recheck_on, batch_id, decided_by)
         VALUES (41, 'closed', 'Closed', 'https://example.com', 'Source', 'official',
             '2026-12-01', '2027-12-01', 'a', 'test')",
    )
    .await;
    place(&db, 50_001, "Coffee", "카페", 121.5).await;
    named_by(&db, 50_001, 3).await;
    // A run with any place counts the themes. Those of the others come from their category.
    place(&db, 50_002, "Square", "기타", 121.5).await;
    named_by(&db, 50_002, 1).await;
    run(
        &db,
        "INSERT INTO tb_place_theme_run (id, rules, is_active) VALUES (1, 'test', TRUE);
         INSERT INTO tb_place_theme VALUES (1, 50002, NULL, 0, 0, '{}')",
    )
    .await;

    // Those with a line, then the others, each by authors.
    let food = picks(&db, "themes=식도락").await;
    assert_eq!(ids(&food), [30, 39, 33, 37, 32, 34, 31, 35]);
    assert_eq!(food["total"], 11);
    assert_eq!(food["hasMore"], true);
    assert_eq!(count(&food, "식도락"), 8);
    let more = |page: i32| {
        let db = db.clone();
        async move { picks(&db, &format!("themes=식도락&pageSize=2&page={page}")).await }
    };
    let (one, two) = (more(1).await, more(2).await);
    assert_eq!((ids(&one), &one["hasMore"]), (vec![36, 38], &true.into()));
    assert_eq!((ids(&two), &two["hasMore"]), (vec![40], &false.into()));

    assert_eq!(ids(&picks(&db, "themes=카페투어").await), [50_001]);
    // A list of eight or more is not filled, and neither are the other themes and views.
    place(&db, 42, "Small sight", "관광명소", 121.5).await;
    place(&db, 43, "Small shop", "쇼핑몰", 121.5).await;
    for id in [42, 43] {
        named_by(&db, id, 4).await;
    }
    assert_eq!(ids(&picks(&db, "themes=쇼핑").await), [0; 0]);
    let sights = ids(&picks(&db, "themes=관광/명소").await);
    assert_eq!(sights, [9, 6, 7, 8, 5, 4, 3, 2, 1]);
    assert_eq!(ids(&picks(&db, "view=first&themes=식도락").await), [30]);
    assert_eq!(ids(&picks(&db, "themes=식도락,쇼핑").await), [30]);
    for id in 31..=37 {
        for i in 5..8 {
            article(&db, &format!("p{i}"), None, &["타이베이"], &[id]).await;
        }
    }
    let full = ids(&picks(&db, "themes=식도락").await);
    assert_eq!(full.len(), 8);
    assert!(!full.contains(&39), "{full:?}");
}

#[sqlx::test(migrations = "./migrations")]
async fn a_filled_list_of_food_has_one_branch_of_a_chain(db: PgPool) {
    seed(&db).await;
    let cafes = [
        (30, "콩카페 A점", 5),
        (31, "콩카페 B점", 4),
        (32, "Coffee", 3),
    ];
    for (id, name, authors) in cafes {
        place(&db, id, name, "카페", 121.5).await;
        named_by(&db, id, authors).await;
    }
    assert_eq!(ids(&picks(&db, "themes=카페투어").await), [30, 32]);
    assert_eq!(ids(&picks(&db, "themes=카페투어&page=1").await), [31]);
}

/// One degree of longitude is 101 km here.
#[sqlx::test(migrations = "./migrations")]
async fn lists_of_food_have_no_sight_of_another_city(db: PgPool) {
    seed(&db).await;
    run(
        &db,
        "INSERT INTO tb_theme (id, name) VALUES (1, '식도락'), (2, '관광/명소'), (3, '카페투어');
         INSERT INTO tb_place_theme_run (id, rules, is_active) VALUES (1, 'test', TRUE)",
    )
    .await;
    // A market in the city, two temples of another one, surely and maybe a place to eat.
    for (id, lng, score) in [(30, 121.5, 3), (31, 122.5, 3), (32, 122.5, 1)] {
        place(&db, id, &format!("Sight {id}"), "관광명소", lng).await;
        named_by(&db, id, 6).await;
        for (theme, score) in [(1, score), (2, 3), (3, score)] {
            let row =
                format!("INSERT INTO tb_place_theme VALUES (1, {id}, {theme}, {score}, 6, '{{}}')");
            run(&db, &row).await;
        }
    }
    for theme in ["식도락", "카페투어", "식도락,카페투어"] {
        let food = picks(&db, &format!("themes={theme}")).await;
        assert_eq!(ids(&food), [30], "{theme}");
        assert_eq!(food["total"], 1);
        assert_eq!(food["hasMore"], false);
        assert_eq!(
            ids(&picks(&db, &format!("themes={theme}&page=1")).await),
            [0; 0]
        );
    }
    let sights = picks(&db, "themes=관광/명소").await;
    assert_eq!(count(&sights, "식도락"), 1);
    for query in ["", "themes=관광/명소", "themes=식도락,관광/명소"] {
        let listed = ids(&picks(&db, query).await);
        assert!(
            listed.contains(&31) && listed.contains(&32),
            "{query}: {listed:?}"
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn routes_keep_the_order_and_mark_unlinked_places(db: PgPool) {
    seed(&db).await;
    run(&db, "DELETE FROM tb_article_metadata").await;
    run(
        &db,
        "INSERT INTO tb_theme (id, name) VALUES (1, '식도락'), (2, '쇼핑')",
    )
    .await;
    let parents = article(&db, "p1", Some(PARENTS), &["타이베이"], &[3, 4, 1, 2, 5]).await;
    let friends = article(&db, "f1", Some(FRIENDS), &["타이페이"], &[1, 2, 3]).await;
    article(&db, "p2", Some(PARENTS), &["타이베이"], &[1, 2]).await;
    article(&db, "p3", Some(PARENTS), &["가오슝"], &[1, 2, 3]).await;
    let spot = article(&db, "p4", Some(PARENTS), &["타이베이"], &[1, 2, 3]).await;
    run(
        &db,
        &format!("UPDATE tb_article_metadata SET post_type = 'spot' WHERE id = {spot}"),
    )
    .await;
    run(
        &db,
        &format!("INSERT INTO tb_theme_meta VALUES (1, {parents}), (2, {parents}), (1, {friends})"),
    )
    .await;
    run(
        &db,
        &format!(
            "UPDATE tb_mentioned_place SET place_id = NULL
             WHERE article_id = {parents} AND place_id = 4"
        ),
    )
    .await;
    // Places 1 and 2 follow each other: merged, they are one stop.
    run(&db, "INSERT INTO tb_place_redirect VALUES (2, 1)").await;

    let routes = |query: &'static str| {
        let db = db.clone();
        async move { get(&db, &format!("/v1/cities/타이베이/routes?{query}")).await }
    };
    let articles = |body: &Value| -> Vec<i64> {
        let routes = body["routes"].as_array().unwrap().iter();
        routes.map(|r| r["articleId"].as_i64().unwrap()).collect()
    };
    // The article of the friends has two places left after the merge.
    let all = routes("").await;
    assert_eq!(articles(&all), [parents]);
    assert_eq!(all["total"], 1);
    let route = &all["routes"][0];
    assert_eq!(route["companions"][0], "parents");
    let stops: Vec<_> = route["stops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["sequence"].as_i64().unwrap(), s["place"]["id"].as_i64()))
        .collect();
    assert_eq!(stops, [(1, Some(3)), (2, None), (3, Some(1)), (5, Some(5))]);
    assert_eq!(route["stops"][1]["place"], Value::Null);
    assert_eq!(route["stops"][1]["reviewContext"], "p1 at 4");

    run(&db, "DELETE FROM tb_place_redirect").await;
    assert_eq!(articles(&routes("").await), [friends, parents]);
    assert_eq!(articles(&routes("companion=parents").await), [parents]);
    assert_eq!(articles(&routes("themes=식도락").await), [friends, parents]);
    assert_eq!(articles(&routes("themes=식도락,쇼핑").await), [parents]);
    let second = routes("page=1&pageSize=1").await;
    assert_eq!(articles(&second), [parents]);
    assert_eq!(second["hasMore"], false);
    let after = routes("page=5").await;
    assert_eq!(articles(&after), [0; 0]);
    assert_eq!(after["total"], 2);
    let none = routes("companion=solo").await;
    assert_eq!(none["total"], 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn unknown_names_are_errors(db: PgPool) {
    seed(&db).await;
    for (uri, expected) in [
        ("/v1/cities/아틀란티스/picks", StatusCode::NOT_FOUND),
        ("/v1/cities/아틀란티스/routes", StatusCode::NOT_FOUND),
        ("/v1/places/999", StatusCode::NOT_FOUND),
        ("/v1/places/999/reasons", StatusCode::NOT_FOUND),
        ("/v1/places/999/articles", StatusCode::NOT_FOUND),
        (
            "/v1/places/50?companion=aliens",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "/v1/places/50/reasons?companion=aliens",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        ("/v1/cities/타이페이/picks", StatusCode::OK),
        (
            "/v1/cities/타이베이/picks?view=aliens",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "/v1/cities/타이베이/picks?themes=식도락,기타",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "/v1/cities/타이베이/routes?companion=repeat",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        assert_eq!(status(&db, uri).await, expected, "{uri}");
    }
    assert_eq!(get(&db, "/v1/places/50").await["name"], "Hotel");
}

#[sqlx::test(migrations = "./migrations")]
async fn an_empty_database_has_no_cities(db: PgPool) {
    assert_eq!(get(&db, "/v1/cities").await, serde_json::json!([]));
}

/// The names of the listed cities, in their order.
async fn city_names(db: &PgPool) -> Vec<String> {
    let cities = get(db, "/v1/cities").await;
    let cities = cities.as_array().unwrap().iter();
    cities
        .map(|city| city["city"].as_str().unwrap().to_owned())
        .collect()
}

/// Place 101 is a sight with five authors: three wrote about Seville only, two about more cities.
/// 102 has two authors, 103 one.
async fn seed_thin_city(db: &PgPool) {
    for id in 101..=103 {
        place(db, id, &format!("Seville {id}"), "관광명소", -6.0).await;
    }
    article(db, "a0", None, &["세비야"], &[101, 102, 103]).await;
    article(db, "a1", None, &["세비야"], &[101, 102]).await;
    article(db, "a2", None, &["세비야"], &[101]).await;
    for author in ["a3", "a4"] {
        article(db, author, None, &["타이베이", "세비야"], &[101, 1, 2, 3]).await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn one_famous_sight_lists_a_city(db: PgPool) {
    seed(&db).await;
    let before = get(&db, "/v1/cities").await;
    let picks_before = picks(&db, "").await;
    seed_thin_city(&db).await;

    // The rich city is first and stays as it was, also without the new field.
    let cities = get(&db, "/v1/cities").await;
    assert_eq!(city_names(&db).await, ["타이베이", "세비야"]);
    assert_eq!(cities[0], before[0]);
    assert_eq!(picks(&db, "").await, picks_before);
    assert_eq!(cities[0]["views"][0].get("fewPlaces"), None);

    let city = &cities[1];
    assert_eq!(city["authorCount"], 5);
    assert_eq!(city["placeCount"], 3);
    // The places of the other city in the same articles do not move its middle.
    assert_eq!(city["lng"], -6.0);
    assert_eq!(city["views"][0]["open"], true);
    assert_eq!(city["views"][0]["fewPlaces"], true);
    assert_eq!(city["views"][0]["placeCount"], 2);

    let top = get(&db, "/v1/cities/세비야/picks").await;
    assert_eq!(ids(&top), [101, 102]);
    assert_eq!(top["view"], city["views"][0]);
    assert_eq!(top["places"][0]["authorCount"], 5);
    assert_eq!(top["hasMore"], true);
    let more = get(&db, "/v1/cities/세비야/picks?page=1").await;
    assert_eq!(ids(&more), [103]);
    // The place says the same about itself.
    let detail = get(&db, "/v1/places/101").await;
    assert_eq!(detail["inCity"]["city"], "세비야");
    assert_eq!(detail["inCity"]["authorCount"], 5);

    for view in [
        "first", "parents", "kids", "couple", "friends", "solo", "repeat",
    ] {
        let closed = get(&db, &format!("/v1/cities/세비야/picks?view={view}")).await;
        assert_eq!(closed["view"]["open"], false, "{view}");
        assert_eq!(closed["view"].get("fewPlaces"), None, "{view}");
        assert_eq!(ids(&closed), [0; 0], "{view}");
    }
    let routes = get(&db, "/v1/cities/세비야/routes").await;
    assert_eq!(routes["total"], 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_thin_city_fills_its_list_up_to_eight(db: PgPool) {
    for id in 1..=12 {
        place(&db, id, &format!("Sight {id}"), "관광명소", 121.5).await;
    }
    // The branches of one chain count once.
    place(&db, 20, "스타벅스 A점", "카페", 121.5).await;
    place(&db, 21, "스타벅스 B점", "카페", 121.5).await;
    for i in 0..5 {
        // 1 has five authors, 20 and 21 have four, the others three.
        let named: Vec<i32> = match i {
            0..=2 => (1..=12).chain([20, 21]).collect(),
            3 => vec![1, 20, 21],
            _ => vec![1],
        };
        article(&db, &format!("p{i}"), None, &["세비야"], &named).await;
    }
    let top = get(&db, "/v1/cities/세비야/picks").await;
    assert_eq!(ids(&top), [1, 20, 2, 3, 4, 5, 6, 7]);
    assert_eq!(top["view"]["placeCount"], 8);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_shop_or_a_closed_sight_lists_no_city(db: PgPool) {
    place(&db, 1, "Tower", "관광명소", 121.5).await;
    place(&db, 2, "G 마트", "쇼핑몰", 121.5).await;
    place(&db, 3, "Market", "쇼핑몰", 121.5).await;
    for i in 0..6 {
        article(&db, &format!("p{i}"), None, &["세비야"], &[1, 2, 3]).await;
    }
    assert_eq!(city_names(&db).await, ["세비야"]);
    let shop = "UPDATE tb_place SET category = '쇼핑몰', name = 'H 마트' WHERE id = 1";
    let closed = "UPDATE tb_place SET category = '관광명소', name = 'Tower' WHERE id = 1;
         INSERT INTO tb_place_fact (place_id, kind, text, source_url, source_label, source_kind,
             checked_on, recheck_on, batch_id, decided_by)
         VALUES (1, 'closed', '폐업', 'https://example.com', '기사', 'press', '2026-12-27',
             '2027-03-27', 'b', 'test')";
    for change in [shop, closed] {
        sqlx::raw_sql(change).execute(&db).await.unwrap();
        assert_eq!(city_names(&db).await, [""; 0], "{change}");
        let picks = get(&db, "/v1/cities/세비야/picks").await;
        assert_eq!(picks["view"]["open"], false, "{change}");
        assert_eq!(ids(&picks), [0; 0], "{change}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn well_known_cities_need_less_and_some_areas_are_no_cities(db: PgPool) {
    for (id, lng) in [(1, 10.0), (2, 20.0), (3, 30.0)] {
        place(&db, id, &format!("Sight {id}"), "관광명소", lng).await;
    }
    for i in 0..6 {
        article(&db, &format!("n{i}"), None, &["남해"], &[3]).await;
        if i < 2 {
            article(&db, &format!("l{i}"), None, &["리스본"], &[1]).await;
            article(&db, &format!("s{i}"), None, &["셀포스"], &[2]).await;
        }
    }
    assert_eq!(city_names(&db).await, ["리스본"]);
    for area in ["남해", "셀포스"] {
        let closed = get(&db, &format!("/v1/cities/{area}/picks")).await;
        assert_eq!(closed["view"]["open"], false, "{area}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_thin_city_leaves_the_sights_of_a_rich_neighbour(db: PgPool) {
    seed(&db).await;
    // 30 km east of the rich city. Sight 1 is in the rich one.
    place(&db, 101, "Old town", "관광명소", 121.8).await;
    for i in 0..6 {
        article(&db, &format!("h{i}"), None, &["호이안"], &[101]).await;
        article(&db, &format!("h{i}"), None, &["타이베이", "호이안"], &[1]).await;
    }
    let top = get(&db, "/v1/cities/호이안/picks").await;
    assert_eq!(ids(&top), [101]);
    assert_eq!(top["total"], 1);
    assert_eq!(city_names(&db).await, ["타이베이", "호이안"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_place_belongs_to_the_nearest_new_city(db: PgPool) {
    // Two thin cities, 35 km apart. The mountain is close to Lucerne.
    place(&db, 1, "Bridge", "관광명소", 121.0).await;
    place(&db, 2, "Mountain", "관광명소", 121.05).await;
    place(&db, 3, "Hill", "관광명소", 121.35).await;
    // The city itself is no place to choose.
    place(&db, 4, "취리히", "관광명소", 121.35).await;
    for i in 0..5 {
        article(&db, &format!("l{i}"), None, &["루체른"], &[1]).await;
        article(&db, &format!("z{i}"), None, &["취리히"], &[3, 4]).await;
        let both = ["취리히", "루체른"];
        article(&db, &format!("b{i}"), None, &both, &[2]).await;
    }
    assert_eq!(city_names(&db).await, ["루체른", "취리히"]);
    let zurich = get(&db, "/v1/cities/취리히/picks").await;
    assert_eq!(ids(&zurich), [3]);
    assert_eq!(zurich["total"], 1);
    assert_eq!(ids(&get(&db, "/v1/cities/루체른/picks").await), [1, 2]);
}

/// 60 km away: a quarter of those who wrote only about the city must have gone there, and five. Else
/// it is only a day trip, which does not make it a place of the city.
#[sqlx::test(migrations = "./migrations")]
async fn a_main_sight_may_be_far_away(db: PgPool) {
    place(&db, 1, "Castle", "관광명소", 121.0).await;
    place(&db, 2, "Aquarium", "관광명소", 121.6).await;
    place(&db, 3, "Restaurant", "식당", 121.6).await;
    for i in 0..20 {
        let named: &[i32] = if i < 5 { &[1, 2, 3] } else { &[1] };
        article(&db, &format!("o{i}"), None, &["오키나와"], named).await;
    }
    let picks = || get(&db, "/v1/cities/오키나와/picks");
    let city_of_aquarium = || get(&db, "/v1/places/2");
    assert_eq!(ids(&picks().await), [1, 2]);
    assert_eq!(find(&picks().await, 2)["dayTrip"]["distanceKm"], 60);
    assert_eq!(find(&picks().await, 1).get("dayTrip"), None);
    assert_eq!(city_of_aquarium().await["inCity"]["city"], "오키나와");

    // The authors of articles about more cities do not count for the share.
    for i in 0..9 {
        let cities = ["오키나와", "후쿠오카"];
        article(&db, &format!("m{i}"), None, &cities, &[1]).await;
    }
    assert_eq!(city_of_aquarium().await["inCity"]["city"], "오키나와");
    // One more who stays in the city: less than a quarter.
    article(&db, "o20", None, &["오키나와"], &[1]).await;
    assert_eq!(city_of_aquarium().await["inCity"], Value::Null);
    assert_eq!(ids(&picks().await), [1, 2]);
}

/// Names a place in articles of `authors` people about `cities`.
async fn visits(db: &PgPool, id: i32, authors: usize, cities: &[&str]) {
    for i in 0..authors {
        article(db, &format!("p{i}"), None, cities, &[id]).await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_day_trip_is_a_far_sight_of_enough_people_from_the_city(db: PgPool) {
    seed(&db).await;
    let before = get(&db, "/v1/cities").await;
    // 100 km is one degree. The authors of all others are enough.
    let far = [
        (101, "관광명소", 122.5),
        (102, "액티비티", 124.4),
        (103, "관광명소", 122.6),
        (104, "관광명소", 122.7),
        (105, "식당", 122.5),
        (106, "관광명소", 124.6),
    ];
    for (id, category, lng) in far {
        place(&db, id, &format!("Far {id}"), category, lng).await;
    }
    visits(&db, 101, 17, &["타이베이"]).await;
    visits(&db, 102, 5, &["타이베이"]).await;
    visits(&db, 103, 4, &["타이베이"]).await;
    // A tour that passes through.
    visits(&db, 104, 9, &["타이베이", "가오슝"]).await;
    visits(&db, 105, 9, &["타이베이"]).await;
    visits(&db, 106, 9, &["타이베이"]).await;

    let top = picks(&db, "").await;
    assert_eq!(ids(&top), [101, 9, 6, 7, 8, 5, 4, 3, 2, 1, 102]);
    assert_eq!(find(&top, 101)["dayTrip"]["distanceKm"], 101);
    assert_eq!(find(&top, 102)["dayTrip"]["distanceKm"], 292);
    assert_eq!(find(&top, 9).get("dayTrip"), None);
    assert_eq!(top["total"], 11);
    assert_eq!(ids(&picks(&db, "view=first").await)[0], 101);

    // The map and the place itself do not say that it is in the city.
    let detail = get(&db, "/v1/places/102").await;
    assert_eq!(detail["inCity"], Value::Null);
    let map = "/v1/map/picks?north=26&south=24&east=125&west=121";
    let map = get(&db, map).await;
    assert_eq!(find(&map, 102)["city"], Value::Null);
    assert_eq!(find(&map, 102).get("dayTrip"), None);
    assert_eq!(find(&map, 9)["city"], "타이베이");

    // Neither the middle of the city nor which views are open changes.
    let after = get(&db, "/v1/cities").await;
    assert_eq!(after[0]["lng"], before[0]["lng"]);
    for view in 0..8 {
        let of = |cities: &Value| cities[0]["views"][view]["open"].clone();
        assert_eq!(of(&after), of(&before));
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_list_has_two_places_of_one_trip_and_five_day_trips(db: PgPool) {
    seed(&db).await;
    // 1 km apart, then trips of their own.
    let far = [122.5, 122.51, 122.52, 122.8, 123.1, 123.4, 123.7];
    for (id, lng) in (101..).zip(far) {
        place(&db, id, &format!("Far {id}"), "관광명소", lng).await;
        visits(&db, id, 9, &["타이베이"]).await;
    }
    let top = picks(&db, "").await;
    let trips = ids(&top).split_off(9);
    assert_eq!(trips, [101, 102, 104, 105, 106]);
    // The others are not lost.
    let more = picks(&db, "page=1").await;
    assert_eq!(ids(&more), [103, 107]);
    assert_eq!(find(&more, 107)["dayTrip"]["distanceKm"], 222);
}

#[sqlx::test(migrations = "./migrations")]
async fn day_trips_open_no_view(db: PgPool) {
    for id in 1..=9 {
        let lng = if id == 1 {
            121.5
        } else {
            122.5 + f64::from(id) / 5.0
        };
        place(&db, id, &format!("Sight {id}"), "관광명소", lng).await;
    }
    place(&db, 50, "Station", "교통시설", 121.5).await;
    // The middle stays at sight 1, and nobody writes a lot about it.
    visits(&db, 1, 4, &["세비야"]).await;
    for i in 0..40 {
        article(&db, &format!("s{i}"), None, &["세비야"], &[50]).await;
    }
    for id in 2..=9 {
        visits(&db, id, 5, &["세비야"]).await;
    }
    assert_eq!(city_names(&db).await, [""; 0]);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_thin_city_adds_day_trips_of_three_people(db: PgPool) {
    for id in 1..=9 {
        place(&db, id, &format!("Sight {id}"), "관광명소", 121.0).await;
    }
    for i in 0..20 {
        let all: Vec<i32> = (1..=9).collect();
        let named = if i < 6 { &all[..] } else { &[1] };
        article(&db, &format!("m{i}"), None, &["마드리드"], named).await;
    }
    place(&db, 101, "톨레도", "관광명소", 121.7).await;
    place(&db, 102, "Two people", "관광명소", 121.8).await;
    place(&db, 103, "Too far for three", "관광명소", 122.6).await;
    // Near a city of the list.
    place(&db, 104, "Toledo cathedral", "관광명소", 121.7).await;
    visits(&db, 101, 3, &["마드리드"]).await;
    visits(&db, 102, 2, &["마드리드"]).await;
    visits(&db, 103, 3, &["마드리드"]).await;
    visits(&db, 104, 6, &["톨레도"]).await;
    // They pass through: they are not counted for the day trip.
    visits(&db, 101, 9, &["마드리드", "톨레도"]).await;

    let is_thin = "DELETE FROM tb_mentioned_place WHERE place_id BETWEEN 6 AND 9";
    run(&db, is_thin).await;
    let top = get(&db, "/v1/cities/마드리드/picks").await;
    assert_eq!(top["view"]["fewPlaces"], true);
    assert_eq!(ids(&top), [1, 2, 3, 4, 5, 101]);
    let toledo = find(&top, 101);
    assert_eq!(toledo["authorCount"], 3);
    assert_eq!(toledo["dayTrip"]["distanceKm"], 71);
}

/// The Mont-Saint-Michel, by its ID, is one of the picks of Paris although others have more authors.
#[sqlx::test(migrations = "./migrations")]
async fn a_famous_day_trip_is_added_to_a_full_list(db: PgPool) {
    for id in 1..=20 {
        place(&db, id, &format!("Sight {id}"), "관광명소", 121.0).await;
        visits(&db, id, 9, &["파리"]).await;
    }
    for (id, lng) in [(8765, 122.0), (101, 122.5)] {
        place(&db, id, &format!("Far {id}"), "관광명소", lng).await;
        visits(&db, id, 5, &["파리"]).await;
    }
    // They count no more than for any other place of a rich city.
    visits(&db, 8765, 9, &["파리", "로마"]).await;

    let top = get(&db, "/v1/cities/파리/picks").await;
    let expected: Vec<i64> = (1..=20).chain([8765]).collect();
    assert_eq!(ids(&top), expected);
    let mont = find(&top, 8765);
    assert_eq!(mont["authorCount"], 5);
    assert_eq!(
        mont["dayTrip"],
        serde_json::json!({ "distanceKm": 101, "by": ["tour"] })
    );
    let first = get(&db, "/v1/cities/파리/picks?view=first").await;
    let expected: Vec<i64> = (1..=12).chain([8765]).collect();
    assert_eq!(ids(&first), expected);
    // The others are not lost, and nobody knows how people get to 101.
    let more = get(&db, "/v1/cities/파리/picks?page=1").await;
    assert_eq!(ids(&more), [101]);
    assert_eq!(find(&more, 101)["dayTrip"].get("by"), None);

    // A list still has five day trips, so it cannot add a sixth.
    for (id, lng) in (102..).zip([121.6, 122.3, 122.8, 123.1, 123.4]) {
        place(&db, id, &format!("Far {id}"), "관광명소", lng).await;
        visits(&db, id, 20, &["파리"]).await;
    }
    let top = ids(&get(&db, "/v1/cities/파리/picks").await);
    assert_eq!(top.len(), 20);
    assert_eq!(top[..5], [102, 103, 104, 105, 106]);
    assert!(!top.contains(&8765));

    // With more authors it gets in by its own rank and takes a place like any other.
    visits(&db, 8765, 25, &["파리"]).await;
    let top = ids(&get(&db, "/v1/cities/파리/picks").await);
    assert_eq!(top.len(), 20);
    assert_eq!(top[..5], [8765, 102, 103, 104, 105]);
    assert!(!top.contains(&106));
}

/// The bridge of Ronda has the authors of all articles about Seville, like the sights of the city.
#[sqlx::test(migrations = "./migrations")]
async fn a_famous_day_trip_of_a_thin_city_counts_articles_about_several_cities(db: PgPool) {
    for id in 1..=3 {
        place(&db, id, &format!("Sight {id}"), "관광명소", 121.0).await;
        visits(&db, id, 6, &["세비야"]).await;
    }
    for (id, lng) in [(8864, 122.0), (101, 122.5)] {
        place(&db, id, &format!("Far {id}"), "관광명소", lng).await;
        visits(&db, id, 1, &["세비야"]).await;
        visits(&db, id, 4, &["세비야", "마드리드"]).await;
    }
    let top = get(&db, "/v1/cities/세비야/picks").await;
    assert_eq!(ids(&top), [1, 2, 3, 8864]);
    assert_eq!(find(&top, 8864)["authorCount"], 4);
    assert_eq!(
        find(&top, 8864)["dayTrip"]["by"],
        serde_json::json!(["tour", "car"])
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn the_name_of_a_town_is_only_on_the_later_pages(db: PgPool) {
    seed(&db).await;
    place(&db, 10, "벳푸", "관광명소", 121.5).await;
    place(&db, 11, "벳푸타워", "관광명소", 121.5).await;
    visits(&db, 10, 20, &["타이베이"]).await;
    visits(&db, 11, 20, &["타이베이"]).await;
    let top = ids(&picks(&db, "").await);
    assert!(top.contains(&11) && !top.contains(&10));
    assert_eq!(ids(&picks(&db, "page=1").await), [10]);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_place_that_is_only_the_city_is_no_place_of_it(db: PgPool) {
    seed(&db).await;
    let before = get(&db, "/v1/cities").await;
    // Also with another spelling or spacing. A longer name is a place of its own.
    place(&db, 10, "타이 베이", "관광명소", 121.5).await;
    place(&db, 11, "타이페이", "관광명소", 121.5).await;
    place(&db, 12, "타이베이 101", "관광명소", 121.5).await;
    for id in 10..=12 {
        visits(&db, id, 20, &["타이베이"]).await;
    }

    for view in ["top", "first"] {
        let shown = ids(&picks(&db, &format!("view={view}")).await);
        assert!(shown.contains(&12) && !shown.contains(&10) && !shown.contains(&11));
    }
    assert_eq!(picks(&db, "").await["total"], 10);
    assert_eq!(ids(&picks(&db, "page=1").await), [0i64; 0]);
    let cities = get(&db, "/v1/cities").await;
    assert_eq!(cities[0]["placeCount"], 10);
    assert_eq!(cities[0]["authorCount"], before[0]["authorCount"]);
    let map = get(&db, "/v1/map/picks?north=26&south=24&east=123&west=121").await;
    assert_eq!(map["total"], 10);

    // It is still found by its name and has its page.
    let found = get(&db, "/v1/places/search?name=타이페이").await;
    assert_eq!(found[0]["id"], 11);
    assert_eq!(get(&db, "/v1/places/10").await["name"], "타이 베이");
}

#[sqlx::test(migrations = "./migrations")]
async fn a_city_may_be_a_day_trip_of_another(db: PgPool) {
    seed(&db).await;
    // 100 km east of Taipei, a city of its own under a name that is not quite its city's.
    place(&db, 101, "보라카이 섬", "관광명소", 122.5).await;
    visits(&db, 101, 17, &["타이베이"]).await;
    for id in 111..=118 {
        place(&db, id, &format!("Beach {id}"), "관광명소", 122.5).await;
        visits(&db, id, 9, &["보라카이"]).await;
    }
    visits(&db, 101, 9, &["보라카이"]).await;

    let top = picks(&db, "").await;
    assert_eq!(find(&top, 101)["dayTrip"]["distanceKm"], 101);
    let of_city = get(&db, "/v1/cities/보라카이/picks").await;
    assert!(!ids(&of_city).contains(&101));
    assert_eq!(of_city["total"], 8);
    let map = get(&db, "/v1/map/picks?north=26&south=24&east=125&west=121").await;
    assert!(ids(&map).contains(&111) && !ids(&map).contains(&101));
}

/// The lake and the street of Yufuin: people name the tour for the area and not for each of them.
#[sqlx::test(migrations = "./migrations")]
async fn sights_of_one_area_have_the_way_to_the_area(db: PgPool) {
    for id in 1..=8 {
        place(&db, id, &format!("Sight {id}"), "관광명소", 121.0).await;
        visits(&db, id, 9, &["후쿠오카"]).await;
    }
    for (id, lng) in [(542, 122.0), (1681, 122.01), (101, 122.5)] {
        place(&db, id, &format!("Far {id}"), "관광명소", lng).await;
        visits(&db, id, 6, &["후쿠오카"]).await;
    }
    let top = get(&db, "/v1/cities/후쿠오카/picks").await;
    let by = |id| find(&top, id)["dayTrip"].get("by").cloned();
    assert_eq!(by(542), Some(serde_json::json!(["tour"])));
    assert_eq!(by(1681), Some(serde_json::json!(["tour"])));
    assert_eq!(by(101), None);
}
