//! What visitors say about the information of a place: counts per day and nothing about the visitor.

use anyhow::Context;
use sqlx::PgPool;

use crate::{
    dto::report::{PlaceReportItem, ReportAnswer},
    error::{AppError, AppResult},
};

pub async fn create_report(db: &PgPool, place_id: i32, answer: ReportAnswer) -> AppResult<()> {
    let affected = sqlx::query(
        "INSERT INTO tb_place_report (place_id, answer, reported_on)
         SELECT id, $2, (now() AT TIME ZONE 'Asia/Seoul')::date FROM tb_place WHERE id = $1
         ON CONFLICT (place_id, answer, reported_on)
         DO UPDATE SET count = tb_place_report.count + 1",
    )
    .bind(place_id)
    .bind(answer)
    .execute(db)
    .await
    .context("장소 제보 저장 중 오류가 발생했습니다.")?
    .rows_affected();

    if affected == 0 {
        return Err(AppError::NotFound(format!(
            "장소 {place_id}를 찾을 수 없습니다."
        )));
    }
    Ok(())
}

/// Places with reports after the day they were last checked, the most reports first. A fact that was
/// replaced was a check too, one that was undone was not.
pub async fn list_reports(db: &PgPool) -> AppResult<Vec<PlaceReportItem>> {
    sqlx::query_as(
        "WITH checked AS (
             SELECT COALESCE(r.new_place_id, f.place_id) AS place_id, max(f.checked_on) AS day
             FROM tb_place_fact f
             LEFT JOIN tb_place_redirect r ON r.old_place_id = f.place_id
             WHERE f.undone_at IS NULL
             GROUP BY 1
         ), report AS (
             SELECT COALESCE(r.new_place_id, p.place_id) AS place_id, p.answer, p.reported_on,
                 p.count
             FROM tb_place_report p
             LEFT JOIN tb_place_redirect r ON r.old_place_id = p.place_id
         )
         SELECT report.place_id,
             COALESCE(sum(count) FILTER (WHERE answer = 'same'), 0) AS same,
             COALESCE(sum(count) FILTER (WHERE answer = 'closed'), 0) AS closed,
             COALESCE(sum(count) FILTER (WHERE answer = 'open'), 0) AS open,
             COALESCE(sum(count) FILTER (WHERE answer = 'differs'), 0) AS differs
         FROM report
         LEFT JOIN checked ON checked.place_id = report.place_id
         WHERE checked.day IS NULL OR report.reported_on > checked.day
         GROUP BY report.place_id
         ORDER BY sum(count) DESC, report.place_id",
    )
    .fetch_all(db)
    .await
    .context("장소 제보 조회 중 오류가 발생했습니다.")
    .map_err(Into::into)
}
