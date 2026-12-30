use axum::{
    extract::{rejection::QueryRejection, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};

use crate::{
    dto::trip::{DeleteTripQuery, SaveTripRequest, SavedTripResponse, TripConflictResponse},
    error::{AppError, AppResult},
    middleware::{auth::Session, json::JsonBody},
    services::{self, trip::Change},
    AppState,
};

/// 304 if the browser already has this state of the trips.
pub async fn list_trips(
    State(state): State<AppState>,
    session: Session,
    headers: HeaderMap,
) -> AppResult<Response> {
    // Read before the trips: one that changes in between is sent again the next time.
    let rev = services::trip::get_rev(&state.db, session.user_id).await?;
    let etag = format!("\"{}-{rev}\"", session.user_id);
    let etag_header = [(header::ETAG, etag.clone())];
    if is_known(&headers, &etag) {
        return Ok((StatusCode::NOT_MODIFIED, etag_header).into_response());
    }
    let trips = services::trip::list_trips(&state.db, session.user_id).await?;
    let json = [(header::CONTENT_TYPE, "application/json")];
    Ok((etag_header, json, trips).into_response())
}

pub async fn save_trip(
    State(state): State<AppState>,
    Path(id): Path<String>,
    session: Session,
    JsonBody(payload): JsonBody<SaveTripRequest>,
) -> AppResult<Response> {
    let change = services::trip::save_trip(&state.db, session.user_id, &id, payload).await?;
    Ok(answer(change, |rev| {
        Json(SavedTripResponse { rev }).into_response()
    }))
}

pub async fn delete_trip(
    State(state): State<AppState>,
    Path(id): Path<String>,
    session: Session,
    query: Result<Query<DeleteTripQuery>, QueryRejection>,
) -> AppResult<Response> {
    let Query(query) = query.map_err(|_| {
        AppError::BadRequest("baseRev에 지우려는 일정의 rev를 적어 주세요.".to_owned())
    })?;
    let change =
        services::trip::delete_trip(&state.db, session.user_id, &id, query.base_rev).await?;
    Ok(answer(change, |_| StatusCode::NO_CONTENT.into_response()))
}

fn answer(change: Change, done: impl FnOnce(i64) -> Response) -> Response {
    match change {
        Change::Done { rev } => done(rev),
        Change::Conflict { rev, doc } => {
            let body = TripConflictResponse {
                message: "다른 기기에서 먼저 바꾼 일정이에요.",
                error_code: "TRIP_CHANGED",
                rev,
                doc,
            };
            (StatusCode::CONFLICT, Json(body)).into_response()
        }
    }
}

/// nginx marks an ETag as weak (`W/`) when it compresses the answer.
fn is_known(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|known| known.trim().trim_start_matches("W/") == etag)
}
