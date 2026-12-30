//! Accounts with e-mail and password, and their sessions.
//!
//! An account from before keeps its row. It logs in with its password; one that only had a social
//! link has none, so it cannot, and its address stays taken.

use anyhow::Context;
use axum::http::StatusCode;
use rand::{distributions::Uniform, Rng};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};

use crate::{
    dto::auth::{AccountResponse, ChangePasswordRequest, Credentials},
    error::{AppError, AppResult},
    middleware::auth::{logged_out, Session},
    services::{
        limit::LoginLimits,
        password::{self, Hashing},
    },
};

/// A session ends this long after it was last used,
const IDLE_SESSION_DAYS: i32 = 90;
/// and this long after the login.
pub const MAX_SESSION_DAYS: i32 = 365;

const MAX_EMAIL_CHARS: usize = 254;

const TEMPORARY_PASSWORD_CHARS: usize = 16;
/// Without those that look alike
const TEMPORARY_PASSWORD_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";

/// The only form in which the value of a session cookie is stored.
pub struct TokenHash([u8; 32]);

impl TokenHash {
    pub fn of(token: &str) -> Self {
        TokenHash(Sha256::digest(token).into())
    }

    fn bytes(&self) -> &[u8] {
        &self.0
    }
}

struct Login {
    id: i64,
    email: String,
    password_hash: Option<String>,
}

/// Returns the account and the value for the session cookie.
pub async fn signup(
    db: &PgPool,
    limits: &LoginLimits,
    client: &str,
    request: Credentials,
) -> AppResult<(AccountResponse, String)> {
    let email = normalize_email(&request.email);
    check_new_email(&email)?;
    password::check_new(&request.password)?;
    limits.client(client)?;
    if find_login(db, &email).await?.is_some() {
        return Err(email_taken());
    }
    let hash = limits.hashing.hash(request.password).await?;

    let mut tx = db.begin().await?;
    // The column must be filled. Nobody sees this name.
    let nickname = format!("여행자_{:08x}", rand::random::<u32>());
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO tb_user (email, oauth_provider, oauth_id, nickname, password_hash)
         SELECT $1, 'local', $2, $3, $4
         WHERE NOT EXISTS (SELECT 1 FROM tb_user WHERE lower(email) = $1)
         ON CONFLICT DO NOTHING
         RETURNING id",
    )
    .bind(&email)
    .bind(random_hex())
    .bind(nickname)
    .bind(&hash)
    .fetch_optional(&mut *tx)
    .await
    .context("account insert failed")?;
    let id = id.ok_or_else(email_taken)?;
    let token = start_session(&mut tx, id, &hash)
        .await?
        .ok_or_else(wrong_login)?;
    tx.commit().await?;

    let account = AccountResponse {
        account_id: id,
        email,
    };
    Ok((account, token))
}

/// Returns the account and the value for the session cookie. The answer is the same, and takes as
/// long, for a wrong password, an unknown address and an account without a password.
pub async fn login(
    db: &PgPool,
    limits: &LoginLimits,
    client: &str,
    request: Credentials,
) -> AppResult<(AccountResponse, String)> {
    let email = normalize_email(&request.email);
    limits.client(client)?;
    limits.account(&email)?;
    let login = find_login(db, &email).await?;
    let hash = login.as_ref().and_then(|l| l.password_hash.clone());
    if !limits
        .hashing
        .verify(request.password, hash.clone())
        .await?
    {
        return Err(wrong_login());
    }
    let (Some(login), Some(hash)) = (login, hash) else {
        return Err(wrong_login());
    };
    limits.forget_account(&email);

    delete_old_sessions(db).await?;
    let token = start_session(&mut *db.acquire().await?, login.id, &hash)
        .await?
        .ok_or_else(wrong_login)?;
    let account = AccountResponse {
        account_id: login.id,
        email: login.email,
    };
    Ok((account, token))
}

pub async fn get_account(db: &PgPool, user_id: i64) -> AppResult<AccountResponse> {
    let email: Option<String> = sqlx::query_scalar("SELECT email FROM tb_user WHERE id = $1")
        .bind(user_id)
        .fetch_optional(db)
        .await
        .context("account query failed")?;
    Ok(AccountResponse {
        account_id: user_id,
        email: email.ok_or_else(logged_out)?,
    })
}

/// Ends all other sessions of the account.
pub async fn change_password(
    db: &PgPool,
    limits: &LoginLimits,
    client: &str,
    session: &Session,
    request: ChangePasswordRequest,
) -> AppResult<()> {
    password::check_new(&request.new_password)?;
    let old = check_password(db, limits, client, session.user_id, request.password).await?;
    let new = limits.hashing.hash(request.new_password).await?;
    if !replace_password(db, session.user_id, &old, &new, Some(&session.token)).await? {
        return Err(wrong_password());
    }
    Ok(())
}

/// Everything of the person hangs on the row of the account and goes with it, in one statement.
pub async fn delete_account(
    db: &PgPool,
    limits: &LoginLimits,
    client: &str,
    user_id: i64,
    password: String,
) -> AppResult<()> {
    let hash = check_password(db, limits, client, user_id, password).await?;
    let deleted = sqlx::query("DELETE FROM tb_user WHERE id = $1 AND password_hash = $2")
        .bind(user_id)
        .bind(hash)
        .execute(db)
        .await
        .context("account delete failed")?
        .rows_affected();
    if deleted == 0 {
        return Err(wrong_password());
    }
    Ok(())
}

/// For the operator: sets and returns a temporary password and ends all sessions. `None` if no
/// account with a password has this address.
pub async fn reset_password(db: &PgPool, email: &str) -> AppResult<Option<String>> {
    let login = find_login(db, &normalize_email(email)).await?;
    let Some((id, old)) = login.and_then(|l| Some((l.id, l.password_hash?))) else {
        return Ok(None);
    };
    let letters = Uniform::from(0..TEMPORARY_PASSWORD_ALPHABET.len());
    let temporary: String = rand::thread_rng()
        .sample_iter(letters)
        .take(TEMPORARY_PASSWORD_CHARS)
        .map(|i| char::from(TEMPORARY_PASSWORD_ALPHABET[i]))
        .collect();
    let new = Hashing::default().hash(temporary.clone()).await?;
    let replaced = replace_password(db, id, &old, &new, None).await?;
    Ok(replaced.then_some(temporary))
}

/// The account of a session that has not ended. Notes the day of its use.
pub async fn find_session(db: &PgPool, token: &TokenHash) -> AppResult<Option<i64>> {
    let session: Option<(i64, bool)> = sqlx::query_as(
        "SELECT user_id, used_on < CURRENT_DATE FROM tb_user_session
         WHERE token_hash = $1 AND used_on >= CURRENT_DATE - $2
           AND created_at > NOW() - make_interval(days => $3)",
    )
    .bind(token.bytes())
    .bind(IDLE_SESSION_DAYS)
    .bind(MAX_SESSION_DAYS)
    .fetch_optional(db)
    .await
    .context("session query failed")?;

    if let Some((_, true)) = session {
        sqlx::query("UPDATE tb_user_session SET used_on = CURRENT_DATE WHERE token_hash = $1")
            .bind(token.bytes())
            .execute(db)
            .await
            .context("session update failed")?;
    }
    Ok(session.map(|(user_id, _)| user_id))
}

pub async fn end_session(db: &PgPool, token: &TokenHash) -> AppResult<()> {
    sqlx::query("DELETE FROM tb_user_session WHERE token_hash = $1")
        .bind(token.bytes())
        .execute(db)
        .await
        .context("session delete failed")?;
    Ok(())
}

pub async fn end_all_sessions(db: &PgPool, user_id: i64) -> AppResult<()> {
    sqlx::query("DELETE FROM tb_user_session WHERE user_id = $1")
        .bind(user_id)
        .execute(db)
        .await
        .context("session delete failed")?;
    Ok(())
}

fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Only what cannot be an address: nothing is ever sent to it.
fn check_new_email(email: &str) -> AppResult<()> {
    let has_two_parts = email.split_once('@').is_some_and(|(name, domain)| {
        !name.is_empty() && !domain.contains('@') && domain.split('.').all(|part| !part.is_empty())
    });
    let is_plain = !email.chars().any(|c| c.is_whitespace() || c.is_control());
    let has_dot = email
        .rsplit('@')
        .next()
        .is_some_and(|domain| domain.contains('.'));
    if has_two_parts && has_dot && is_plain && email.chars().count() <= MAX_EMAIL_CHARS {
        return Ok(());
    }
    Err(AppError::Refused {
        status: StatusCode::UNPROCESSABLE_ENTITY,
        code: "INVALID_EMAIL",
        message: "이메일 주소를 다시 확인해 주세요.",
    })
}

/// Addresses from before were stored as typed. If two differ only in case, the one with a password
/// and then the exact one is used.
async fn find_login(db: &PgPool, email: &str) -> AppResult<Option<Login>> {
    // PostgreSQL takes no such text.
    if email.contains('\0') {
        return Ok(None);
    }
    let row: Option<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT id, email, password_hash FROM tb_user WHERE lower(email) = $1
         ORDER BY password_hash IS NULL, email <> $1, id
         LIMIT 1",
    )
    .bind(email)
    .fetch_optional(db)
    .await
    .context("login query failed")?;
    Ok(row.map(|(id, email, password_hash)| Login {
        id,
        email,
        password_hash,
    }))
}

/// Returns the hash that the password belongs to.
async fn check_password(
    db: &PgPool,
    limits: &LoginLimits,
    client: &str,
    user_id: i64,
    password: String,
) -> AppResult<String> {
    limits.client(client)?;
    // Not the key of the login: wrong logins of others must not stop the owner here.
    let account = format!("account {user_id}");
    limits.account(&account)?;
    let hash: Option<String> =
        sqlx::query_scalar::<_, Option<String>>("SELECT password_hash FROM tb_user WHERE id = $1")
            .bind(user_id)
            .fetch_optional(db)
            .await
            .context("password query failed")?
            .flatten();
    if !limits.hashing.verify(password, hash.clone()).await? {
        return Err(wrong_password());
    }
    limits.forget_account(&account);
    hash.ok_or_else(wrong_password)
}

/// Ends all sessions except `keep`. False if the password is no longer the old one.
async fn replace_password(
    db: &PgPool,
    user_id: i64,
    old: &str,
    new: &str,
    keep: Option<&TokenHash>,
) -> AppResult<bool> {
    let mut tx = db.begin().await?;
    let replaced =
        sqlx::query("UPDATE tb_user SET password_hash = $3 WHERE id = $1 AND password_hash = $2")
            .bind(user_id)
            .bind(old)
            .bind(new)
            .execute(&mut *tx)
            .await
            .context("password update failed")?
            .rows_affected();
    if replaced == 0 {
        return Ok(false);
    }
    sqlx::query(
        "DELETE FROM tb_user_session WHERE user_id = $1 AND token_hash IS DISTINCT FROM $2",
    )
    .bind(user_id)
    .bind(keep.map(TokenHash::bytes))
    .execute(&mut *tx)
    .await
    .context("session delete failed")?;
    tx.commit().await?;
    Ok(true)
}

/// Returns the value for the cookie, or `None` if the password was changed after it was checked:
/// the lock makes this wait for such a change, which then has ended all sessions.
async fn start_session(
    db: &mut PgConnection,
    user_id: i64,
    password_hash: &str,
) -> AppResult<Option<String>> {
    let token = random_hex();
    let started = sqlx::query(
        "INSERT INTO tb_user_session (token_hash, user_id)
         SELECT $1, id FROM tb_user WHERE id = $2 AND password_hash = $3 FOR SHARE",
    )
    .bind(TokenHash::of(&token).bytes())
    .bind(user_id)
    .bind(password_hash)
    .execute(db)
    .await
    .context("session insert failed")?
    .rows_affected();
    Ok((started == 1).then_some(token))
}

async fn delete_old_sessions(db: &PgPool) -> AppResult<()> {
    sqlx::query(
        "DELETE FROM tb_user_session
         WHERE used_on < CURRENT_DATE - $1 OR created_at <= NOW() - make_interval(days => $2)",
    )
    .bind(IDLE_SESSION_DAYS)
    .bind(MAX_SESSION_DAYS)
    .execute(db)
    .await
    .context("old session delete failed")?;
    Ok(())
}

/// 32 random bytes
fn random_hex() -> String {
    format!(
        "{:032x}{:032x}",
        rand::random::<u128>(),
        rand::random::<u128>()
    )
}

fn email_taken() -> AppError {
    AppError::Refused {
        status: StatusCode::CONFLICT,
        code: "EMAIL_TAKEN",
        message: "이미 가입된 이메일이에요.",
    }
}

fn wrong_login() -> AppError {
    AppError::Refused {
        status: StatusCode::UNAUTHORIZED,
        code: "WRONG_LOGIN",
        message: "이메일이나 비밀번호가 맞지 않아요.",
    }
}

/// Not 401: the session is still there.
fn wrong_password() -> AppError {
    AppError::Refused {
        status: StatusCode::FORBIDDEN,
        code: "WRONG_PASSWORD",
        message: "비밀번호가 맞지 않아요.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_trimmed_and_lower_cased() {
        assert_eq!(normalize_email("  User@Example.COM \n"), "user@example.com");
    }

    #[test]
    fn refuses_what_is_no_address() {
        let longest = format!("{}@example.com", "a".repeat(242));
        for fine in ["a@b.co", "first.last+tag@mail.example.com", &longest] {
            assert!(check_new_email(fine).is_ok(), "{fine}");
        }
        let too_long = format!("a{longest}");
        for refused in [
            "", "user", "@b.co", "a@", "a@b", "a@b..co", "a@.co", "a@b.", "a@b@c.co", "a b@c.co",
            "a\0@b.co", &too_long,
        ] {
            assert!(check_new_email(refused).is_err(), "{refused}");
        }
    }
}
