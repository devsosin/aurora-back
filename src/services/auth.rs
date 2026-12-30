//! Accounts with e-mail and password, and their sessions.
//!
//! An address is proven with a code before anything is created or changed for it.
//!
//! An account from before keeps its row and logs in with its password, although nobody proved its
//! address: a login shows only what belongs to that account. The owner of the address can take it
//! over with a new password, which ends all sessions. One that only had a social link sets its first
//! password the same way.

use std::sync::Arc;

use anyhow::Context;
use axum::http::StatusCode;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};

use crate::{
    dto::auth::{
        AccountResponse, ChangePasswordRequest, CodeRequest, CodeSentResponse, Credentials,
        ResetPasswordRequest, SignupRequest,
    },
    error::{AppError, AppResult},
    middleware::auth::{logged_out, Session},
    services::{
        consent::{self, Source},
        letter::Letter,
        limit::LoginLimits,
        mail::{MailError, Mailer},
        mail_code::{self, Started, Waiting},
        password,
    },
};

/// A session ends this long after it was last used,
const IDLE_SESSION_DAYS: i32 = 90;
/// and this long after the login.
pub const MAX_SESSION_DAYS: i32 = 365;

const MAX_EMAIL_CHARS: usize = 254;

/// What the mails of a mailbox are counted by
const SIGNUP: &str = "signup";
const NEW_PASSWORD: &str = "password";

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

/// Creates nothing but a sign-up that waits for its code. Whether the address has an account is told
/// only in the mail: both ways do the same work and send one.
pub async fn start_signup(
    db: &PgPool,
    limits: &LoginLimits,
    mailer: Option<&Mailer>,
    client: &str,
    request: SignupRequest,
) -> AppResult<CodeSentResponse> {
    let mailer = mailer.ok_or_else(signup_closed)?;
    let email = normalize_email(&request.email);
    check_new_email(&email)?;
    password::check_new(&request.password)?;
    let ad_wording = match request.ad_consent_version {
        Some(version) => Some(consent::check_version(version)?),
        None => None,
    };
    limits.client(client)?;
    limits.mail(client, SIGNUP, &email)?;
    let hash = limits.hashing.hash(request.password).await?;

    let is_free = find_login(db, &email).await?.is_none();
    let waiting = Waiting::Signup {
        password_hash: &hash,
        ad_wording,
    };
    let started = mail_code::start(db, &email, waiting, is_free).await?;
    if let Err(e) = send_signup_mail(db, mailer, &email, &started, is_free).await {
        // The person sends the form again.
        mail_code::forget(db, &started.id).await?;
        return Err(e.into());
    }
    Ok(started.response())
}

pub async fn resend_signup_code(
    db: &PgPool,
    limits: &LoginLimits,
    mailer: Option<&Mailer>,
    client: &str,
    request_id: &str,
) -> AppResult<CodeSentResponse> {
    let mailer = mailer.ok_or_else(signup_closed)?;
    let email = mail_code::signup_email(db, request_id).await?;
    limits.mail(client, SIGNUP, &email)?;
    let is_free = find_login(db, &email).await?.is_none();
    let started = mail_code::renew(db, request_id, is_free).await?;
    send_signup_mail(db, mailer, &email, &started, is_free).await?;
    Ok(started.response())
}

/// Returns the new account and the value for the session cookie.
pub async fn finish_signup(
    db: &PgPool,
    mailer: Option<Arc<Mailer>>,
    request: CodeRequest,
) -> AppResult<(AccountResponse, String)> {
    let proven = mail_code::check(db, &request.request_id, &request.code, true).await?;
    let hash = proven.password_hash.context("a sign-up has a password")?;

    let mut tx = db.begin().await?;
    mail_code::use_up(&mut tx, &request.request_id).await?;
    // The column must be filled. Nobody sees this name.
    let nickname = format!("여행자_{:08x}", rand::random::<u32>());
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO tb_user
             (email, oauth_provider, oauth_id, nickname, password_hash, email_verified_at)
         SELECT $1, 'local', $2, $3, $4, NOW()
         WHERE NOT EXISTS (SELECT 1 FROM tb_user WHERE lower(email) = $1)
         ON CONFLICT DO NOTHING
         RETURNING id",
    )
    .bind(&proven.email)
    .bind(random_hex())
    .bind(nickname)
    .bind(&hash)
    .fetch_optional(&mut *tx)
    .await
    .context("account insert failed")?;
    let id = id.ok_or_else(email_taken)?;
    if let Some(wording) = &proven.ad_wording {
        // Decided when the form was sent, not when the code was typed.
        let decided_at = proven.created_at;
        consent::record(&mut tx, id, true, wording, Source::Signup, decided_at).await?;
    }
    let token = start_session(&mut tx, id, &hash)
        .await?
        .ok_or_else(wrong_login)?;
    tx.commit().await?;

    // With a consent, the task for its result sends the welcome too.
    if let (Some(mailer), None) = (mailer, &proven.ad_wording) {
        let db = db.clone();
        tokio::spawn(async move { mailer.send(&db, &proven.email, &Letter::welcome()).await });
    }
    Ok((get_account(db, id).await?, token))
}

/// The answer, also about a mail server that does not work, is the same without an account. So the
/// mail itself is sent after it.
pub async fn send_password_code(
    db: &PgPool,
    limits: &LoginLimits,
    mailer: Option<Arc<Mailer>>,
    client: &str,
    email: &str,
) -> AppResult<CodeSentResponse> {
    let mailer = mailer.ok_or(AppError::Refused {
        status: StatusCode::SERVICE_UNAVAILABLE,
        code: "MAIL_CLOSED",
        message: "지금은 비밀번호를 다시 설정할 수 없어요.",
    })?;
    let email = normalize_email(email);
    check_new_email(&email)?;
    limits.mail(client, NEW_PASSWORD, &email)?;
    mailer.check(db).await?;

    let login = find_login(db, &email).await?;
    let waiting = Waiting::NewPassword {
        user_id: login.as_ref().map(|login| login.id),
    };
    let started = mail_code::start(db, &email, waiting, login.is_some()).await?;
    if let Some(login) = login {
        let db = db.clone();
        let letter = Letter::password_code(&started.code);
        tokio::spawn(async move { mailer.send(&db, &login.email, &letter).await });
    }
    Ok(started.response())
}

/// Sets the first password too, for an account that only had a social link: the code proves that the
/// address is theirs. Ends all sessions and returns the value for the cookie of a new one.
pub async fn reset_password(
    db: &PgPool,
    limits: &LoginLimits,
    request: ResetPasswordRequest,
) -> AppResult<(AccountResponse, String)> {
    password::check_new(&request.new_password)?;
    let proven = mail_code::check(db, &request.request_id, &request.code, false).await?;
    let id = proven.user_id.context("a sent code has an account")?;
    let hash = limits.hashing.hash(request.new_password).await?;

    let mut tx = db.begin().await?;
    mail_code::use_up(&mut tx, &request.request_id).await?;
    sqlx::query(
        "UPDATE tb_user SET password_hash = $2,
             email_verified_at = COALESCE(email_verified_at, NOW())
         WHERE id = $1",
    )
    .bind(id)
    .bind(&hash)
    .execute(&mut *tx)
    .await
    .context("password update failed")?;
    for old in [
        "DELETE FROM tb_user_session WHERE user_id = $1",
        "DELETE FROM tb_mail_code WHERE user_id = $1",
    ] {
        sqlx::query(old)
            .bind(id)
            .execute(&mut *tx)
            .await
            .context("session delete failed")?;
    }
    let token = start_session(&mut tx, id, &hash)
        .await?
        .ok_or_else(wrong_login)?;
    tx.commit().await?;

    limits.forget_account(&proven.email);
    limits.forget_account(&account_key(id));
    Ok((get_account(db, id).await?, token))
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
    Ok((get_account(db, login.id).await?, token))
}

pub async fn get_account(db: &PgPool, user_id: i64) -> AppResult<AccountResponse> {
    let account: Option<AccountResponse> = sqlx::query_as(
        "SELECT u.id AS account_id, u.email, u.email_verified_at IS NOT NULL AS email_verified,
                COALESCE(c.agreed, FALSE) AS ad_consent, c.decided_at AS ad_consent_changed_at
         FROM tb_user u
         LEFT JOIN LATERAL (SELECT agreed, decided_at FROM tb_ad_consent
                            WHERE user_id = u.id ORDER BY id DESC LIMIT 1) c ON TRUE
         WHERE u.id = $1",
    )
    .bind(user_id)
    .fetch_optional(db)
    .await
    .context("account query failed")?;
    account.ok_or_else(logged_out)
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
    if !replace_password(db, session.user_id, &old, &new, &session.token).await? {
        return Err(wrong_password());
    }
    Ok(())
}

/// Everything of the person hangs on the row of the account and goes with it, the consents too: the law
/// names no time for which they must stay. Only waiting sign-ups have nothing but the address.
pub async fn delete_account(
    db: &PgPool,
    limits: &LoginLimits,
    client: &str,
    user_id: i64,
    password: String,
) -> AppResult<()> {
    let hash = check_password(db, limits, client, user_id, password).await?;
    let deleted: Option<String> = sqlx::query_scalar(
        "WITH account AS (
             DELETE FROM tb_user WHERE id = $1 AND password_hash = $2 RETURNING email
         ), waiting AS (
             DELETE FROM tb_mail_code WHERE email = (SELECT lower(email) FROM account)
         )
         SELECT email FROM account",
    )
    .bind(user_id)
    .bind(hash)
    .fetch_optional(db)
    .await
    .context("account delete failed")?;
    if deleted.is_none() {
        return Err(wrong_password());
    }
    Ok(())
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

async fn send_signup_mail(
    db: &PgPool,
    mailer: &Mailer,
    email: &str,
    started: &Started,
    is_free: bool,
) -> Result<(), MailError> {
    let letter = if is_free {
        Letter::signup_code(&started.code)
    } else {
        Letter::account_exists()
    };
    mailer.send(db, email, &letter).await
}

fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// What a mail can be sent to
fn check_new_email(email: &str) -> AppResult<()> {
    let has_two_parts = email.split_once('@').is_some_and(|(name, domain)| {
        !name.is_empty() && !domain.contains('@') && domain.split('.').all(|part| !part.is_empty())
    });
    // Quotes, `\` and `[` spell one mailbox in ever new ways, each with its own limit of mails.
    let is_plain = email.is_ascii()
        && !email.contains(['"', '\\', '['])
        && email.parse::<lettre::Address>().is_ok();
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
    let account = account_key(user_id);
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
    keep: &TokenHash,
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
    sqlx::query("DELETE FROM tb_user_session WHERE user_id = $1 AND token_hash <> $2")
        .bind(user_id)
        .bind(keep.bytes())
        .execute(&mut *tx)
        .await
        .context("session delete failed")?;
    // A code for a new password that was asked for before is of no use any more.
    sqlx::query("DELETE FROM tb_mail_code WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .context("code delete failed")?;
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
pub fn random_hex() -> String {
    format!(
        "{:032x}{:032x}",
        rand::random::<u128>(),
        rand::random::<u128>()
    )
}

/// What wrong passwords of someone who is logged in are counted by
fn account_key(user_id: i64) -> String {
    format!("account {user_id}")
}

fn signup_closed() -> AppError {
    AppError::Refused {
        status: StatusCode::SERVICE_UNAVAILABLE,
        code: "SIGNUP_CLOSED",
        message: "지금은 가입할 수 없어요.",
    }
}

fn email_taken() -> AppError {
    AppError::Refused {
        status: StatusCode::CONFLICT,
        code: "EMAIL_TAKEN",
        message: "이미 가입한 이메일이에요.",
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
        // 254 characters: a name has at most 64, a part of the domain at most 63.
        let [a, b, c, d] = [("a", 64), ("b", 63), ("c", 63), ("d", 57)].map(|(s, n)| s.repeat(n));
        let longest = format!("{a}@{b}.{c}.{d}.com");
        for fine in ["a@b.co", "first.last+tag@mail.example.com", &longest] {
            assert!(check_new_email(fine).is_ok(), "{fine}");
        }
        let too_long = format!("{a}@{b}.{c}.{d}d.com");
        for refused in [
            "",
            "user",
            "@b.co",
            "a@",
            "a@b",
            "a@b..co",
            "a@.co",
            "a@b.",
            "a@b@c.co",
            "a b@c.co",
            "가@b.co",
            "a\0@b.co",
            "\"a\"@b.co",
            "a\\b@c.co",
            "a@[1.2.3.4]",
            &too_long,
        ] {
            assert!(check_new_email(refused).is_err(), "{refused}");
        }
    }
}
