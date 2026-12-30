//! Consent to advertising mail: history, results by mail, and the withdrawal without a login.

mod common;

use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
    Router,
};
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use sqlx::PgPool;

use backend::services::{consent, letter::korean_date};
use common::{app_with_mail, post::Post, send, Browser, Reply};

const EMAIL: &str = "user@example.com";

/// An account with a proven address
async fn setup(db: &PgPool) -> (Post, Browser) {
    let inbox = Post::start().await;
    let browser = Browser::logged_in(app_with_mail(db, inbox.mailer()), db, EMAIL).await;
    run(db, "UPDATE tb_user SET email_verified_at = NOW()").await;
    (inbox, browser)
}

async fn run(db: &PgPool, sql: &str) {
    sqlx::raw_sql(sql).execute(db).await.unwrap();
}

async fn change(browser: &mut Browser, body: Value) -> Reply {
    browser.send(Method::PUT, "/v1/me/ad-consent", body).await
}

async fn decide(browser: &mut Browser, agreed: bool) -> Reply {
    let version = consent::WORDING_VERSION;
    change(browser, json!({ "agreed": agreed, "version": version })).await
}

async fn history(db: &PgPool) -> Vec<(bool, String, String)> {
    sqlx::query_as("SELECT agreed, wording, source FROM tb_ad_consent ORDER BY id")
        .fetch_all(db)
        .await
        .unwrap()
}

/// Opens or sends a link the way a mail program does.
async fn open(app: &Router, method: Method, url: &str) -> (StatusCode, String) {
    let request = Request::builder()
        .method(method)
        .uri(url.strip_prefix("https://aurora.sosin.biz").unwrap())
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from("List-Unsubscribe=One-Click"))
        .unwrap();
    let response = send(app.clone(), request).await;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[sqlx::test(migrations = "./migrations")]
async fn a_consent_with_the_sign_up_is_answered_with_the_welcome(db: PgPool) {
    let inbox = Post::start().await;
    let mailer = inbox.mailer();
    let mut browser = Browser::new(app_with_mail(&db, mailer.clone()));
    let shown = browser.get("/v1/ad-consent").await.body;
    assert!(shown["text"]
        .as_str()
        .unwrap()
        .contains("광고성 정보 수신 동의"));

    let sign_up = |version: Value| json!({ "email": EMAIL, "password": "correct horse", "adConsentVersion": version });
    let uri = "/v1/auth/signup";
    let reply = browser.send(Method::POST, uri, sign_up(json!(99))).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(reply.body["error_code"], "OLD_CONSENT_TEXT");
    let body = sign_up(shown["version"].clone());
    let sent = browser.send(Method::POST, uri, body).await;
    let code = inbox.last_code(1).await;
    // The person agreed yesterday evening and types a code today.
    run(
        &db,
        "UPDATE tb_mail_code SET created_at = NOW() - interval '20 hours'",
    )
    .await;
    let body = json!({ "requestId": sent.body["requestId"], "code": code });
    let uri = "/v1/auth/signup/verify";
    let reply = browser.send(Method::POST, uri, body).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["adConsent"], true);
    let decided_at = reply.body["adConsentChangedAt"].as_str().unwrap();
    let decided_at: DateTime<Utc> = decided_at.parse().unwrap();
    assert!(Utc::now() - decided_at > Duration::hours(19));
    let text = shown["text"].as_str().unwrap().to_owned();
    assert_eq!(history(&db).await, [(true, text, "signup".to_owned())]);

    // Once, also when the task runs again
    for _ in 0..2 {
        consent::send_notices(&db, &mailer).await.unwrap();
    }
    let text = inbox.wait_for(2).await[1].text();
    for part in ["가입이 완료됐어요", "동의하셨고", &korean_date(decided_at)] {
        assert!(text.contains(part), "{part}\n{text}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn every_decision_is_kept_and_answered(db: PgPool) {
    let (inbox, mut browser) = setup(&db).await;
    let mailer = inbox.mailer();
    // Nothing to withdraw
    let reply = change(&mut browser, json!({ "agreed": false })).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body["adConsentChangedAt"], Value::Null);
    let reply = change(&mut browser, json!({ "agreed": true })).await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);

    // The second one of a kind changes nothing.
    for (agreed, rows) in [(true, 1), (true, 1), (false, 2), (false, 2)] {
        let reply = decide(&mut browser, agreed).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert_eq!(reply.body["adConsent"], agreed);
        assert_eq!(browser.get("/v1/me").await.body, reply.body);
        assert_eq!(history(&db).await.len(), rows);
    }
    let text = consent::WORDING.to_owned();
    let expected = [
        (true, text.clone(), "account".to_owned()),
        (false, text, "account".to_owned()),
    ];
    assert_eq!(history(&db).await, expected);

    // A failure ends this run. It is tried again after some hours, the others in the next run.
    inbox.refuse(&["550 no"]);
    consent::send_notices(&db, &mailer).await.unwrap();
    assert!(inbox.received().is_empty());
    consent::send_notices(&db, &mailer).await.unwrap();
    let text = inbox.wait_for(1).await[0].text();
    assert!(text.contains("철회하셨고"), "{text}");
    run(
        &db,
        "UPDATE tb_ad_consent SET notice_tried_at = NOW() - interval '7 hours'",
    )
    .await;
    consent::send_notices(&db, &mailer).await.unwrap();
    let text = inbox.wait_for(2).await[1].text();
    assert!(text.contains("동의하셨고"), "{text}");
    // The 14 days are over.
    run(
        &db,
        "UPDATE tb_ad_consent SET notified_at = NULL, notice_tried_at = NULL,
             decided_at = NOW() - interval '15 days'",
    )
    .await;
    consent::send_notices(&db, &mailer).await.unwrap();
    assert_eq!(inbox.received().len(), 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn agreeing_has_a_limit_but_withdrawing_has_none(db: PgPool) {
    let (_inbox, mut browser) = setup(&db).await;
    for _ in 0..5 {
        for agreed in [true, false] {
            let reply = decide(&mut browser, agreed).await;
            assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        }
    }
    let reply = decide(&mut browser, true).await;
    assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
    let reply = decide(&mut browser, false).await;
    assert_eq!(reply.status, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn an_address_that_nobody_proved_cannot_consent(db: PgPool) {
    let (_inbox, mut browser) = setup(&db).await;
    run(&db, "UPDATE tb_user SET email_verified_at = NULL").await;
    let reply = decide(&mut browser, true).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.body["error_code"], "EMAIL_NOT_VERIFIED");
    assert!(history(&db).await.is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn the_link_of_a_mail_withdraws_without_a_login(db: PgPool) {
    let (inbox, mut browser) = setup(&db).await;
    let app = browser.app.clone();
    decide(&mut browser, true).await;
    consent::send_notices(&db, &inbox.mailer()).await.unwrap();
    let text = inbox.wait_for(1).await[0].text();
    let start = text.find("https://aurora.sosin.biz/v1/").unwrap();
    let url = text[start..].split_whitespace().next().unwrap();

    // Opening it changes nothing: mail filters do that too.
    let (status, page) = open(&app, Method::GET, url).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("<form method=\"post\">") && page.contains("Unsubscribe"));
    assert_eq!(history(&db).await.len(), 1);
    for _ in 0..2 {
        let (status, page) = open(&app, Method::POST, url).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("철회하셨고"), "{page}");
    }
    let rows = history(&db).await;
    assert_eq!((rows.len(), rows[1].0, &*rows[1].2), (2, false, "link"));
    assert_eq!(browser.get("/v1/me").await.body["adConsent"], false);

    let (base, token) = url.split_once("token=").unwrap();
    let other = token.replace(|c: char| c.is_ascii_hexdigit(), "0");
    for wrong in ["", "x", &other, &"-".repeat(36), "%00"] {
        for method in [Method::GET, Method::POST] {
            let (status, _) = open(&app, method, &format!("{base}token={wrong}")).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{wrong}");
        }
    }
    let (status, _) = open(&app, Method::POST, base.trim_end_matches('?')).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
