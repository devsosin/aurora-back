//! Codes that prove an address: 6 digits, sent by mail and typed where they were asked for.

use anyhow::Context;
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use rand::Rng;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgConnection, PgPool};
use subtle::ConstantTimeEq;

use crate::{
    dto::auth::CodeSentResponse,
    error::{AppError, AppResult},
    services::auth::random_hex,
};

pub const CODE_MINUTES: i32 = 10;
const MAX_TRIES: i16 = 5;
/// Removed by a task that runs every hour, so nothing is kept for more than a day.
const KEEP_HOURS: i32 = 23;

/// What waits for the code
pub enum Waiting<'a> {
    Signup {
        password_hash: &'a str,
        ad_wording: Option<&'a str>,
    },
    NewPassword {
        user_id: Option<i64>,
    },
}

/// Only the browser gets the id. A code is of use only together with it, so that nobody can finish
/// with a code that someone else asked for.
pub struct Started {
    pub id: String,
    pub code: String,
}

impl Started {
    pub fn response(self) -> CodeSentResponse {
        CodeSentResponse {
            request_id: self.id,
            expires_in: CODE_MINUTES * 60,
        }
    }
}

#[derive(FromRow)]
pub struct Proven {
    pub email: String,
    pub password_hash: Option<String>,
    pub ad_wording: Option<String>,
    pub user_id: Option<i64>,
    pub created_at: DateTime<Utc>,
    code_hash: Option<Vec<u8>>,
    tries: i16,
}

/// `has_code` is false if the code is not going to be sent; then no code is right.
pub async fn start(
    db: &PgPool,
    email: &str,
    waiting: Waiting<'_>,
    has_code: bool,
) -> AppResult<Started> {
    let started = Started {
        id: random_hex(),
        code: new_code(),
    };
    let (password_hash, ad_wording, user_id) = match waiting {
        Waiting::Signup {
            password_hash,
            ad_wording,
        } => (Some(password_hash), ad_wording, None),
        Waiting::NewPassword { user_id } => (None, None, user_id),
    };
    sqlx::query(
        "INSERT INTO tb_mail_code (id_hash, email, password_hash, ad_wording, user_id, code_hash)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id_hash(&started.id))
    .bind(email)
    .bind(password_hash)
    .bind(ad_wording)
    .bind(user_id)
    .bind(has_code.then(|| code_hash(&started.id, &started.code)))
    .execute(db)
    .await
    .context("code insert failed")?;
    Ok(started)
}

/// The address of a sign-up that still waits.
pub async fn signup_email(db: &PgPool, id: &str) -> AppResult<String> {
    let email: Option<String> = sqlx::query_scalar(
        "SELECT email FROM tb_mail_code
         WHERE id_hash = $1 AND password_hash IS NOT NULL
           AND created_at > NOW() - make_interval(hours => $2)",
    )
    .bind(id_hash(id))
    .bind(KEEP_HOURS)
    .fetch_optional(db)
    .await
    .context("sign-up query failed")?;
    email.ok_or_else(expired)
}

/// A new code for the same sign-up; the one before is no longer right.
pub async fn renew(db: &PgPool, id: &str, has_code: bool) -> AppResult<Started> {
    let started = Started {
        id: id.to_owned(),
        code: new_code(),
    };
    let renewed = sqlx::query(
        "UPDATE tb_mail_code SET code_hash = $2, code_at = NOW(), tries = 0 WHERE id_hash = $1",
    )
    .bind(id_hash(id))
    .bind(has_code.then(|| code_hash(id, &started.code)))
    .execute(db)
    .await
    .context("code update failed")?
    .rows_affected();
    if renewed == 0 {
        return Err(expired());
    }
    Ok(started)
}

/// Counts the try before the code is compared, so that parallel ones cannot pass together.
pub async fn check(db: &PgPool, id: &str, code: &str, is_signup: bool) -> AppResult<Proven> {
    let row: Option<Proven> = sqlx::query_as(
        "UPDATE tb_mail_code SET tries = tries + 1
         WHERE id_hash = $1 AND (password_hash IS NOT NULL) = $2 AND tries < $3
           AND code_at > NOW() - make_interval(mins => $4)
           AND created_at > NOW() - make_interval(hours => $5)
         RETURNING email, password_hash, ad_wording, user_id, created_at, code_hash, tries",
    )
    .bind(id_hash(id))
    .bind(is_signup)
    .bind(MAX_TRIES)
    .bind(CODE_MINUTES)
    .bind(KEEP_HOURS)
    .fetch_optional(db)
    .await
    .context("code query failed")?;
    let row = row.ok_or_else(expired)?;

    let code: String = code.split_whitespace().collect();
    let typed = code_hash(id, &code);
    // Without a code it is compared with one that cannot be right, in the same time.
    let right = row.code_hash.as_deref().unwrap_or(&[0; 32]);
    if !bool::from(typed.ct_eq(right)) {
        return Err(AppError::WrongCode {
            tries_left: MAX_TRIES - row.tries,
        });
    }
    Ok(row)
}

/// Fails if another request was faster with the same code.
pub async fn use_up(db: &mut PgConnection, id: &str) -> AppResult<()> {
    let used = sqlx::query("DELETE FROM tb_mail_code WHERE id_hash = $1")
        .bind(id_hash(id))
        .execute(db)
        .await
        .context("code delete failed")?
        .rows_affected();
    if used == 0 {
        return Err(expired());
    }
    Ok(())
}

pub async fn forget(db: &PgPool, id: &str) -> AppResult<()> {
    sqlx::query("DELETE FROM tb_mail_code WHERE id_hash = $1")
        .bind(id_hash(id))
        .execute(db)
        .await
        .context("code delete failed")?;
    Ok(())
}

pub async fn delete_old(db: &PgPool) -> AppResult<()> {
    sqlx::query("DELETE FROM tb_mail_code WHERE created_at <= NOW() - make_interval(hours => $1)")
        .bind(KEEP_HOURS)
        .execute(db)
        .await
        .context("old code delete failed")?;
    Ok(())
}

fn new_code() -> String {
    format!("{:06}", rand::thread_rng().gen_range(0..1_000_000))
}

fn id_hash(id: &str) -> [u8; 32] {
    Sha256::digest(id).into()
}

/// The id is not in the database, so a copy of the database is not enough to try all codes.
fn code_hash(id: &str, code: &str) -> [u8; 32] {
    Sha256::digest(format!("{id}:{code}")).into()
}

/// Also after too many tries, and for an id that never was
fn expired() -> AppError {
    AppError::Refused {
        status: StatusCode::GONE,
        code: "CODE_EXPIRED",
        message: "이 코드는 더 이상 쓸 수 없어요. 새 코드를 받아 주세요.",
    }
}
