use anyhow::Context;
use chrono::Utc;
use jsonwebtoken::{encode, EncodingKey, Header};
use sqlx::PgPool;

use crate::{
    config::AppConfig,
    dto::auth::{AuthResponse, LoginRequest, SignupRequest, UserProfile},
    error::{AppError, AppResult},
    middleware::auth::Claims,
};

pub async fn signup(
    db: &PgPool,
    config: &AppConfig,
    req: SignupRequest,
) -> AppResult<AuthResponse> {
    // Check for duplicate email
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tb_user WHERE email = $1)",
    )
    .bind(&req.email)
    .fetch_one(db)
    .await
    .context("이메일 중복 확인 중 오류가 발생했습니다.")?;

    if exists {
        return Err(AppError::Validation(
            "이미 사용 중인 이메일입니다.".to_string(),
        ));
    }

    let password_hash = bcrypt::hash(&req.password, bcrypt::DEFAULT_COST)
        .context("비밀번호 해시 생성 실패")?;

    let row = sqlx::query_as::<_, (i64, String, String, Option<String>)>(
        r#"
        INSERT INTO tb_user (email, oauth_provider, oauth_id, nickname, password_hash)
        VALUES ($1, 'local', $2, $3, $4)
        RETURNING id, email, nickname, profile_image_url
        "#,
    )
    .bind(&req.email)
    .bind(&req.email) // oauth_id = email for local auth
    .bind(&req.nickname)
    .bind(&password_hash)
    .fetch_one(db)
    .await
    .context("사용자 생성 실패")?;

    let (id, email, nickname, profile_image_url) = row;

    // Create default bookmark folder
    sqlx::query("INSERT INTO tb_bookmark_folder (user_id, name) VALUES ($1, '기본 여행')")
        .bind(id)
        .execute(db)
        .await
        .context("기본 북마크 폴더 생성 실패")?;

    let token = create_token(id, &config.jwt_secret, config.jwt_expiry_hours)?;

    Ok(AuthResponse {
        access_token: token,
        token_type: "Bearer".to_string(),
        user: UserProfile {
            id,
            email,
            nickname,
            profile_image_url,
        },
    })
}

pub async fn login(
    db: &PgPool,
    config: &AppConfig,
    req: LoginRequest,
) -> AppResult<AuthResponse> {
    let row = sqlx::query_as::<_, (i64, String, String, Option<String>, Option<String>)>(
        "SELECT id, email, nickname, profile_image_url, password_hash FROM tb_user WHERE email = $1",
    )
    .bind(&req.email)
    .fetch_optional(db)
    .await
    .context("사용자 조회 실패")?
    .ok_or_else(|| {
        AppError::Unauthorized("이메일 또는 비밀번호가 올바르지 않습니다.".to_string())
    })?;

    let (id, email, nickname, profile_image_url, password_hash) = row;

    let hash = password_hash.ok_or_else(|| {
        AppError::Unauthorized(
            "소셜 로그인으로 가입된 계정입니다. 소셜 로그인을 이용해주세요.".to_string(),
        )
    })?;

    let valid =
        bcrypt::verify(&req.password, &hash).context("비밀번호 검증 중 오류가 발생했습니다.")?;

    if !valid {
        return Err(AppError::Unauthorized(
            "이메일 또는 비밀번호가 올바르지 않습니다.".to_string(),
        ));
    }

    let token = create_token(id, &config.jwt_secret, config.jwt_expiry_hours)?;

    Ok(AuthResponse {
        access_token: token,
        token_type: "Bearer".to_string(),
        user: UserProfile {
            id,
            email,
            nickname,
            profile_image_url,
        },
    })
}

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
