//! Request logs name the path, never the query string. One test only: it sets the
//! log subscriber of its thread.

mod common;

use std::{
    io::Write,
    sync::{Arc, Mutex},
};

use axum::{body::Body, http::Request};
use sqlx::PgPool;
use tracing_subscriber::EnvFilter;

use common::{app, send, test_config};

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
