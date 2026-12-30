//! Trips of an account. The server keeps each one as the document that the browser sends and looks
//! only at its size, `id` and `v` (the number of its format).

use anyhow::Context;
use axum::http::StatusCode;
use serde_json::Value;
use sqlx::{types::Json, PgConnection, PgPool};

use crate::{
    dto::trip::SaveTripRequest,
    error::{AppError, AppResult},
    middleware::auth::logged_out,
};

const MAX_ID_CHARS: usize = 40;
/// Of one document, written as compact JSON
const MAX_DOC_BYTES: usize = 128 * 1024;
const MAX_TRIPS: i64 = 100;
/// Of all documents of an account, as PostgreSQL writes them
const MAX_ACCOUNT_BYTES: i64 = 2 * 1024 * 1024;

pub enum Change {
    Done {
        rev: i64,
    },
    /// Another device was first. `doc` is what the server has, `None` with revision 0 if the trip
    /// is not there any more.
    Conflict {
        rev: i64,
        doc: Option<Value>,
    },
}

pub async fn get_rev(db: &PgPool, user_id: i64) -> AppResult<i64> {
    let rev: Option<i64> = sqlx::query_scalar("SELECT trip_rev FROM tb_user WHERE id = $1")
        .bind(user_id)
        .fetch_optional(db)
        .await
        .context("trip revision query failed")?;
    rev.ok_or_else(logged_out)
}

/// The answer as JSON text. PostgreSQL writes it, so that no document is taken apart here.
pub async fn list_trips(db: &PgPool, user_id: i64) -> AppResult<String> {
    sqlx::query_scalar(
        "SELECT json_build_object('trips', COALESCE(
             json_agg(json_build_object('id', id, 'rev', rev, 'doc', doc) ORDER BY id), '[]'
         ))::text
         FROM tb_user_trip WHERE user_id = $1",
    )
    .bind(user_id)
    .fetch_one(db)
    .await
    .context("trip list query failed")
    .map_err(Into::into)
}

/// The same document again is always fine, so a browser that got no answer can repeat its request.
pub async fn save_trip(
    db: &PgPool,
    user_id: i64,
    id: &str,
    request: SaveTripRequest,
) -> AppResult<Change> {
    let version = check_doc(id, &request.doc)?;
    let doc = Json(&request.doc);

    let mut tx = db.begin().await?;
    let account_rev = lock_account(&mut tx, user_id).await?;
    let stored: Option<(i64, bool, Option<i64>)> = sqlx::query_as(
        "SELECT rev, doc = $3, (doc->>'v')::bigint FROM tb_user_trip WHERE user_id = $1 AND id = $2",
    )
    .bind(user_id)
    .bind(id)
    .bind(doc)
    .fetch_optional(&mut *tx)
    .await
    .map_err(refused_by_postgres)?;

    match stored {
        Some((rev, true, _)) => return Ok(Change::Done { rev }),
        Some((_, _, Some(stored_version))) if version < stored_version => {
            return Err(AppError::Refused {
                status: StatusCode::UNPROCESSABLE_ENTITY,
                code: "OLD_TRIP_VERSION",
                message: "화면이 오래됐어요. 새로고침한 뒤 다시 시도해 주세요.",
            });
        }
        Some((rev, ..)) if rev != request.base_rev => {
            let doc = get_doc(&mut tx, user_id, id).await?;
            return Ok(Change::Conflict { rev, doc });
        }
        None if request.base_rev != 0 => return Ok(Change::Conflict { rev: 0, doc: None }),
        _ => {}
    }

    let (others, bytes): (i64, i64) = sqlx::query_as(
        "SELECT count(*), COALESCE(sum(octet_length(doc::text)), 0)::bigint
                + octet_length($3::jsonb::text)
         FROM tb_user_trip WHERE user_id = $1 AND id <> $2",
    )
    .bind(user_id)
    .bind(id)
    .bind(doc)
    .fetch_one(&mut *tx)
    .await
    .context("trip limit query failed")?;
    if others >= MAX_TRIPS {
        return Err(AppError::Refused {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "TOO_MANY_TRIPS",
            message: "일정은 100개까지 저장할 수 있어요.",
        });
    }
    if bytes > MAX_ACCOUNT_BYTES {
        return Err(AppError::Refused {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "TRIPS_TOO_LARGE",
            message: "저장할 수 있는 공간이 부족해요. 지난 일정을 지우고 다시 시도해 주세요.",
        });
    }

    let rev = account_rev + 1;
    sqlx::query(
        "INSERT INTO tb_user_trip (user_id, id, rev, doc) VALUES ($1, $2, $3, $4)
         ON CONFLICT (user_id, id)
         DO UPDATE SET rev = EXCLUDED.rev, doc = EXCLUDED.doc, updated_at = NOW()",
    )
    .bind(user_id)
    .bind(id)
    .bind(rev)
    .bind(doc)
    .execute(&mut *tx)
    .await
    .context("trip save failed")?;
    set_rev(&mut tx, user_id, rev).await?;
    tx.commit().await?;
    Ok(Change::Done { rev })
}

/// A trip that is not there is deleted already.
pub async fn delete_trip(db: &PgPool, user_id: i64, id: &str, base_rev: i64) -> AppResult<Change> {
    check_id(id)?;
    let mut tx = db.begin().await?;
    let account_rev = lock_account(&mut tx, user_id).await?;
    let stored: Option<i64> =
        sqlx::query_scalar("SELECT rev FROM tb_user_trip WHERE user_id = $1 AND id = $2")
            .bind(user_id)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .context("trip query failed")?;
    let Some(stored) = stored else {
        return Ok(Change::Done { rev: account_rev });
    };
    if stored != base_rev {
        let doc = get_doc(&mut tx, user_id, id).await?;
        return Ok(Change::Conflict { rev: stored, doc });
    }

    sqlx::query("DELETE FROM tb_user_trip WHERE user_id = $1 AND id = $2")
        .bind(user_id)
        .bind(id)
        .execute(&mut *tx)
        .await
        .context("trip delete failed")?;
    let rev = account_rev + 1;
    set_rev(&mut tx, user_id, rev).await?;
    tx.commit().await?;
    Ok(Change::Done { rev })
}

/// Returns the version of the document.
fn check_doc(id: &str, doc: &Value) -> AppResult<i64> {
    check_id(id)?;
    let version = doc["v"].as_i64().filter(|v| *v > 0);
    let Some(version) = version.filter(|_| doc["id"] == id) else {
        return Err(bad_trip());
    };
    if doc.to_string().len() > MAX_DOC_BYTES {
        return Err(AppError::Refused {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            code: "TOO_LARGE",
            message: "일정 하나에 저장할 수 있는 양을 넘었어요. 긴 메모를 줄여 주세요.",
        });
    }
    Ok(version)
}

fn check_id(id: &str) -> AppResult<()> {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if id.is_empty() || id.len() > MAX_ID_CHARS || !id.chars().all(is_plain) {
        return Err(bad_trip());
    }
    Ok(())
}

fn bad_trip() -> AppError {
    AppError::BadRequest("일정의 형식이 올바르지 않아요.".to_owned())
}

/// PostgreSQL stores no NUL character in JSON. Its message quotes the text, so it is not logged.
fn refused_by_postgres(e: sqlx::Error) -> AppError {
    let code = e.as_database_error().and_then(|e| e.code());
    if code.is_some_and(|code| code.starts_with("22")) {
        return bad_trip();
    }
    e.into()
}

/// Makes the changes of two devices wait for each other. Returns the revision of the account.
async fn lock_account(tx: &mut PgConnection, user_id: i64) -> AppResult<i64> {
    let rev: Option<i64> =
        sqlx::query_scalar("SELECT trip_rev FROM tb_user WHERE id = $1 FOR NO KEY UPDATE")
            .bind(user_id)
            .fetch_optional(tx)
            .await
            .context("account lock failed")?;
    rev.ok_or_else(logged_out)
}

async fn set_rev(tx: &mut PgConnection, user_id: i64, rev: i64) -> AppResult<()> {
    sqlx::query("UPDATE tb_user SET trip_rev = $2 WHERE id = $1")
        .bind(user_id)
        .bind(rev)
        .execute(tx)
        .await
        .context("trip revision update failed")?;
    Ok(())
}

async fn get_doc(tx: &mut PgConnection, user_id: i64, id: &str) -> AppResult<Option<Value>> {
    let doc: Option<Json<Value>> =
        sqlx::query_scalar("SELECT doc FROM tb_user_trip WHERE user_id = $1 AND id = $2")
            .bind(user_id)
            .bind(id)
            .fetch_optional(tx)
            .await
            .context("trip query failed")?;
    Ok(doc.map(|Json(doc)| doc))
}
