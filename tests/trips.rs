//! Trips of an account and what happens when two devices change them.

mod common;

use axum::{
    body::Body,
    http::{header, Method, StatusCode},
};
use serde_json::{json, Value};
use sqlx::PgPool;

use common::{app, test_config, Browser, Reply};

async fn browser(db: &PgPool, email: &str) -> Browser {
    Browser::logged_in(app(db.clone(), test_config()), db, email).await
}

/// Two devices of one person
async fn devices(db: &PgPool) -> (Browser, Browser) {
    let device = browser(db, "user@example.com").await;
    (device.clone(), device)
}

fn trip(id: &str, name: &str) -> Value {
    json!({ "v": 1, "id": id, "name": name, "days": [[{ "id": 7, "lat": 35.5 }]] })
}

async fn save(device: &mut Browser, base_rev: i64, doc: &Value) -> Reply {
    let uri = format!("/v1/trips/{}", doc["id"].as_str().unwrap());
    let body = json!({ "baseRev": base_rev, "doc": doc });
    device.send(Method::PUT, &uri, body).await
}

async fn saved(device: &mut Browser, base_rev: i64, doc: &Value) -> i64 {
    let reply = save(device, base_rev, doc).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.body["rev"].as_i64().unwrap()
}

async fn delete(device: &mut Browser, id: &str, base_rev: i64) -> Reply {
    let uri = format!("/v1/trips/{id}?baseRev={base_rev}");
    device.send(Method::DELETE, &uri, json!({})).await
}

async fn trips(device: &mut Browser) -> Value {
    let reply = device.get("/v1/trips").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.body["trips"].clone()
}

#[track_caller]
fn assert_refused(reply: &Reply, status: StatusCode, code: &str) {
    assert_eq!(reply.status, status, "{}", reply.body);
    assert_eq!(reply.body["error_code"], code);
}

#[track_caller]
fn assert_conflict(reply: &Reply, rev: i64, doc: &Value) {
    assert_refused(reply, StatusCode::CONFLICT, "TRIP_CHANGED");
    assert_eq!((&reply.body["rev"], &reply.body["doc"]), (&json!(rev), doc));
}

#[sqlx::test(migrations = "./migrations")]
async fn trips_are_the_same_on_two_devices(db: PgPool) {
    let (mut phone, mut computer) = devices(&db).await;
    assert_eq!(trips(&mut phone).await, json!([]));

    let first = saved(&mut phone, 0, &trip("a", "오사카 😀")).await;
    let second = saved(&mut phone, 0, &trip("b-_9", "파리")).await;
    assert!(second > first);
    assert_eq!(
        trips(&mut computer).await,
        json!([
            { "id": "a", "rev": first, "doc": trip("a", "오사카 😀") },
            { "id": "b-_9", "rev": second, "doc": trip("b-_9", "파리") },
        ])
    );

    let third = saved(&mut computer, first, &trip("a", "교토")).await;
    assert!(third > second);
    // The answer got lost: the same request again changes nothing.
    assert_eq!(saved(&mut computer, first, &trip("a", "교토")).await, third);

    assert_eq!(
        delete(&mut computer, "a", third).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        delete(&mut computer, "a", third).await.status,
        StatusCode::NO_CONTENT
    );
    let left = trips(&mut phone).await;
    assert_eq!(left.as_array().unwrap().len(), 1);
    assert_eq!(left[0]["id"], "b-_9");
}

#[sqlx::test(migrations = "./migrations")]
async fn the_second_device_gets_what_the_first_one_wrote(db: PgPool) {
    let (mut phone, mut computer) = devices(&db).await;
    let base = saved(&mut phone, 0, &trip("a", "처음")).await;
    let newer = saved(&mut phone, base, &trip("a", "휴대폰")).await;

    for old in [0, base, newer + 1] {
        let reply = save(&mut computer, old, &trip("a", "컴퓨터")).await;
        assert_conflict(&reply, newer, &trip("a", "휴대폰"));
        let reply = delete(&mut computer, "a", old).await;
        assert_conflict(&reply, newer, &trip("a", "휴대폰"));
    }
    assert_eq!(trips(&mut phone).await[0]["doc"], trip("a", "휴대폰"));

    // Deleted there, changed here: the answer has what a new trip needs.
    delete(&mut phone, "a", newer).await;
    let reply = save(&mut computer, newer, &trip("a", "컴퓨터")).await;
    assert_conflict(&reply, 0, &Value::Null);
    let again = saved(&mut computer, 0, &trip("a", "컴퓨터")).await;
    assert!(again > newer + 1, "a revision was used twice");
}

#[sqlx::test(migrations = "./migrations")]
async fn only_one_of_two_changes_at_the_same_time_wins(db: PgPool) {
    let (mut phone, mut computer) = devices(&db).await;
    let mut rev = saved(&mut phone, 0, &trip("a", "처음")).await;
    for round in 0..10 {
        let from_phone = trip("a", &format!("휴대폰 {round}"));
        let from_computer = trip("a", &format!("컴퓨터 {round}"));
        let (p, c) = tokio::join!(
            tokio::spawn({
                let (mut phone, doc) = (phone.clone(), from_phone.clone());
                async move { save(&mut phone, rev, &doc).await }
            }),
            tokio::spawn({
                let (mut computer, doc) = (computer.clone(), from_computer.clone());
                async move { save(&mut computer, rev, &doc).await }
            }),
        );
        let (p, c) = (p.unwrap(), c.unwrap());
        let (won, lost, doc) = match p.status {
            StatusCode::OK => (p, c, from_phone),
            _ => (c, p, from_computer),
        };
        assert_eq!(won.status, StatusCode::OK, "{}", won.body);
        rev = won.body["rev"].as_i64().unwrap();
        assert_conflict(&lost, rev, &doc);
        assert_eq!(
            trips(&mut computer).await,
            json!([{ "id": "a", "rev": rev, "doc": doc }])
        );
    }

    // Different trips do not get in each other's way.
    let (phone_trip, computer_trip) = (trip("p", ""), trip("c", ""));
    let (p, c) = tokio::join!(
        saved(&mut phone, 0, &phone_trip),
        saved(&mut computer, 0, &computer_trip)
    );
    assert_ne!(p, c);
    assert_eq!(trips(&mut phone).await.as_array().unwrap().len(), 3);
}

#[sqlx::test(migrations = "./migrations")]
async fn trips_of_another_person_are_out_of_reach(db: PgPool) {
    let mut owner = browser(&db, "user@example.com").await;
    let mut other = browser(&db, "other@example.com").await;
    let rev = saved(&mut owner, 0, &trip("a", "비밀")).await;

    assert_eq!(trips(&mut other).await, json!([]));
    // For them there is no such trip, whatever they send.
    let reply = save(&mut other, rev, &trip("a", "바꿈")).await;
    assert_conflict(&reply, 0, &Value::Null);
    let reply = delete(&mut other, "a", rev).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    // The same ID is a trip of their own.
    saved(&mut other, 0, &trip("a", "내 것")).await;
    assert_eq!(
        trips(&mut owner).await,
        json!([{ "id": "a", "rev": rev, "doc": trip("a", "비밀") }])
    );

    owner.cookie = None;
    for reply in [
        owner.get("/v1/trips").await,
        save(&mut owner, rev, &trip("a", "바꿈")).await,
        delete(&mut owner, "a", rev).await,
    ] {
        assert_refused(&reply, StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
        assert!(!reply.body.to_string().contains("비밀"));
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn unchanged_trips_are_not_sent_again(db: PgPool) {
    let mut owner = browser(&db, "user@example.com").await;
    let mut other = browser(&db, "other@example.com").await;
    let rev = saved(&mut owner, 0, &trip("a", "")).await;
    assert_eq!(saved(&mut other, 0, &trip("a", "")).await, rev);

    let etag = owner.get("/v1/trips").await.headers[header::ETAG].clone();
    let etag = etag.to_str().unwrap().to_owned();
    // nginx makes it weak when it compresses.
    for known in [etag.clone(), format!("W/{etag}"), format!("\"x\", {etag}")] {
        let request = owner
            .builder(Method::GET, "/v1/trips")
            .header(header::IF_NONE_MATCH, &known);
        let reply = owner.request(request, Body::empty()).await;
        assert_eq!(reply.status, StatusCode::NOT_MODIFIED, "{known}");
        assert_eq!(reply.headers[header::ETAG], etag);
    }
    // The other person has the same number of changes and still gets an answer.
    let request = other
        .builder(Method::GET, "/v1/trips")
        .header(header::IF_NONE_MATCH, &etag);
    let reply = other.request(request, Body::empty()).await;
    assert_eq!(reply.status, StatusCode::OK);

    delete(&mut owner, "a", rev).await;
    let request = owner
        .builder(Method::GET, "/v1/trips")
        .header(header::IF_NONE_MATCH, &etag);
    let reply = owner.request(request, Body::empty()).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["trips"], json!([]));
}

#[sqlx::test(migrations = "./migrations")]
async fn trips_have_limits(db: PgPool) {
    let mut device = browser(&db, "user@example.com").await;
    let text = |bytes: usize| {
        let empty = trip("a", "").to_string().len();
        trip("a", &"x".repeat(bytes - empty))
    };
    let rev = saved(&mut device, 0, &text(128 * 1024)).await;
    for bytes in [128 * 1024 + 1, 300 * 1024] {
        let reply = save(&mut device, rev, &text(bytes)).await;
        assert_refused(&reply, StatusCode::PAYLOAD_TOO_LARGE, "TOO_LARGE");
    }

    // 16 of these fit in 2 MB, 17 do not.
    for i in 1..16 {
        let mut doc = text(128 * 1024);
        doc["id"] = json!(format!("a{i}"));
        saved(
            &mut device,
            0,
            &json!({ "v": 1, "id": doc["id"], "name": doc["name"] }),
        )
        .await;
    }
    let mut doc = text(128 * 1024);
    doc["id"] = json!("z");
    let reply = save(&mut device, 0, &doc).await;
    assert_refused(&reply, StatusCode::UNPROCESSABLE_ENTITY, "TRIPS_TOO_LARGE");
    // One that is there can still get smaller.
    saved(&mut device, rev, &trip("a", "")).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn an_account_has_at_most_100_trips(db: PgPool) {
    let mut device = browser(&db, "user@example.com").await;
    sqlx::query(
        "INSERT INTO tb_user_trip (user_id, id, rev, doc)
         SELECT u.id, 't' || i, i, jsonb_build_object('v', 1, 'id', 't' || i)
         FROM tb_user u, generate_series(1, 99) i",
    )
    .execute(&db)
    .await
    .unwrap();
    // At the same time, for the last free place
    let mut same = device.clone();
    let (x, y) = (trip("x", ""), trip("y", ""));
    let (a, b) = tokio::join!(save(&mut device, 0, &x), save(&mut same, 0, &y));
    let (won, lost) = match a.status {
        StatusCode::OK => (a, b),
        _ => (b, a),
    };
    assert_eq!(won.status, StatusCode::OK);
    assert_refused(&lost, StatusCode::UNPROCESSABLE_ENTITY, "TOO_MANY_TRIPS");
    saved(&mut device, 1, &trip("t1", "changed")).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn an_old_page_cannot_overwrite_a_newer_format(db: PgPool) {
    let (mut old, mut new) = devices(&db).await;
    let mut doc = trip("a", "");
    doc["v"] = json!(2);
    let rev = saved(&mut new, 0, &doc).await;
    for base in [0, rev] {
        let reply = save(&mut old, base, &trip("a", "")).await;
        assert_refused(&reply, StatusCode::UNPROCESSABLE_ENTITY, "OLD_TRIP_VERSION");
    }
    doc["v"] = json!(3);
    saved(&mut new, rev, &doc).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn what_is_no_trip_is_refused(db: PgPool) {
    let mut device = browser(&db, "user@example.com").await;
    let long = "x".repeat(41);
    for (id, doc) in [
        ("a", json!({ "id": "a" })),
        ("a", json!({ "id": "a", "v": 0 })),
        ("a", json!({ "id": "a", "v": "1" })),
        ("a", json!({ "id": "b", "v": 1 })),
        ("a", json!({ "v": 1 })),
        ("a", json!([])),
        ("a", json!("a")),
        ("a%20b", json!({ "id": "a b", "v": 1 })),
        (&long, json!({ "id": long, "v": 1 })),
        ("a", json!({ "id": "a", "v": 1, "name": "a\0b" })),
    ] {
        let body = json!({ "baseRev": 0, "doc": doc });
        let reply = device
            .send(Method::PUT, &format!("/v1/trips/{id}"), body)
            .await;
        assert_refused(&reply, StatusCode::BAD_REQUEST, "BAD_REQUEST");
    }
    let doc = trip("a", "");
    let reply = device
        .send(Method::PUT, "/v1/trips/a", json!({ "doc": doc }))
        .await;
    assert_refused(&reply, StatusCode::BAD_REQUEST, "BAD_REQUEST");
    let reply = device.send(Method::DELETE, "/v1/trips/a", json!({})).await;
    assert_refused(&reply, StatusCode::BAD_REQUEST, "BAD_REQUEST");
    assert_eq!(trips(&mut device).await, json!([]));
}
