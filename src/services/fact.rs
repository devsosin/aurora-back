//! What is known about a place today: closed, paused, hours, fees, booking. aurora-collector loads
//! the facts that the owner approved.

use anyhow::Context;
use sqlx::PgPool;

use crate::{dto::place::PlaceFact, error::AppResult};

/// The facts of today with their kept place, the kind that matters most for a visit first. The day
/// is that of the visitors, not of the server.
const CURRENT_SQL: &str = "
    SELECT COALESCE(r.new_place_id, f.place_id) AS kept_id, f.*,
        array_position(
            ARRAY['closed', 'paused', 'partial', 'open', 'hours', 'fee', 'booking'], f.kind
        ) AS rank
    FROM tb_place_fact f
    LEFT JOIN tb_place_redirect r ON r.old_place_id = f.place_id
    CROSS JOIN (SELECT (now() AT TIME ZONE 'Asia/Seoul')::date AS day) AS today
    WHERE f.undone_at IS NULL AND f.replaced_batch_id IS NULL
      AND COALESCE(f.starts_on <= today.day, TRUE)
      AND COALESCE(f.ends_on >= today.day, TRUE)";

/// The kept places that cannot be visited as usual today, as a table
/// `(place_id, status, is_closed)`, where `status` is a `PlaceStatus`.
pub(crate) fn statuses_sql() -> String {
    format!(
        "(
            SELECT DISTINCT ON (kept_id) kept_id AS place_id, kind = 'closed' AS is_closed,
                json_build_object('kind', kind, 'text', text, 'endsOn', ends_on) AS status
            FROM ({CURRENT_SQL}) AS fact
            WHERE kind IN ('closed', 'paused', 'partial')
            ORDER BY kept_id, rank, checked_on DESC, id DESC
        )"
    )
}

/// The facts of a kept place, those of places merged into it included.
pub async fn of_place(db: &PgPool, kept_id: i32) -> AppResult<Vec<PlaceFact>> {
    sqlx::query_as(&format!(
        "SELECT kind, text, starts_on, ends_on, source_url, source_label, checked_on
         FROM ({CURRENT_SQL}) AS fact
         WHERE kept_id = $1
         ORDER BY rank, checked_on DESC, id DESC"
    ))
    .bind(kept_id)
    .fetch_all(db)
    .await
    .context("장소의 최신 정보 조회 중 오류가 발생했습니다.")
    .map_err(Into::into)
}
