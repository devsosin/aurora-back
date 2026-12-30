//! What the logs never hold: the query string, addresses, passwords, cookies and trips. Each test
//! sets the log subscriber of its thread.

mod common;

use std::{
    io::Write,
    sync::{Arc, Mutex},
};

use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use serde_json::json;
use sqlx::PgPool;
use tracing_subscriber::EnvFilter;

use common::{app, app_with_mail, post::Post, send, test_config, Browser};

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn request_log_has_the_path_without_the_query() {
    // The filter without `RUST_LOG`, then everything.
    for filter in [backend::DEFAULT_LOG_FILTER, "trace"] {
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(EnvFilter::new(filter))
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let db = PgPool::connect_lazy("postgres://unset@127.0.0.1:1/unset").unwrap();

        for uri in [
            "/v1/auth/oauth/google/callback?code=hidden-code&state=hidden-state",
            "/v1/places/search?name=",
            "/no/such/path?token=hidden-token",
        ] {
            let request = Request::get(uri).body(Body::empty()).unwrap();
            send(app(db.clone(), test_config()), request).await;
        }

        let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        for path in [
            "/v1/auth/oauth/google/callback",
            "/v1/places/search",
            "/no/such/path",
        ] {
            assert!(text.contains(path), "{filter}: {path} is missing\n{text}");
        }
        for hidden in ["hidden-", "name="] {
            assert!(
                !text.contains(hidden),
                "{filter}: {hidden} is logged\n{text}"
            );
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn no_log_has_an_address_a_password_a_cookie_or_a_trip(db: PgPool) {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new("trace"))
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let inbox = Post::start().await;
    let mut browser = Browser::new(app_with_mail(&db, inbox.mailer()));
    let mut cookies = Vec::new();
    let account = |password: &str| json!({ "email": "hidden@example.com", "password": password });
    let sent = browser
        .send(Method::POST, "/v1/auth/signup", account("hidden-pass"))
        .await;
    let code = inbox.last_code(1).await;
    let body = json!({ "requestId": sent.body["requestId"], "code": code });
    let reply = browser
        .send(Method::POST, "/v1/auth/signup/verify", body)
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    cookies.extend(browser.cookie.clone());
    cookies.push(sent.body["requestId"].as_str().unwrap().to_owned());
    inbox.wait_for(2).await;
    // Real servers quote the address in such an answer.
    inbox.refuse(&["550 no"]);
    for (uri, password, status) in [
        (
            "/v1/auth/signup",
            "hidden-pass",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        ("/v1/auth/login", "hidden-wrong", StatusCode::UNAUTHORIZED),
        ("/v1/auth/login", "hidden-pass", StatusCode::OK),
    ] {
        let reply = browser.send(Method::POST, uri, account(password)).await;
        assert_eq!(reply.status, status, "{}", reply.body);
        cookies.extend(browser.cookie.clone());
    }
    let trip =
        |id: &str, name: &str| json!({ "baseRev": 0, "doc": { "v": 1, "id": id, "name": name } });
    for (id, name, status) in [
        ("a", "hidden-trip", StatusCode::OK),
        ("a", "hidden-other", StatusCode::CONFLICT),
        // PostgreSQL refuses this one and quotes it.
        ("b", "hidden-\0", StatusCode::BAD_REQUEST),
    ] {
        let uri = format!("/v1/trips/{id}");
        let reply = browser.send(Method::PUT, &uri, trip(id, name)).await;
        assert_eq!(reply.status, status, "{}", reply.body);
    }
    // A failure is logged with its cause.
    sqlx::query("DROP TABLE tb_user_trip")
        .execute(&db)
        .await
        .unwrap();
    let reply = browser
        .send(Method::PUT, "/v1/trips/c", trip("c", "hidden-lost"))
        .await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);

    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    for shown in [
        "answered 550",
        "/v1/auth/login",
        "/v1/trips/a",
        "Internal error",
    ] {
        assert!(text.contains(shown), "{shown} is missing\n{text}");
    }
    for hidden in cookies.iter().map(String::as_str).chain(["hidden"]) {
        assert!(!text.contains(hidden), "{hidden} is logged\n{text}");
    }
}
