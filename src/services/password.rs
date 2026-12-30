//! Password hashes. One takes a good part of a second of CPU time on purpose.

use std::{sync::Arc, time::Duration};

use anyhow::Context;
use axum::http::StatusCode;
use tokio::{sync::Semaphore, task::spawn_blocking, time::timeout};

use crate::error::{AppError, AppResult};

pub const MIN_CHARS: usize = 8;
/// bcrypt ignores what comes after.
pub const MAX_BYTES: usize = 72;

/// The accounts from before have it too. Another cost would make their logins take another time
/// than those to unknown addresses.
const COST: u32 = 12;
/// Checked when there is no account or no password. No password is known for it.
const NO_ACCOUNT_HASH: &str = "$2b$12$SeV5QlU2X1mXtgKmpisYXOmhxjczr46F1aTRq7dVxm1./sb0RXzq2";
/// At the same time. The rest of the server needs the CPU too.
const MAX_HASHING: usize = 2;
const MAX_WAIT: Duration = Duration::from_secs(10);

pub struct Hashing(Arc<Semaphore>);

impl Hashing {
    pub async fn hash(&self, password: String) -> AppResult<String> {
        self.run(move || bcrypt::hash(password, COST))
            .await?
            .context("password hash failed")
            .map_err(Into::into)
    }

    /// Takes the same time without an account.
    pub async fn verify(&self, password: String, hash: Option<String>) -> AppResult<bool> {
        let has_password = hash.is_some();
        let hash = hash.unwrap_or_else(|| NO_ACCOUNT_HASH.to_owned());
        let matches = self
            .run(move || bcrypt::verify(password, &hash))
            .await?
            .context("password check failed")?;
        Ok(matches && has_password)
    }

    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> AppResult<T> {
        let Ok(permit) = timeout(MAX_WAIT, self.0.clone().acquire_owned()).await else {
            return Err(AppError::Refused {
                status: StatusCode::SERVICE_UNAVAILABLE,
                code: "BUSY",
                message: "지금은 요청이 많아요. 잠시 뒤에 다시 시도해 주세요.",
            });
        };
        let permit = permit.context("password hashing is closed")?;
        spawn_blocking(move || {
            // Held here: a request that is given up does not stop its work.
            let _permit = permit;
            work()
        })
        .await
        .context("password hashing stopped")
        .map_err(Into::into)
    }
}

impl Default for Hashing {
    fn default() -> Self {
        Hashing(Arc::new(Semaphore::new(MAX_HASHING)))
    }
}

pub fn check_new(password: &str) -> AppResult<()> {
    if password.chars().count() < MIN_CHARS {
        return Err(AppError::Refused {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "PASSWORD_TOO_SHORT",
            message: "비밀번호는 8자 이상으로 정해 주세요.",
        });
    }
    if password.len() > MAX_BYTES {
        return Err(AppError::Refused {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "PASSWORD_TOO_LONG",
            message: "비밀번호가 너무 길어요. 영문과 숫자는 72자, 한글은 24자까지 쓸 수 있어요.",
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn new_passwords_fit_the_hash() {
        for fine in ["12345678", "        ", "여덟글자비밀번호", &"x".repeat(72)] {
            assert!(check_new(fine).is_ok(), "{fine}");
        }
        for refused in [
            "",
            "1234567",
            "일곱글자입니다",
            &"x".repeat(73),
            &"가".repeat(25),
        ] {
            assert!(check_new(refused).is_err(), "{refused}");
        }
    }

    #[tokio::test]
    async fn no_account_never_matches_and_costs_the_same() {
        let cost = NO_ACCOUNT_HASH.split('$').nth(2).unwrap();
        assert_eq!(cost, COST.to_string());
        let hashing = Hashing::default();
        assert!(!hashing.verify("password".to_owned(), None).await.unwrap());
        let hash = hashing.hash("password".to_owned()).await.unwrap();
        assert_eq!(hash.split('$').nth(2).unwrap(), cost);
        assert!(hashing
            .verify("password".to_owned(), Some(hash))
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn at_most_two_hash_at_a_time_even_when_requests_are_given_up() {
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        let work = || {
            MOST.fetch_max(RUNNING.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(50));
            RUNNING.fetch_sub(1, Ordering::SeqCst);
        };
        let hashing = Arc::new(Hashing::default());
        let tasks: Vec<_> = (0..8)
            .map(|_| {
                let hashing = hashing.clone();
                tokio::spawn(async move { hashing.run(work).await })
            })
            .collect();
        tokio::time::sleep(Duration::from_millis(10)).await;
        tasks[0].abort();
        tasks[1].abort();
        for task in tasks {
            let _ = task.await;
        }
        assert_eq!(MOST.load(Ordering::SeqCst), MAX_HASHING);
    }
}
