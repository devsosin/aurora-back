use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use thiserror::Error;

pub type AppResult<T> = Result<T, AppError>;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("{0}")]
    BadRequest(String),

    #[error("{0}")]
    Unauthorized(String),

    #[error("{0}")]
    Forbidden(String),

    #[error("{0}")]
    NotFound(String),

    #[error("{0}")]
    Validation(String),

    /// An answer that the frontend tells apart by its code
    #[error("{message}")]
    Refused {
        status: StatusCode,
        code: &'static str,
        message: &'static str,
    },

    #[error("wrong code")]
    WrongCode { tries_left: i16 },

    #[error("too many attempts")]
    TooManyAttempts { wait_secs: u64 },

    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        AppError::Internal(e.into())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, error_code, message) = match &self {
            AppError::BadRequest(msg) => (StatusCode::BAD_REQUEST, "BAD_REQUEST", msg.clone()),
            AppError::Unauthorized(msg) => (StatusCode::UNAUTHORIZED, "UNAUTHORIZED", msg.clone()),
            AppError::Forbidden(msg) => (StatusCode::FORBIDDEN, "FORBIDDEN", msg.clone()),
            AppError::NotFound(msg) => (StatusCode::NOT_FOUND, "NOT_FOUND", msg.clone()),
            AppError::Validation(msg) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "VALIDATION_ERROR",
                msg.clone(),
            ),
            AppError::Refused {
                status,
                code,
                message,
            } => (*status, *code, message.to_string()),
            AppError::TooManyAttempts { wait_secs } => return too_many_attempts(*wait_secs),
            AppError::WrongCode { tries_left } => return wrong_code(*tries_left),
            AppError::Internal(e) => {
                tracing::error!("Internal error: {:?}", e);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "INTERNAL_SERVER_ERROR",
                    "서버 내부 오류가 발생했습니다.".to_string(),
                )
            }
        };

        (
            status,
            Json(json!({
                "message": message,
                "error_code": error_code
            })),
        )
            .into_response()
    }
}

fn wrong_code(tries_left: i16) -> Response {
    let message = if tries_left > 0 {
        format!("코드가 맞지 않아요. {tries_left}번 더 입력할 수 있어요.")
    } else {
        "코드가 맞지 않아요. 새 코드를 받아 주세요.".to_owned()
    };
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({
            "message": message,
            "error_code": "WRONG_CODE",
            "triesLeft": tries_left
        })),
    )
        .into_response()
}

fn too_many_attempts(wait_secs: u64) -> Response {
    let wait = match wait_secs.div_ceil(60) {
        minutes @ ..=120 => format!("{minutes}분"),
        minutes => format!("{}시간", minutes.div_ceil(60)),
    };
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({
            "message": format!("여러 번 시도해서 잠시 막혔어요. {wait} 뒤에 다시 시도해 주세요."),
            "error_code": "TOO_MANY_ATTEMPTS",
            "retryAfter": wait_secs
        })),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(wait_secs));
    response
}
