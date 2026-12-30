use axum::{
    async_trait,
    extract::{FromRequest, Request},
    http::StatusCode,
    Json,
};
use serde::de::DeserializeOwned;

use crate::error::AppError;

/// JSON whose rejection has the error format of this API and repeats nothing of the body.
pub struct JsonBody<T>(pub T);

#[async_trait]
impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for JsonBody<T> {
    type Rejection = AppError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(request, state).await {
            Ok(Json(body)) => Ok(JsonBody(body)),
            Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(AppError::Refused {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                code: "TOO_LARGE",
                message: "보낸 내용이 너무 커요.",
            }),
            Err(_) => Err(AppError::BadRequest(
                "요청 형식이 올바르지 않아요.".to_owned(),
            )),
        }
    }
}
