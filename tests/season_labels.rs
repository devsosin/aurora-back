//! Labels for the best time of the year, as aurora-collector loads them.

mod common;

use axum::http::StatusCode;
use serde_json::{json, Value};
use sqlx::{migrate::Migrator, PgPool};

use common::{app, get_json, test_config};

const SEASON_LABEL: i64 = 16;

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn run(db: &PgPool, sql: &str) {
    sqlx::raw_sql(sql).execute(db).await.unwrap();
}

/// Sights 1 to 25, where authors 0 to 29 name 1 to 20 and only authors 0 and 1 name the others.
/// A mention has the ID `author * 100 + place` and the text "line <ID>". Hotel 40 is no place to
/// visit. Places 1 and 21 are of the theme 자연/풍경.
async fn seed(db: &PgPool) {
    run(
        db,
        "INSERT INTO tb_theme (id, name) VALUES (1, '자연/풍경');
         INSERT INTO tb_place (id, name, category, geom)
             SELECT i, 'Place ' || i, CASE i WHEN 40 THEN '숙소' ELSE '관광명소' END,
                 ST_SetSRID(ST_MakePoint(135.7, 35), 4326)
             FROM generate_series(1, 40) AS i;
         INSERT INTO tb_article_metadata (id, title, link, companion, city, country, quality)
             SELECT i, 'Post', 'https://blog.naver.com/a' || i || '/1',
                 CASE i WHEN 1 THEN '친구' END, '{교토}', '{일본}', 90 - i
             FROM generate_series(0, 29) AS i;
         INSERT INTO tb_mentioned_place (id, article_id, place_id, review_context)
             SELECT a.id * 100 + p, a.id, p, 'line ' || a.id * 100 + p
             FROM tb_article_metadata a, generate_series(1, 40) AS p
             WHERE p <= 20 OR a.id < 2;
         INSERT INTO tb_place_theme_run (id, rules, is_active) VALUES (1, 'test', TRUE);
         INSERT INTO tb_place_theme (run_id, place_id, theme_id, score, author_count)
             SELECT 1, i, NULL, 0, 0 FROM generate_series(1, 40) AS i
             UNION ALL VALUES (1, 1, 1, 2, 5), (1, 21, 1, 2, 5), (1, 2, 1, 1, 5)",
    )
    .await;
}

/// A label of batch "b" with this SQL for its evidence rows: (article, mention, line).
async fn label(db: &PgPool, id: i64, place: i32, season: &str, what: &str, evidence: &str) {
    run(
        db,
        &format!(
            "INSERT INTO tb_season_label (id, place_id, season, what, line, batch_id, decided_by)
             VALUES ({id}, {place}, '{season}', '{what}', 'label {id}', 'b', 'test');
             INSERT INTO tb_season_evidence (label_id, article_id, mention_id, line)
             SELECT {id}, * FROM (VALUES {evidence}) AS e(article_id, mention_id, line)"
        ),
    )
    .await;
}

/// Evidence of authors 0 and 1 from their lines about this place.
fn two_lines(place: i32) -> String {
    format!("(0, {place}, NULL), (1, {}, NULL)", 100 + place)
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
    get(db, &format!("/v1/cities/교토/picks?{query}")).await
}

fn card(body: &Value, id: i64) -> &Value {
    let places = body["places"].as_array().unwrap();
    places.iter().find(|p| p["id"] == id).unwrap()
}

/// Each group as "<when> <what>: <IDs>".
fn seasonal(body: &Value) -> Vec<String> {
    let groups = body["seasonal"].as_array().unwrap().iter();
    groups
        .map(|group| {
            let places = group["places"].as_array().unwrap().iter();
            let ids: Vec<String> = places.map(|p| p["id"].to_string()).collect();
            let text = |key: &str| group[key].as_str().unwrap().to_owned();
            format!("{} {}: {}", text("when"), text("what"), ids.join(" "))
        })
        .collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn without_labels_the_fields_are_empty(db: PgPool) {
    seed(&db).await;
    let body = picks(&db, "").await;
    assert_eq!(body["seasonal"], json!([]));
    assert_eq!(body["places"].as_array().unwrap().len(), 20);
    for place in body["places"].as_array().unwrap() {
        assert_eq!(place["seasons"], json!([]));
    }
    assert_eq!(picks(&db, "view=kids").await["seasonal"], json!([]));
    assert_eq!(get(&db, "/v1/places/1").await["seasons"], json!([]));
}

#[sqlx::test(migrations = "./migrations")]
async fn a_place_shows_its_labels_with_what_the_posts_say(db: PgPool) {
    seed(&db).await;
    label(&db, 1, 1, "겨울", "조명", &two_lines(1)).await;
    let evidence = "(0, 1, NULL), (0, NULL, 'ours'), (1, 101, NULL), (2, 201, NULL)";
    label(&db, 2, 1, "봄", "벚꽃", evidence).await;

    let cherry = json!({"when": "봄", "what": "벚꽃", "line": "label 2", "authorCount": 3});
    let lights = json!({"when": "겨울", "what": "조명", "line": "label 1", "authorCount": 2});
    for query in ["", "view=first"] {
        let body = picks(&db, query).await;
        assert_eq!(card(&body, 1)["seasons"], json!([cherry, lights]));
        assert_eq!(card(&body, 2)["seasons"], json!([]));
    }

    let detail = get(&db, "/v1/places/1").await;
    let spring = &detail["seasons"][0];
    assert_eq!(spring["line"], "label 2");
    assert_eq!(spring["authorCount"], 3);
    // The best post first, in the shape of the other reasons.
    assert_eq!(spring["reasons"][0], detail["reasons"][0]);
    let texts = |season: &Value| -> Vec<String> {
        let reasons = season["reasons"].as_array().unwrap().iter();
        reasons
            .map(|r| r["text"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(texts(spring), ["line 1", "ours", "line 101", "line 201"]);
    let friends = get(&db, "/v1/places/1?companion=friends").await;
    assert_eq!(texts(&friends["seasons"][0])[0], "line 101");
}

#[sqlx::test(migrations = "./migrations")]
async fn a_label_needs_two_people_whose_evidence_is_there(db: PgPool) {
    seed(&db).await;
    run(
        &db,
        "INSERT INTO tb_article_metadata (id, title, link, city)
             VALUES (50, 'Post', 'https://blog.naver.com/A0/2', '{교토}')",
    )
    .await;
    // The same person twice, a post that is not there, a line about another place.
    label(&db, 1, 1, "봄", "벚꽃", "(0, 1, NULL), (50, NULL, 'ours')").await;
    label(&db, 2, 2, "봄", "벚꽃", "(0, 2, NULL), (999, NULL, 'ours')").await;
    label(&db, 3, 3, "봄", "벚꽃", "(0, 3, NULL), (1, 104, NULL)").await;
    label(&db, 4, 4, "봄", "벚꽃", &two_lines(4)).await;
    label(&db, 5, 5, "봄", "벚꽃", &two_lines(5)).await;
    assert_eq!(seasonal(&picks(&db, "").await), ["봄 벚꽃: 4 5"]);
    assert_eq!(get(&db, "/v1/places/1").await["seasons"], json!([]));

    // The link of the second person goes away, or the post, or the batch.
    run(
        &db,
        "UPDATE tb_mentioned_place SET place_id = NULL WHERE id = 104",
    )
    .await;
    assert_eq!(get(&db, "/v1/places/4").await["seasons"], json!([]));
    run(
        &db,
        "UPDATE tb_mentioned_place SET place_id = 4 WHERE id = 104",
    )
    .await;
    assert_eq!(
        get(&db, "/v1/places/4").await["seasons"][0]["authorCount"],
        2
    );
    run(
        &db,
        "UPDATE tb_season_label SET undone_at = NOW() WHERE batch_id = 'b'",
    )
    .await;
    assert_eq!(get(&db, "/v1/places/4").await["seasons"], json!([]));
    // An undone label can be loaded again.
    label(&db, 6, 4, "봄", "벚꽃", &two_lines(4)).await;
    assert_eq!(
        get(&db, "/v1/places/4").await["seasons"][0]["line"],
        "label 6"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn the_top_view_lists_places_by_season(db: PgPool) {
    seed(&db).await;
    label(&db, 1, 21, "봄", "벚꽃", &two_lines(21)).await;
    assert_eq!(seasonal(&picks(&db, "").await), [""; 0], "one place only");
    label(&db, 2, 21, "가을", "단풍", &two_lines(21)).await;
    assert_eq!(seasonal(&picks(&db, "").await), [""; 0], "still one place");
    // A hotel is in no list, so it does not count either.
    label(&db, 3, 40, "봄", "벚꽃", &two_lines(40)).await;
    assert_eq!(seasonal(&picks(&db, "").await), [""; 0]);

    label(&db, 4, 2, "가을", "축제", &two_lines(2)).await;
    label(&db, 5, 2, "가을", "단풍", &two_lines(2)).await;
    label(&db, 6, 1, "가을", "단풍", &two_lines(1)).await;
    let groups = ["봄 벚꽃: 21", "가을 단풍: 1 2 21", "가을 축제: 2"];
    let body = picks(&db, "").await;
    assert_eq!(seasonal(&body), groups);
    assert_eq!(seasonal(&picks(&db, "page=1").await), groups);
    assert_eq!(picks(&db, "view=first").await["seasonal"], json!([]));

    // Place 21 is not in the chosen list. Its card is complete all the same.
    let places = body["places"].as_array().unwrap();
    assert!(places.iter().all(|p| p["id"] != 21));
    let later = picks(&db, "page=1").await;
    assert_eq!(body["seasonal"][0]["places"][0], *card(&later, 21));
    assert_eq!(
        body["seasonal"][0]["places"][0]["reason"]["text"],
        "line 21"
    );

    // A theme leaves the places that surely have it: only a hint makes place 2 one of it.
    let themed = picks(&db, "themes=자연/풍경").await;
    assert_eq!(seasonal(&themed), ["봄 벚꽃: 21", "가을 단풍: 1 21"]);
}

#[sqlx::test(migrations = "./migrations")]
async fn places_of_a_label_start_with_the_most_people_who_say_so(db: PgPool) {
    seed(&db).await;
    // 30 people name place 1 and two name 21 and 22, but three say that 22 is best in autumn.
    label(&db, 1, 1, "가을", "단풍", &two_lines(1)).await;
    label(&db, 2, 21, "가을", "단풍", &two_lines(21)).await;
    let three = format!("{}, (2, NULL, 'ours')", two_lines(22));
    label(&db, 3, 22, "가을", "단풍", &three).await;
    let body = picks(&db, "").await;
    assert_eq!(seasonal(&body), ["가을 단풍: 22 1 21"]);
    let counts = |key: fn(&Value) -> &Value| -> Vec<&Value> {
        let places = body["seasonal"][0]["places"].as_array().unwrap();
        places.iter().map(key).collect()
    };
    assert_eq!(counts(|p| &p["seasons"][0]["authorCount"]), [3, 2, 2]);
    assert_eq!(counts(|p| &p["authorCount"]), [2, 30, 2]);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_merged_place_brings_its_labels(db: PgPool) {
    seed(&db).await;
    label(&db, 1, 2, "봄", "벚꽃", "(0, 2, NULL), (1, 102, NULL)").await;
    label(&db, 2, 1, "봄", "벚꽃", "(2, 201, NULL), (3, 301, NULL)").await;
    run(&db, "INSERT INTO tb_place_redirect VALUES (2, 1)").await;
    for id in [1, 2] {
        let seasons = &get(&db, &format!("/v1/places/{id}")).await["seasons"];
        assert_eq!(seasons.as_array().unwrap().len(), 1);
        assert_eq!(seasons[0]["line"], "label 1");
        assert_eq!(seasons[0]["authorCount"], 4);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn the_tables_take_known_values_only(db: PgPool) {
    seed(&db).await;
    label(&db, 1, 1, "봄", "벚꽃", &two_lines(1)).await;
    let label = |season: &str, what: &str| {
        format!(
            "INSERT INTO tb_season_label (place_id, season, what, line, batch_id, decided_by)
             VALUES (1, '{season}', '{what}', 'x', 'c', 'test')"
        )
    };
    let evidence = |row: &str| format!("INSERT INTO tb_season_evidence VALUES (1, {row})");
    for refused in [
        label("봄", "벚꽃"),
        label("우기", "비"),
        label("봄", " "),
        evidence("2, NULL, NULL"),
        evidence("2, 201, 'both'"),
        evidence("0, 1, NULL"),
    ] {
        assert!(
            sqlx::query(&refused).execute(&db).await.is_err(),
            "{refused}"
        );
    }

    // A manual rollback deletes the row in `_sqlx_migrations`; upgrading again must not fail.
    let forget = format!("DELETE FROM _sqlx_migrations WHERE version = {SEASON_LABEL}");
    run(&db, &forget).await;
    MIGRATOR.run(&db).await.unwrap();
}
