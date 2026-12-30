//! Consent to advertising mail: decisions, and the mails about their result. No advertising is
//! sent here; what a campaign must do is in the README.

use std::{sync::Arc, time::Duration};

use anyhow::Context;
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use sqlx::{FromRow, PgConnection, PgPool};
use tokio::sync::Notify;

use crate::{
    error::{AppError, AppResult},
    middleware::auth::logged_out,
    services::{letter::Letter, limit::LoginLimits, mail::Mailer, mail_code},
};

/// Raise it with every change of `WORDING`. The old text stays with those who agreed to it.
pub const WORDING_VERSION: i32 = 1;
/// It must be called 광고성 정보: KISA does not accept a consent to "마케팅" or "혜택 알림".
pub const WORDING: &str =
    "[선택] 광고성 정보 수신 동의: 오로라가 보내는 광고성 정보를 이메일로 받을게요.\n\
    동의하면 오로라가 여행지 추천, 새 기능, 이벤트를 알리는 광고를 이메일로 보내요. \
    동의하지 않아도 가입할 수 있고, 모든 기능을 똑같이 쓸 수 있어요. \
    동의는 언제든 계정 화면이나 광고 메일의 수신거부 링크에서 철회할 수 있어요.";

const PAUSE: Duration = Duration::from_secs(60 * 60);
/// The law gives 14 days for the mail about the result.
const NOTICE_DAYS: i32 = 14;
const RETRY_HOURS: i32 = 6;

#[derive(Clone, Copy)]
pub enum Source {
    Signup,
    Account,
    Link,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Signup => "signup",
            Source::Account => "account",
            Source::Link => "link",
        }
    }
}

#[derive(FromRow)]
struct Notice {
    id: i64,
    agreed: bool,
    source: String,
    decided_at: DateTime<Utc>,
    email: String,
    withdraw_token: String,
}

/// The text that this version belongs to, if it is the one that is shown now.
pub fn check_version(version: i32) -> AppResult<&'static str> {
    if version == WORDING_VERSION {
        return Ok(WORDING);
    }
    Err(AppError::Refused {
        status: StatusCode::UNPROCESSABLE_ENTITY,
        code: "OLD_CONSENT_TEXT",
        message: "동의 문구가 바뀌었어요. 새 문구를 확인하고 다시 동의해 주세요.",
    })
}

pub async fn record(
    db: &mut PgConnection,
    user_id: i64,
    agreed: bool,
    wording: &str,
    source: Source,
    decided_at: DateTime<Utc>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO tb_ad_consent (user_id, agreed, wording, source, decided_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(user_id)
    .bind(agreed)
    .bind(wording)
    .bind(source.name())
    .bind(decided_at)
    .execute(db)
    .await
    .context("consent insert failed")?;
    Ok(())
}

/// Only for a proven address: otherwise the consent could be that of someone else.
pub async fn agree(db: &PgPool, limits: &LoginLimits, user_id: i64, version: i32) -> AppResult<()> {
    let wording = check_version(version)?;
    let mut tx = db.begin().await?;
    if !lock_account(&mut tx, user_id).await? {
        return Err(AppError::Refused {
            status: StatusCode::FORBIDDEN,
            code: "EMAIL_NOT_VERIFIED",
            message:
                "먼저 이메일 인증이 필요해요. 비밀번호를 다시 설정하면 이메일 인증도 함께 끝나요.",
        });
    }
    if last(&mut tx, user_id)
        .await?
        .is_some_and(|(agreed, ..)| agreed)
    {
        return Ok(());
    }
    // Each one sends a mail. A withdrawal is never refused, and there can be only one for each.
    limits.consent(&user_id.to_string())?;
    record(&mut tx, user_id, true, wording, Source::Account, Utc::now()).await?;
    tx.commit().await?;
    Ok(())
}

/// Returns when it was withdrawn, also if that was before; `None` without any consent.
pub async fn withdraw(
    db: &PgPool,
    user_id: i64,
    source: Source,
) -> AppResult<Option<DateTime<Utc>>> {
    let mut tx = db.begin().await?;
    lock_account(&mut tx, user_id).await?;
    let Some((agreed, wording, decided_at)) = last(&mut tx, user_id).await? else {
        return Ok(None);
    };
    if !agreed {
        return Ok(Some(decided_at));
    }
    let now = Utc::now();
    record(&mut tx, user_id, false, &wording, source, now).await?;
    tx.commit().await?;
    Ok(Some(now))
}

/// The account that a link in a mail belongs to
pub async fn find_by_token(db: &PgPool, token: &str) -> AppResult<Option<i64>> {
    // Anything else is an error for PostgreSQL.
    let is_uuid = token.len() == 36
        && token.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        });
    if !is_uuid {
        return Ok(None);
    }
    let id = sqlx::query_scalar("SELECT id FROM tb_user WHERE withdraw_token = $1::uuid")
        .bind(token)
        .fetch_optional(db)
        .await
        .context("withdraw token query failed")?;
    Ok(id)
}

/// Runs as long as the server: removes old codes and sends what is due, every hour and when woken.
pub async fn keep_up(db: PgPool, mailer: Option<Arc<Mailer>>, wake: Arc<Notify>) {
    loop {
        if let Err(e) = mail_code::delete_old(&db).await {
            tracing::error!("old codes were not removed: {e:?}");
        }
        if let Some(mailer) = &mailer {
            if let Err(e) = send_notices(&db, mailer).await {
                tracing::error!("consent results were not sent: {e:?}");
            }
        }
        tokio::select! {
            () = tokio::time::sleep(PAUSE) => {}
            () = wake.notified() => {}
        }
    }
}

/// Sends the results that nobody has got yet, up to the first failure.
pub async fn send_notices(db: &PgPool, mailer: &Mailer) -> AppResult<()> {
    let due: Vec<Notice> = sqlx::query_as(
        "SELECT c.id, c.agreed, c.source, c.decided_at, u.email,
                u.withdraw_token::text AS withdraw_token
         FROM tb_ad_consent c JOIN tb_user u ON u.id = c.user_id
         WHERE c.notified_at IS NULL AND u.email IS NOT NULL
           AND c.decided_at > NOW() - make_interval(days => $1)
           AND (c.notice_tried_at IS NULL
                OR c.notice_tried_at < NOW() - make_interval(hours => $2))
         ORDER BY c.id",
    )
    .bind(NOTICE_DAYS)
    .bind(RETRY_HOURS)
    .fetch_all(db)
    .await
    .context("due notice query failed")?;

    for notice in due {
        let letter = if notice.source == Source::Signup.name() {
            Letter::welcome_with_consent(notice.decided_at, &notice.withdraw_token)
        } else {
            Letter::consent(notice.agreed, notice.decided_at, &notice.withdraw_token)
        };
        let sent = mailer.send(db, &notice.email, &letter).await.is_ok();
        sqlx::query(
            "UPDATE tb_ad_consent
             SET notice_tried_at = NOW(), notified_at = CASE WHEN $2 THEN NOW() END
             WHERE id = $1",
        )
        .bind(notice.id)
        .bind(sent)
        .execute(db)
        .await
        .context("notice update failed")?;
        if !sent {
            break;
        }
    }
    Ok(())
}

/// Returns whether its address is proven.
async fn lock_account(db: &mut PgConnection, user_id: i64) -> AppResult<bool> {
    let verified: Option<bool> = sqlx::query_scalar(
        "SELECT email_verified_at IS NOT NULL FROM tb_user WHERE id = $1 FOR UPDATE",
    )
    .bind(user_id)
    .fetch_optional(db)
    .await
    .context("account lock failed")?;
    verified.ok_or_else(logged_out)
}

async fn last(
    db: &mut PgConnection,
    user_id: i64,
) -> AppResult<Option<(bool, String, DateTime<Utc>)>> {
    let row = sqlx::query_as(
        "SELECT agreed, wording, decided_at FROM tb_ad_consent
         WHERE user_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(user_id)
    .fetch_optional(db)
    .await
    .context("consent query failed")?;
    Ok(row)
}
