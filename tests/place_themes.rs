//! Themes and lines from the active run of aurora-collector.

mod common;

use axum::http::StatusCode;
use serde_json::{json, Value};
use sqlx::PgPool;

use common::{app, get_json, test_config};

const FOOD: i16 = 1;
const NIGHT: i16 = 2;

async fn run(db: &PgPool, sql: &str) {
    sqlx::raw_sql(sql).execute(db).await.unwrap();
}

/// Sights 1 to 9. 30 authors with friends (f0..) and 30 with parents (p0..) name all of them; one
/// more names place 10. A mention has the ID `author * 100 + place`, friends from 0, parents from 30.
async fn seed(db: &PgPool) {
    run(
        db,
        "INSERT INTO tb_theme (id, name) VALUES (1, '식도락'), (2, '야경/도시');
         INSERT INTO tb_place (id, name, category, geom)
             SELECT i, 'Sight ' || i, '관광명소', ST_SetSRID(ST_MakePoint(121.5, 25), 4326)
             FROM generate_series(1, 10) AS i;
         INSERT INTO tb_article_metadata (id, title, link, companion, city, country, quality)
             SELECT i, 'Post', 'https://blog.naver.com/a' || i || '/1',
                 CASE WHEN i < 30 THEN '친구' ELSE '가족(부모님동반)' END, '{타이베이}', '{대만}',
                 90 - i
             FROM generate_series(0, 59) AS i;
         INSERT INTO tb_mentioned_place (id, article_id, place_id, review_context)
             SELECT a.id * 100 + p, a.id, p, 'line ' || a.id * 100 + p
             FROM tb_article_metadata a, generate_series(1, 9) AS p;
         INSERT INTO tb_mentioned_place (id, article_id, place_id, review_context)
             VALUES (10, 0, 10, 'line 10')",
    )
    .await;
}

async fn new_run(db: &PgPool, id: i64) {
    run(
        db,
        &format!(
            "UPDATE tb_place_theme_run SET is_active = FALSE;
             INSERT INTO tb_place_theme_run (id, rules, is_active) VALUES ({id}, 'test', TRUE)"
        ),
    )
    .await;
}

async fn row(db: &PgPool, run: i64, place: i32, theme: Option<(i16, i16, i32)>, lines: &[i64]) {
    let (theme, score, authors) = theme.map_or((None, 0, 0), |(t, s, a)| (Some(t), s, a));
    sqlx::query("INSERT INTO tb_place_theme VALUES ($1, $2, $3, $4, $5, $6)")
        .bind(run)
        .bind(place)
        .bind(theme)
        .bind(score)
        .bind(authors)
        .bind(lines)
        .execute(db)
        .await
        .unwrap();
}

async fn get(db: &PgPool, uri: &str) -> Value {
    let uri: String = uri
        .bytes()
        .map(|byte| match byte {
            0x80.. => format!("%{byte:02X}"),
            _ => char::from(byte).to_string(),
        })
        .collect();
    let (status, body) = get_json(app(db.clone(), test_config()), &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

async fn picks(db: &PgPool, query: &str) -> Value {
    get(db, &format!("/v1/cities/타이베이/picks?{query}")).await
}

fn ids(body: &Value) -> Vec<i64> {
    let places = body["places"].as_array().unwrap().iter();
    places.map(|p| p["id"].as_i64().unwrap()).collect()
}

fn line(body: &Value, id: i64) -> &str {
    let places = body["places"].as_array().unwrap();
    let place = places.iter().find(|p| p["id"] == id).unwrap();
    place["reason"]["text"].as_str().unwrap()
}

fn count(body: &Value, theme: &str) -> i64 {
    let themes = body["themes"].as_array().unwrap();
    assert_eq!(themes.len(), 9);
    let theme = themes.iter().find(|t| t["name"] == theme).unwrap();
    theme["placeCount"].as_i64().unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn a_theme_lists_the_places_that_most_people_name_for_it(db: PgPool) {
    seed(&db).await;
    new_run(&db, 1).await;
    for (place, authors) in [(1, 5), (2, 9), (3, 7)] {
        row(&db, 1, place, None, &[]).await;
        row(&db, 1, place, Some((NIGHT, 2, authors)), &[]).await;
    }
    row(&db, 1, 3, Some((FOOD, 3, 2)), &[]).await;
    row(&db, 1, 4, None, &[]).await;
    row(&db, 1, 4, Some((NIGHT, 1, 30)), &[]).await;
    row(&db, 1, 5, None, &[]).await;

    let night = picks(&db, "themes=야경/도시").await;
    assert_eq!(ids(&night), [2, 3, 1]);
    assert_eq!(night["total"], 4);
    // What only a few people hint at comes later.
    assert_eq!(ids(&picks(&db, "themes=야경/도시&page=1").await), [4]);
    // More of the asked themes go before more people.
    let both = picks(&db, "themes=야경/도시,식도락").await;
    assert_eq!(ids(&both), [3, 2, 1]);

    // The counts are those of the lists, whatever is asked.
    for body in [&night, &both, &picks(&db, "page=1").await] {
        assert_eq!(count(body, "야경/도시"), 3);
        assert_eq!(count(body, "식도락"), 1);
        assert_eq!(count(body, "카페투어"), 0);
        // Places 6 to 9 are not in the run: their category still counts, that of 1 to 5 does not.
        assert_eq!(count(body, "관광/명소"), 4);
    }
    assert_eq!(ids(&picks(&db, "themes=관광/명소").await), [6, 7, 8, 9]);
    let closed = picks(&db, "view=kids").await;
    assert_eq!(closed["themes"], json!([]));

    let detail = get(&db, "/v1/places/3").await;
    assert_eq!(
        detail["themes"],
        json!([{"name": "식도락", "score": 3}, {"name": "야경/도시", "score": 2}])
    );
    assert_eq!(get(&db, "/v1/places/4").await["themes"], json!([]));
    assert_eq!(get(&db, "/v1/places/6").await["themes"][0]["score"], 3);
}

#[sqlx::test(migrations = "./migrations")]
async fn the_line_fits_the_theme_and_then_the_companion(db: PgPool) {
    seed(&db).await;
    let before = picks(&db, "").await;
    assert_eq!(line(&before, 1), "line 1", "the best article");

    new_run(&db, 1).await;
    // Mentions of place 1: 2801 with friends, 3101 and up with parents.
    row(&db, 1, 1, None, &[2801, 3501, 3601]).await;
    row(&db, 1, 1, Some((NIGHT, 2, 9)), &[2701, 3301]).await;
    row(&db, 1, 1, Some((FOOD, 2, 5)), &[2601]).await;

    assert_eq!(line(&picks(&db, "").await, 1), "line 2801");
    let line_of = |query: &'static str| {
        let db = db.clone();
        async move { line(&picks(&db, query).await, 1).to_owned() }
    };
    assert_eq!(line_of("themes=야경/도시").await, "line 2701");
    assert_eq!(line_of("themes=식도락").await, "line 2601");
    // Of the theme that more people mention.
    assert_eq!(line_of("themes=식도락,야경/도시").await, "line 2701");

    // With a companion: a line that says why, not that of the best article (3001).
    let detail = |query: &'static str| {
        let db = db.clone();
        async move {
            let body = get(&db, &format!("/v1/places/1{query}")).await;
            body["reasons"][0]["text"].as_str().unwrap().to_owned()
        }
    };
    assert_eq!(detail("").await, "line 2801");
    assert_eq!(detail("?companion=parents").await, "line 3501");
    run(
        &db,
        "DELETE FROM tb_mentioned_place WHERE place_id > 1 AND id < 3000",
    )
    .await;
    // Half as many people name places 2 to 9 now, all with parents: the view opens.
    let parents = picks(&db, "view=parents").await;
    assert_eq!(parents["view"]["open"], true);
    assert_eq!(line(&parents, 2), "line 3002");
    // Place 1 is no more popular with parents than with others: on the later page.
    assert_eq!(line_of("view=parents&page=1").await, "line 3501");
    let themed = line_of("view=parents&page=1&themes=야경/도시").await;
    assert_eq!(themed, "line 3301");
    // Nobody with parents says it is a place to eat: the line still fits the theme.
    let themed = line_of("view=parents&page=1&themes=식도락").await;
    assert_eq!(themed, "line 2601");
}

#[sqlx::test(migrations = "./migrations")]
async fn a_line_against_the_place_and_lines_that_are_gone_are_not_shown(db: PgPool) {
    seed(&db).await;
    new_run(&db, 1).await;
    // 1 belongs to place 1 and 999999 to none: only 502 is a line of place 2.
    row(&db, 1, 2, None, &[999_999, 1, 502]).await;
    row(&db, 1, 3, None, &[]).await;
    run(
        &db,
        "UPDATE tb_mentioned_place SET review_context = '비추천' WHERE id = 3",
    )
    .await;
    let top = picks(&db, "").await;
    assert_eq!(line(&top, 2), "line 502");
    assert_eq!(line(&top, 3), "line 103");
}

#[sqlx::test(migrations = "./migrations")]
async fn without_an_active_run_everything_is_as_before(db: PgPool) {
    seed(&db).await;
    let uris = [
        "/v1/cities/타이베이/picks",
        "/v1/cities/타이베이/picks?themes=관광/명소",
        "/v1/places/1",
        "/v1/cities",
    ];
    let mut before = Vec::new();
    for uri in uris {
        before.push(get(&db, uri).await);
    }
    assert_eq!(before[0]["themes"], json!([]));
    assert_eq!(ids(&before[1]), ids(&before[0]));
    new_run(&db, 1).await;
    row(&db, 1, 1, None, &[2801]).await;
    assert_ne!(get(&db, uris[0]).await, before[0]);
    new_run(&db, 2).await;
    run(&db, "UPDATE tb_place_theme_run SET is_active = FALSE").await;
    for (uri, before) in uris.iter().zip(before) {
        assert_eq!(get(&db, uri).await, before, "{uri}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn a_merged_place_shows_the_themes_of_the_kept_one(db: PgPool) {
    seed(&db).await;
    run(&db, "INSERT INTO tb_place_redirect VALUES (10, 1)").await;
    new_run(&db, 1).await;
    // Mention 10 was made for place 10.
    row(&db, 1, 1, None, &[10]).await;
    row(&db, 1, 1, Some((NIGHT, 2, 6)), &[10]).await;
    assert_eq!(line(&picks(&db, "").await, 1), "line 10");
    assert_eq!(line(&picks(&db, "themes=야경/도시").await, 1), "line 10");
    let detail = get(&db, "/v1/places/10").await;
    assert_eq!(detail["themes"], json!([{"name": "야경/도시", "score": 2}]));
    assert_eq!(detail["reasons"][0]["text"], "line 10");
}

#[sqlx::test(migrations = "./migrations")]
async fn only_one_run_is_active(db: PgPool) {
    new_run(&db, 1).await;
    let second =
        sqlx::query("INSERT INTO tb_place_theme_run (rules, is_active) VALUES ('x', TRUE)")
            .execute(&db)
            .await;
    assert!(second.is_err());
}
