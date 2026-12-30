//! What the log says about a mail that failed.
//!
//! Alone in its file: `tracing` keeps for each log line whether anyone listens, so a test beside
//! this one, without a subscriber, could switch the line off for this one.

mod common;

use std::{
    io::Write,
    sync::{Arc, Mutex},
};

use backend::services::letter::Letter;
use sqlx::PgPool;
use tracing_subscriber::EnvFilter;

use common::post::Post;

const TO: &str = "hidden@example.com";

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

/// With the filter that is used without `RUST_LOG`
#[sqlx::test(migrations = "./migrations")]
async fn a_failure_is_logged_without_the_address(db: PgPool) {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new(backend::DEFAULT_LOG_FILTER))
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let inbox = Post::start().await;
    inbox.refuse(&["550 no such user"]);
    let letter = Letter::password_code("012345");
    assert!(inbox.mailer().send(&db, TO, &letter).await.is_err());

    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(text.contains("ERROR") && text.contains("answered 550"));
    for hidden in ["hidden", "012345", "app password"] {
        assert!(!text.contains(hidden), "{text}");
    }
}
