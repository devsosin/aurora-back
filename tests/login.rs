//! Accounts with e-mail and password, and their sessions.

mod common;

use std::{
    process::{Command, Output},
    time::Duration,
};

use axum::{
    body::Body,
    http::{header, Method, StatusCode},
};
use serde_json::{json, Value};
use sqlx::PgPool;

use common::{app, test_config, Browser, Reply, ORIGIN};

const EMAIL: &str = "user@example.com";
const PASSWORD: &str = "correct horse";

fn browser(db: &PgPool) -> Browser {
    Browser::new(app(db.clone(), test_config()))
}

async fn post(browser: &mut Browser, uri: &str, body: Value) -> Reply {
    browser.send(Method::POST, uri, body).await
}

async fn sign_up(browser: &mut Browser, email: &str) -> Reply {
    let body = json!({ "email": email, "password": PASSWORD });
    post(browser, "/v1/auth/signup", body).await
}

async fn log_in(browser: &mut Browser, email: &str, password: &str) -> Reply {
    let body = json!({ "email": email, "password": password });
    post(browser, "/v1/auth/login", body).await
}

#[track_caller]
fn assert_refused(reply: &Reply, status: StatusCode, code: &str) {
    assert_eq!(reply.status, status, "{}", reply.body);
    assert_eq!(reply.body["error_code"], code);
    assert!(reply.body["message"].is_string());
}

async fn count(db: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(db)
        .await
        .unwrap()
}

/// An account from before this login.
async fn old_account(db: &PgPool, email: &str, provider: &str, password: Option<&str>) {
    let hash = password.map(|password| bcrypt::hash(password, bcrypt::DEFAULT_COST).unwrap());
    sqlx::query(
        "INSERT INTO tb_user (email, oauth_provider, oauth_id, nickname, password_hash)
         VALUES ($1, $2, $1, 'tester', $3)",
    )
    .bind(email)
    .bind(provider)
    .bind(hash)
    .execute(db)
    .await
    .unwrap();
}

async fn run_command(db: &PgPool, args: &[&str]) -> Output {
    let server = std::env::var("DATABASE_URL").unwrap();
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(db)
        .await
        .unwrap();
    let url = format!("{}/{name}", server.rsplit_once('/').unwrap().0);
    let mut command = Command::new(env!("CARGO_BIN_EXE_backend"));
    let settings = [
        ("DATABASE_URL", url.as_str()),
        // Removed ones that the server may still have
        ("JWT_SECRET", ""),
        ("LOGIN_PROVIDERS", "other"),
    ];
    Command::envs(&mut command, settings);
    // Away from the repository, so that no local settings file is read.
    command.current_dir(std::env::temp_dir()).args(args);
    command.output().unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn sign_up_log_out_and_log_in(db: PgPool) {
    let mut browser = browser(&db);
    let signed_up = sign_up(&mut browser, "  User@Example.com ").await;
    assert_eq!(signed_up.status, StatusCode::CREATED, "{}", signed_up.body);
    let account = signed_up.body.clone();
    assert_eq!(account["email"], EMAIL);
    assert!(account["accountId"].is_i64());
    assert_eq!(account.as_object().unwrap().len(), 2);

    let cookie = signed_up.headers[header::SET_COOKIE].to_str().unwrap();
    let (pair, attributes) = cookie.split_once("; ").unwrap();
    assert_eq!(
        attributes,
        "HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=31536000"
    );
    let token = pair.strip_prefix("__Host-aurora_session=").unwrap();
    assert_eq!(token.len(), 64);

    let is_hash: bool = sqlx::query_scalar(
        "SELECT token_hash = sha256(convert_to($1, 'UTF8')) FROM tb_user_session",
    )
    .bind(token)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(is_hash);

    let me = browser.get("/v1/me").await;
    assert_eq!((me.status, &me.body), (StatusCode::OK, &account));
    assert_eq!(me.headers[header::CACHE_CONTROL], "no-store");

    let before = browser.clone();
    let out = post(&mut browser, "/v1/auth/logout", json!({})).await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);
    assert_eq!(browser.cookie, None);
    // The old cookie is of no use to someone who has copied it.
    let me = before.clone().get("/v1/me").await;
    assert_refused(&me, StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    // Again, without a session
    let out = post(&mut browser, "/v1/auth/logout", json!({})).await;
    assert_eq!(out.status, StatusCode::NO_CONTENT);

    let back = log_in(&mut browser, " USER@example.com", PASSWORD).await;
    assert_eq!((back.status, &back.body), (StatusCode::OK, &account));
    assert_ne!(browser.cookie, before.cookie);
    assert_eq!(browser.get("/v1/me").await.status, StatusCode::OK);
}

#[sqlx::test(migrations = "./migrations")]
async fn sign_up_refuses_what_cannot_work(db: PgPool) {
    let mut browser = browser(&db);
    for (email, password, code) in [
        ("user", PASSWORD, "INVALID_EMAIL"),
        (EMAIL, "1234567", "PASSWORD_TOO_SHORT"),
        (EMAIL, &"x".repeat(73), "PASSWORD_TOO_LONG"),
    ] {
        let body = json!({ "email": email, "password": password });
        let reply = post(&mut browser, "/v1/auth/signup", body).await;
        assert_refused(&reply, StatusCode::UNPROCESSABLE_ENTITY, code);
    }
    for body in [json!({}), json!({ "email": EMAIL }), json!([])] {
        let reply = post(&mut browser, "/v1/auth/signup", body).await;
        assert_refused(&reply, StatusCode::BAD_REQUEST, "BAD_REQUEST");
    }
    let body = json!({ "email": EMAIL, "password": "x".repeat(5000) });
    let reply = post(&mut browser, "/v1/auth/signup", body).await;
    assert_refused(&reply, StatusCode::PAYLOAD_TOO_LARGE, "TOO_LARGE");
    assert_eq!(count(&db, "tb_user").await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn an_address_has_one_account(db: PgPool) {
    old_account(&db, "Old@Example.com", "local", Some(PASSWORD)).await;
    old_account(&db, "social@example.com", "google", None).await;
    let mut first = browser(&db);
    let mut second = first.clone();
    let (a, b) = tokio::join!(sign_up(&mut first, EMAIL), sign_up(&mut second, EMAIL));
    let mut statuses = [a.status, b.status];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::CREATED, StatusCode::CONFLICT]);

    for taken in ["USER@example.com", "old@example.com", "social@example.com"] {
        let reply = sign_up(&mut first, taken).await;
        assert_refused(&reply, StatusCode::CONFLICT, "EMAIL_TAKEN");
    }
    assert_eq!(count(&db, "tb_user").await, 3);
}

#[sqlx::test(migrations = "./migrations")]
async fn old_accounts_log_in_only_with_a_password(db: PgPool) {
    // More than bcrypt reads: accepted before, so it still is.
    let long = "x".repeat(80);
    old_account(&db, "Old@Example.com", "local", Some(PASSWORD)).await;
    old_account(&db, "linked@example.com", "kakao", Some(&long)).await;
    old_account(&db, "social@example.com", "google", None).await;
    let mut browser = browser(&db);
    let reply = log_in(&mut browser, "old@example.com", PASSWORD).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let reply = log_in(&mut browser, "linked@example.com", &long).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);

    // Nothing tells the reasons apart.
    let wrong = log_in(&mut browser, "old@example.com", "wrong password").await;
    assert_refused(&wrong, StatusCode::UNAUTHORIZED, "WRONG_LOGIN");
    for email in ["social@example.com", "nobody@example.com", "a\0b", ""] {
        let other = log_in(&mut browser, email, PASSWORD).await;
        assert_eq!((other.status, &other.body), (wrong.status, &wrong.body));
        assert_eq!(other.headers, wrong.headers, "{email}");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn only_our_own_pages_change_something(db: PgPool) {
    let mut browser = Browser::logged_in(app(db.clone(), test_config()), &db, EMAIL).await;
    let json_type = Some("application/json");
    for (method, uri) in [
        (Method::POST, "/v1/auth/signup"),
        (Method::POST, "/v1/auth/login"),
        (Method::POST, "/v1/auth/logout"),
        (Method::POST, "/v1/auth/logout-all"),
        (Method::POST, "/v1/me/password"),
        (Method::DELETE, "/v1/me"),
        (Method::PUT, "/v1/trips/t1"),
        (Method::DELETE, "/v1/trips/t1?baseRev=1"),
    ] {
        for (origin, content_type, status) in [
            (None, json_type, StatusCode::FORBIDDEN),
            (Some("null"), json_type, StatusCode::FORBIDDEN),
            (
                Some("https://other.sosin.biz"),
                json_type,
                StatusCode::FORBIDDEN,
            ),
            (Some(ORIGIN), None, StatusCode::UNSUPPORTED_MEDIA_TYPE),
            (
                Some(ORIGIN),
                Some("text/plain"),
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ),
        ] {
            let mut request = browser.builder(method.clone(), uri);
            if let Some(origin) = origin {
                request = request.header(header::ORIGIN, origin);
            }
            if let Some(content_type) = content_type {
                request = request.header(header::CONTENT_TYPE, content_type);
            }
            let reply = browser.request(request, Body::from("{}")).await;
            assert_eq!(reply.status, status, "{method} {uri} {origin:?}");
        }
        // No other site gets a permission to send it or to read the answer.
        let preflight = browser
            .builder(Method::OPTIONS, uri)
            .header(header::ORIGIN, "https://other.sosin.biz")
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, method.as_str());
        let reply = browser.request(preflight, Body::empty()).await;
        assert!(!reply.status.is_success(), "{uri}");
        assert!(!reply
            .headers
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    }
    let me = browser.get("/v1/me").await;
    assert_eq!(me.status, StatusCode::OK);
    assert!(!me.headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    // The rest of the API is open as before.
    let cities = browser.get("/v1/cities").await;
    assert_eq!(cities.headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
}

#[sqlx::test(migrations = "./migrations")]
async fn wrong_passwords_block_the_address_for_a_while(db: PgPool) {
    old_account(&db, EMAIL, "local", Some(PASSWORD)).await;
    let mut browser = browser(&db);
    // A right one starts the count again.
    for password in ["wrong password", PASSWORD] {
        log_in(&mut browser, EMAIL, password).await;
    }
    let mut logged_in = browser.clone();
    for i in 0..10 {
        // From many places
        browser.ip = format!("198.51.100.{i}");
        let reply = log_in(&mut browser, EMAIL, "wrong password").await;
        assert_refused(&reply, StatusCode::UNAUTHORIZED, "WRONG_LOGIN");
    }
    browser.ip = "198.51.100.99".to_owned();
    let reply = log_in(&mut browser, "USER@example.com", PASSWORD).await;
    assert_refused(&reply, StatusCode::TOO_MANY_REQUESTS, "TOO_MANY_ATTEMPTS");
    let wait = reply.body["retryAfter"].as_u64().unwrap();
    assert!((1..=900).contains(&wait), "{wait}");
    assert_eq!(reply.headers[header::RETRY_AFTER], wait.to_string());

    // Neither other addresses nor someone who is logged in are affected.
    let reply = log_in(&mut browser, "other@example.com", PASSWORD).await;
    assert_refused(&reply, StatusCode::UNAUTHORIZED, "WRONG_LOGIN");
    assert_eq!(logged_in.get("/v1/me").await.status, StatusCode::OK);
    let body = json!({ "password": PASSWORD, "newPassword": "another password" });
    let reply = post(&mut logged_in, "/v1/me/password", body).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
}

#[sqlx::test(migrations = "./migrations")]
async fn one_ip_is_blocked_after_many_attempts(db: PgPool) {
    old_account(&db, EMAIL, "google", None).await;
    let mut browser = Browser::logged_in(app(db.clone(), test_config()), &db, "b@b.co").await;
    // A taken address costs no hash, so this is quick.
    for _ in 0..30 {
        let reply = sign_up(&mut browser, EMAIL).await;
        assert_refused(&reply, StatusCode::CONFLICT, "EMAIL_TAKEN");
    }
    for reply in [
        sign_up(&mut browser, "new@example.com").await,
        log_in(&mut browser, "new@example.com", PASSWORD).await,
    ] {
        assert_refused(&reply, StatusCode::TOO_MANY_REQUESTS, "TOO_MANY_ATTEMPTS");
    }
    // Requests without a password are never blocked.
    assert_eq!(browser.get("/v1/me").await.status, StatusCode::OK);
    browser.ip = "198.51.100.1".to_owned();
    let reply = sign_up(&mut browser, "new@example.com").await;
    assert_eq!(reply.status, StatusCode::CREATED);
}

#[sqlx::test(migrations = "./migrations")]
async fn a_new_password_ends_the_other_sessions(db: PgPool) {
    let mut here = browser(&db);
    sign_up(&mut here, EMAIL).await;
    let mut there = browser(&db);
    log_in(&mut there, EMAIL, PASSWORD).await;
    let mut stranger = Browser::logged_in(app(db.clone(), test_config()), &db, "b@b.co").await;

    let change = |old: &str, new: &str| json!({ "password": old, "newPassword": new });
    let uri = "/v1/me/password";
    let reply = post(&mut here, uri, change("wrong password", "another one")).await;
    assert_refused(&reply, StatusCode::FORBIDDEN, "WRONG_PASSWORD");
    let reply = post(&mut here, uri, change(PASSWORD, "short")).await;
    assert_refused(
        &reply,
        StatusCode::UNPROCESSABLE_ENTITY,
        "PASSWORD_TOO_SHORT",
    );
    assert_eq!(there.get("/v1/me").await.status, StatusCode::OK);

    let reply = post(&mut here, uri, change(PASSWORD, "another one")).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(here.get("/v1/me").await.status, StatusCode::OK);
    assert_eq!(there.get("/v1/me").await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(stranger.get("/v1/me").await.status, StatusCode::OK);
    let reply = log_in(&mut there, EMAIL, PASSWORD).await;
    assert_refused(&reply, StatusCode::UNAUTHORIZED, "WRONG_LOGIN");
    let reply = log_in(&mut there, EMAIL, "another one").await;
    assert_eq!(reply.status, StatusCode::OK);

    let reply = post(&mut there, "/v1/auth/logout-all", json!({})).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_eq!(there.cookie, None);
    assert_eq!(here.get("/v1/me").await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(stranger.get("/v1/me").await.status, StatusCode::OK);
}

/// The old password was right when it was checked, but it is no longer when the session starts.
#[sqlx::test(migrations = "./migrations")]
async fn a_login_during_a_password_change_gets_no_session(db: PgPool) {
    old_account(&db, EMAIL, "local", Some(PASSWORD)).await;
    let mut change = db.begin().await.unwrap();
    sqlx::query("UPDATE tb_user SET password_hash = 'new'")
        .execute(&mut *change)
        .await
        .unwrap();
    let mut browser = browser(&db);
    let login = tokio::spawn(async move { log_in(&mut browser, EMAIL, PASSWORD).await });
    let waiting = "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                   WHERE datname = current_database() AND wait_event_type = 'Lock')";
    while !sqlx::query_scalar::<_, bool>(waiting)
        .fetch_one(&db)
        .await
        .unwrap()
    {
        assert!(!login.is_finished(), "the login did not wait");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    change.commit().await.unwrap();
    assert_refused(
        &login.await.unwrap(),
        StatusCode::UNAUTHORIZED,
        "WRONG_LOGIN",
    );
    assert_eq!(count(&db, "tb_user_session").await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn deleting_an_account_removes_everything_of_the_person(db: PgPool) {
    let mut browser = browser(&db);
    sign_up(&mut browser, EMAIL).await;
    let mut stranger = Browser::logged_in(browser.app.clone(), &db, "b@b.co").await;
    sqlx::raw_sql(
        "INSERT INTO tb_bookmark_folder (user_id, name) SELECT id, 'x' FROM tb_user;
         INSERT INTO tb_bookmark (user_id, folder_id, bookmark_type)
         SELECT user_id, id, 'PLACE' FROM tb_bookmark_folder;
         INSERT INTO tb_user_trip (user_id, id, rev, doc) SELECT id, 't', 1, '{}' FROM tb_user",
    )
    .execute(&db)
    .await
    .unwrap();

    let body = json!({ "password": "wrong password" });
    let reply = browser.send(Method::DELETE, "/v1/me", body).await;
    assert_refused(&reply, StatusCode::FORBIDDEN, "WRONG_PASSWORD");
    assert_eq!(browser.get("/v1/me").await.status, StatusCode::OK);

    let body = json!({ "password": PASSWORD });
    let reply = browser.send(Method::DELETE, "/v1/me", body).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{}", reply.body);
    assert_eq!(browser.cookie, None);

    // Every table that points to an account, also one that a later migration adds.
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT conrelid::regclass::text FROM pg_constraint
         WHERE contype = 'f' AND confrelid = 'tb_user'::regclass ORDER BY 1",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(tables.len(), 4, "{tables:?}");
    for table in tables.iter().map(String::as_str).chain(["tb_user"]) {
        // Only what the other person has
        assert_eq!(count(&db, table).await, 1, "{table}");
    }
    assert_eq!(stranger.get("/v1/me").await.status, StatusCode::OK);
    // The address is free again.
    let reply = sign_up(&mut browser, EMAIL).await;
    assert_eq!(reply.status, StatusCode::CREATED);
}

#[sqlx::test(migrations = "./migrations")]
async fn sessions_end_by_themselves(db: PgPool) {
    let mut browser = Browser::logged_in(app(db.clone(), test_config()), &db, EMAIL).await;
    for (used_days_ago, created_days_ago, status) in [
        (90, 364, StatusCode::OK),
        (91, 100, StatusCode::UNAUTHORIZED),
        (0, 365, StatusCode::UNAUTHORIZED),
    ] {
        sqlx::query(
            "UPDATE tb_user_session
             SET used_on = CURRENT_DATE - $1, created_at = NOW() - make_interval(days => $2)",
        )
        .bind(used_days_ago)
        .bind(created_days_ago)
        .execute(&db)
        .await
        .unwrap();
        let me = browser.get("/v1/me").await;
        assert_eq!(me.status, status, "{used_days_ago} {created_days_ago}");
        if status == StatusCode::OK {
            let today: bool =
                sqlx::query_scalar("SELECT used_on = CURRENT_DATE FROM tb_user_session")
                    .fetch_one(&db)
                    .await
                    .unwrap();
            assert!(today);
        }
    }
    // The next login clears it away.
    sign_up(&mut browser, "b@b.co").await;
    log_in(&mut browser, "b@b.co", PASSWORD).await;
    assert_eq!(count(&db, "tb_user_session").await, 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn the_operator_sets_a_temporary_password(db: PgPool) {
    old_account(&db, "Old@Example.com", "local", Some(PASSWORD)).await;
    old_account(&db, "social@example.com", "google", None).await;
    let mut browser = browser(&db);
    log_in(&mut browser, "old@example.com", PASSWORD).await;

    let output = run_command(&db, &["reset-password", " old@example.com"]).await;
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let temporary = stdout.strip_suffix('\n').unwrap();
    assert_eq!(temporary.len(), 16, "{stdout}");
    assert!(temporary.chars().all(|c| c.is_ascii_alphanumeric()));

    assert_eq!(browser.get("/v1/me").await.status, StatusCode::UNAUTHORIZED);
    let reply = log_in(&mut browser, "old@example.com", PASSWORD).await;
    assert_refused(&reply, StatusCode::UNAUTHORIZED, "WRONG_LOGIN");
    let reply = log_in(&mut browser, "old@example.com", temporary).await;
    assert_eq!(reply.status, StatusCode::OK);

    for args in [
        &["reset-password", "nobody@example.com"][..],
        &["reset-password", "social@example.com"],
        &["reset-password"],
        &["other"],
    ] {
        let output = run_command(&db, args).await;
        assert!(!output.status.success(), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
}
