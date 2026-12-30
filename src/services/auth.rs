use anyhow::Context;
use chrono::Utc;
use jsonwebtoken::{encode, EncodingKey, Header};

use crate::{
    error::{AppError, AppResult},
    middleware::auth::Claims,
};

pub(crate) fn create_token(user_id: i64, secret: &str, expiry_hours: i64) -> AppResult<String> {
    let exp = (Utc::now() + chrono::Duration::hours(expiry_hours)).timestamp() as usize;
    let claims = Claims {
        sub: user_id.to_string(),
        exp,
    };

    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .context("JWT 토큰 생성 실패")
    .map_err(AppError::Internal)
}
