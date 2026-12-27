use axum::{
    extract::{rejection::JsonRejection, Path, State},
    http::StatusCode,
    Json,
};

use crate::{
    dto::report::{CreateReportRequest, PlaceReportItem},
    error::{AppError, AppResult},
    services, AppState,
};

pub async fn create_report(
    State(state): State<AppState>,
    Path(place_id): Path<i32>,
    payload: Result<Json<CreateReportRequest>, JsonRejection>,
) -> AppResult<StatusCode> {
    let Json(payload) = payload.map_err(|_| {
        AppError::BadRequest("answer는 same, closed, open, differs 중 하나여야 합니다.".to_owned())
    })?;
    services::report::create_report(&state.db, place_id, payload.answer).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_reports(State(state): State<AppState>) -> AppResult<Json<Vec<PlaceReportItem>>> {
    let reports = services::report::list_reports(&state.db).await?;
    Ok(Json(reports))
}
