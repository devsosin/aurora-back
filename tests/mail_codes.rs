//! Sign-up and new passwords with a code from a mail. The mail server is a fake on this machine.

mod common;

use axum::http::{header, Method, StatusCode};
use serde_json::{json, Value};
use sqlx::PgPool;

use backend::services::mail_code;
use common::{app, app_with_mail, post::Post, test_config, Browser, Reply};

const EMAIL: &str = "user@example.com";
const PASSWORD: &str = "correct horse";

async fn setup(db: &PgPool) -> (Post, Browser) {
    let inbox = Post::start().await;
    let browser = Browser::new(app_with_mail(db, inbox.mailer()));
    (inbox, browser)
}

async fn post(browser: &mut Browser, uri: &str, body: Value) -> Reply {
    browser.send(Method::POST, uri, body).await
}

async fn sign_up(browser: &mut Browser, email: &str, password: &str) -> Reply {
    let body = json!({ "email": email, "password": password });
    post(browser, "/v1/auth/signup", body).await
}

async fn resend(browser: &mut Browser, id: &Value) -> Reply {
    let body = json!({ "requestId": id });
    post(browser, "/v1/auth/signup/resend", body).await
}

async fn verify(browser: &mut Browser, id: &Value, code: &str) -> Reply {
    let body = json!({ "requestId": id, "code": code });
    post(browser, "/v1/auth/signup/verify", body).await
}

async fn ask_for_password(browser: &mut Browser, email: &str) -> Reply {
    post(browser, "/v1/auth/password-code", json!({ "email": email })).await
}

async fn reset(browser: &mut Browser, id: &Value, code: &str, password: &str) -> Reply {
    let body = json!({ "requestId": id, "code": code, "newPassword": password });
    post(browser, "/v1/auth/password-reset", body).await
}

async fn log_in(browser: &mut Browser, email: &str, password: &str) -> StatusCode {
    let body = json!({ "email": email, "password": password });
    post(browser, "/v1/auth/login", body).await.status
}

#[track_caller]
fn assert_sent(reply: &Reply) -> Value {
    assert_eq!(reply.status, StatusCode::ACCEPTED, "{}", reply.body);
    assert_eq!(reply.body.as_object().unwrap().len(), 2);
    assert_eq!(reply.body["expiresIn"], 600);
    assert_eq!(reply.body["requestId"].as_str().unwrap().len(), 64);
    assert!(!reply.headers.contains_key(header::SET_COOKIE));
    reply.body["requestId"].clone()
}

#[track_caller]
fn assert_refused(reply: &Reply, status: StatusCode, code: &str) {
    assert_eq!(reply.status, status, "{}", reply.body);
    assert_eq!(reply.body["error_code"], code);
    assert!(!reply.headers.contains_key(header::SET_COOKIE));
}

#[track_caller]
fn assert_wrong_code(reply: &Reply, tries_left: i64) {
    assert_refused(reply, StatusCode::UNPROCESSABLE_ENTITY, "WRONG_CODE");
    assert_eq!(reply.body["triesLeft"], tries_left);
}

#[track_caller]
fn assert_expired(reply: &Reply) {
    assert_refused(reply, StatusCode::GONE, "CODE_EXPIRED");
}

fn other_code(code: &str) -> String {
    format!("{:06}", (code.parse::<u32>().unwrap() + 1) % 1_000_000)
}

async fn count(db: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(db)
        .await
        .unwrap()
}

/// Makes the waiting code look older.
async fn age(db: &PgPool, column: &str, minutes: i32) {
    let sql = format!("UPDATE tb_mail_code SET {column} = NOW() - make_interval(mins => $1)");
    sqlx::query(&sql).bind(minutes).execute(db).await.unwrap();
}

/// An account from before: nobody proved its address.
async fn old_account(db: &PgPool, email: &str, password: Option<&str>) {
    let hash = password.map(|password| bcrypt::hash(password, bcrypt::DEFAULT_COST).unwrap());
    sqlx::query(
        "INSERT INTO tb_user (email, oauth_provider, oauth_id, nickname, password_hash)
         VALUES ($1, 'google', $1, 'tester', $2)",
    )
    .bind(email)
    .bind(hash)
    .execute(db)
    .await
    .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn an_account_exists_only_after_the_code(db: PgPool) {
    let (inbox, mut browser) = setup(&db).await;
    let id = assert_sent(&sign_up(&mut browser, " User@Example.com ", PASSWORD).await);
    assert_eq!(count(&db, "tb_user").await, 0);
    assert_eq!(count(&db, "tb_user_session").await, 0);
    let status = log_in(&mut browser, EMAIL, PASSWORD).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let code = inbox.last_code(1).await;
    assert_eq!(inbox.received()[0].to, EMAIL);
    // Only hashes are stored, and not the one of the code alone: that would be quick to find.
    let (id_is_hash, code_is_simple_hash): (bool, bool) = sqlx::query_as(
        "SELECT id_hash = sha256($1::bytea), code_hash = sha256($2::bytea) FROM tb_mail_code",
    )
    .bind(id.as_str().unwrap().as_bytes())
    .bind(code.as_bytes())
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(id_is_hash && !code_is_simple_hash);

    assert_wrong_code(&verify(&mut browser, &id, &other_code(&code)).await, 4);
    let spaced = format!(" {} {} ", &code[..3], &code[3..]);
    let reply = verify(&mut browser, &id, &spaced).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert_eq!(reply.body["email"], EMAIL);
    assert_eq!(browser.get("/v1/me").await.body, reply.body);
    assert_eq!(count(&db, "tb_mail_code").await, 0);
    // Only once
    assert_expired(&verify(&mut browser, &id, &code).await);

    let welcome = &inbox.wait_for(2).await[1];
    assert_eq!(welcome.to, EMAIL);
    let text = welcome.text();
    assert!(text.contains("가입이 완료됐어요"), "{text}");
    assert!(!text.contains("광고"), "{text}");
    assert_eq!(log_in(&mut browser, EMAIL, PASSWORD).await, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn five_wrong_codes_need_a_new_one(db: PgPool) {
    let (inbox, mut browser) = setup(&db).await;
    let id = assert_sent(&sign_up(&mut browser, EMAIL, PASSWORD).await);
    let code = inbox.last_code(1).await;
    // At the same time, so that none can slip through
    let tries = (0..8).map(|_| {
        let (mut browser, id, code) = (browser.clone(), id.clone(), other_code(&code));
        tokio::spawn(async move { verify(&mut browser, &id, &code).await.body })
    });
    let mut wrong = 0;
    for reply in tries.collect::<Vec<_>>() {
        wrong += usize::from(reply.await.unwrap()["error_code"] == "WRONG_CODE");
    }
    assert_eq!(wrong, 5);
    assert_expired(&verify(&mut browser, &id, &code).await);

    let again = assert_sent(&resend(&mut browser, &id).await);
    assert_eq!(again, id);
    let new_code = inbox.last_code(2).await;
    if new_code != code {
        assert_wrong_code(&verify(&mut browser, &id, &code).await, 4);
    }
    let reply = verify(&mut browser, &id, &new_code).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
}

#[sqlx::test(migrations = "./migrations")]
async fn codes_and_sign_ups_end_by_themselves(db: PgPool) {
    let (inbox, mut browser) = setup(&db).await;
    let id = assert_sent(&sign_up(&mut browser, EMAIL, PASSWORD).await);
    let code = inbox.last_code(1).await;
    age(&db, "code_at", 11).await;
    assert_expired(&verify(&mut browser, &id, &code).await);
    age(&db, "code_at", 9).await;
    assert_wrong_code(&verify(&mut browser, &id, &other_code(&code)).await, 4);

    age(&db, "created_at", 22 * 60).await;
    mail_code::delete_old(&db).await.unwrap();
    assert_eq!(count(&db, "tb_mail_code").await, 1);
    // An hour before a day is over, because it is removed once an hour
    age(&db, "created_at", 23 * 60 + 1).await;
    assert_expired(&verify(&mut browser, &id, &code).await);
    assert_expired(&resend(&mut browser, &id).await);
    mail_code::delete_old(&db).await.unwrap();
    assert_eq!(count(&db, "tb_mail_code").await, 0);
}

/// Someone else signs up with the address of a person who is doing the same.
#[sqlx::test(migrations = "./migrations")]
async fn a_code_works_only_where_it_was_asked_for(db: PgPool) {
    let (inbox, mut person) = setup(&db).await;
    let mut other = person.clone();
    let mine = assert_sent(&sign_up(&mut person, EMAIL, PASSWORD).await);
    let my_code = inbox.last_code(1).await;
    let theirs = assert_sent(&sign_up(&mut other, EMAIL, "password of other").await);
    let their_code = inbox.last_code(2).await;
    if my_code != their_code {
        for (id, code) in [(&mine, &their_code), (&theirs, &my_code)] {
            assert_wrong_code(&verify(&mut person, id, code).await, 4);
        }
    }
    let reply = verify(&mut person, &mine, &my_code).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    let reply = verify(&mut other, &theirs, &their_code).await;
    assert_refused(&reply, StatusCode::CONFLICT, "EMAIL_TAKEN");
    assert_eq!(count(&db, "tb_user").await, 1);
    assert_eq!(log_in(&mut person, EMAIL, PASSWORD).await, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn only_the_mail_tells_that_an_account_exists(db: PgPool) {
    old_account(&db, "Old@Example.com", Some(PASSWORD)).await;
    let (inbox, mut browser) = setup(&db).await;
    let id = assert_sent(&sign_up(&mut browser, "old@example.com", PASSWORD).await);
    let text = inbox.wait_for(1).await[0].text();
    assert!(text.contains("계정이 이미 있어요"), "{text}");
    for left in (0..5).rev() {
        assert_wrong_code(&verify(&mut browser, &id, "000000").await, left);
    }
    assert_expired(&verify(&mut browser, &id, "000000").await);
    assert_sent(&resend(&mut browser, &id).await);
    assert_eq!(count(&db, "tb_user").await, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_new_password_ends_every_other_session(db: PgPool) {
    old_account(&db, "Old@Example.com", Some(PASSWORD)).await;
    let (inbox, mut browser) = setup(&db).await;
    let mut there = browser.clone();
    let status = log_in(&mut there, "old@example.com", PASSWORD).await;
    assert_eq!(status, StatusCode::OK);
    let me = there.get("/v1/me").await;
    assert_eq!(me.body["emailVerified"], false);
    // Someone tries too many passwords: the owner gets in all the same.
    for _ in 0..10 {
        log_in(&mut there.clone(), "old@example.com", "wrong password").await;
    }

    let id = assert_sent(&ask_for_password(&mut browser, " OLD@example.com").await);
    let code = inbox.last_code(1).await;
    // To the address of the account, not to what was typed
    assert_eq!(inbox.received()[0].to, "Old@Example.com");
    let reply = reset(&mut browser, &id, &code, "short").await;
    assert_refused(
        &reply,
        StatusCode::UNPROCESSABLE_ENTITY,
        "PASSWORD_TOO_SHORT",
    );
    let wrong = other_code(&code);
    assert_wrong_code(&reset(&mut browser, &id, &wrong, "new password").await, 4);
    // The code of one purpose is of no use for the other.
    assert_expired(&verify(&mut browser, &id, &code).await);
    assert_eq!(there.get("/v1/me").await.status, StatusCode::OK);

    let reply = reset(&mut browser, &id, &code, "new password").await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["emailVerified"], true);
    assert_eq!(browser.get("/v1/me").await.body, reply.body);
    assert_eq!(there.get("/v1/me").await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(count(&db, "tb_user_session").await, 1);
    assert_expired(&reset(&mut browser, &id, &code, "again a new one").await);
    let old = log_in(&mut there, "old@example.com", PASSWORD).await;
    let new = log_in(&mut there, "old@example.com", "new password").await;
    assert_eq!((old, new), (StatusCode::UNAUTHORIZED, StatusCode::OK));
}

#[sqlx::test(migrations = "./migrations")]
async fn a_changed_password_ends_a_code_asked_before(db: PgPool) {
    old_account(&db, EMAIL, Some(PASSWORD)).await;
    let (inbox, mut browser) = setup(&db).await;
    assert_eq!(log_in(&mut browser, EMAIL, PASSWORD).await, StatusCode::OK);
    let id = assert_sent(&ask_for_password(&mut browser, EMAIL).await);
    let code = inbox.last_code(1).await;
    let body = json!({ "password": PASSWORD, "newPassword": "new password" });
    let reply = post(&mut browser, "/v1/me/password", body).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    assert_expired(&reset(&mut browser, &id, &code, "third password").await);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_social_account_gets_its_first_password(db: PgPool) {
    old_account(&db, EMAIL, None).await;
    let (inbox, mut browser) = setup(&db).await;
    let id = assert_sent(&ask_for_password(&mut browser, EMAIL).await);
    let code = inbox.last_code(1).await;
    let reply = reset(&mut browser, &id, &code, PASSWORD).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.body["emailVerified"], true);
    assert_eq!(log_in(&mut browser, EMAIL, PASSWORD).await, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn an_unknown_address_gets_the_same_answers(db: PgPool) {
    let (inbox, mut browser) = setup(&db).await;
    let id = assert_sent(&ask_for_password(&mut browser, "nobody@example.com").await);
    assert_wrong_code(&reset(&mut browser, &id, "000000", PASSWORD).await, 4);
    assert!(inbox.received().is_empty());
    // The server was asked, as for a known one.
    assert_eq!(inbox.connections(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn nobody_can_be_flooded(db: PgPool) {
    let (inbox, mut browser) = setup(&db).await;
    // Spellings of one mailbox, from many places
    let mut last = Value::Null;
    for (i, email) in [
        "ab@gmail.com",
        "a.b@gmail.com",
        "ab+1@gmail.com",
        "ab+2@gmail.com",
        "ab@googlemail.com",
    ]
    .iter()
    .enumerate()
    {
        browser.ip = format!("198.51.100.{i}");
        last = assert_sent(&sign_up(&mut browser, email, PASSWORD).await);
    }
    for reply in [
        sign_up(&mut browser, "a.b+3@gmail.com", PASSWORD).await,
        resend(&mut browser, &last).await,
    ] {
        assert_refused(&reply, StatusCode::TOO_MANY_REQUESTS, "TOO_MANY_ATTEMPTS");
        assert!(reply.body["message"].as_str().unwrap().contains("24시간"));
    }
    // It does not keep the owner from a new password, which has its own limit.
    for _ in 0..5 {
        assert_sent(&ask_for_password(&mut browser, "ab@gmail.com").await);
    }
    let reply = ask_for_password(&mut browser, "ab@gmail.com").await;
    assert_refused(&reply, StatusCode::TOO_MANY_REQUESTS, "TOO_MANY_ATTEMPTS");
    assert_eq!(inbox.received().len(), 5);

    // One place, many mailboxes
    browser.ip = "198.51.100.99".to_owned();
    for i in 0..20 {
        assert_sent(&ask_for_password(&mut browser, &format!("{i}@example.com")).await);
    }
    let reply = ask_for_password(&mut browser, "20@example.com").await;
    assert_refused(&reply, StatusCode::TOO_MANY_REQUESTS, "TOO_MANY_ATTEMPTS");
}

#[sqlx::test(migrations = "./migrations")]
async fn a_failed_mail_can_be_sent_again(db: PgPool) {
    let (inbox, mut browser) = setup(&db).await;
    inbox.refuse(&["451 later", "451 later"]);
    let reply = sign_up(&mut browser, EMAIL, PASSWORD).await;
    assert_refused(&reply, StatusCode::SERVICE_UNAVAILABLE, "MAIL_FAILED");
    assert_eq!(count(&db, "tb_mail_code").await, 0);
    let id = assert_sent(&sign_up(&mut browser, EMAIL, PASSWORD).await);

    inbox.refuse(&["550 no"]);
    let reply = resend(&mut browser, &id).await;
    assert_refused(&reply, StatusCode::SERVICE_UNAVAILABLE, "MAIL_FAILED");
    assert_sent(&resend(&mut browser, &id).await);
    let code = inbox.last_code(2).await;
    let reply = verify(&mut browser, &id, &code).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
}

#[sqlx::test(migrations = "./migrations")]
async fn without_mail_only_sign_up_and_new_passwords_are_closed(db: PgPool) {
    old_account(&db, EMAIL, Some(PASSWORD)).await;
    let mut browser = Browser::new(app(db.clone(), test_config()));
    for email in [EMAIL, "new@example.com"] {
        let reply = sign_up(&mut browser, email, PASSWORD).await;
        assert_refused(&reply, StatusCode::SERVICE_UNAVAILABLE, "SIGNUP_CLOSED");
        let reply = ask_for_password(&mut browser, email).await;
        assert_refused(&reply, StatusCode::SERVICE_UNAVAILABLE, "MAIL_CLOSED");
    }
    assert_eq!(log_in(&mut browser, EMAIL, PASSWORD).await, StatusCode::OK);
}
