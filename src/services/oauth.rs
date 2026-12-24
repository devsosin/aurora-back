use anyhow::Context;
use reqwest::Client;
use serde::Deserialize;
use sqlx::PgPool;

use crate::{
    config::AppConfig,
    dto::auth::{AuthResponse, UserProfile},
    error::{AppError, AppResult},
    services::auth::create_token,
};

// ── Internal types ────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
}

struct OAuthUser {
    provider_id: String,
    email: Option<String>,
    nickname: String,
    profile_image_url: Option<String>,
}

// ── Auth URL builder ──────────────────────────────────────────────────────────

/// Builds the provider's authorization URL.
/// `frontend_redirect_uri` is stored in the OAuth `state` param so the callback
/// knows where to send the user after issuing a JWT.
pub fn get_auth_url(
    provider: &str,
    frontend_redirect_uri: &str,
    config: &AppConfig,
) -> AppResult<String> {
    // The OAuth redirect_uri always points to our backend callback endpoint.
    let backend_callback = callback_uri(provider, config);

    let url = match provider {
        "google" => {
            let client_id = require_config(config.google_client_id.as_deref(), "Google")?;
            let mut url =
                reqwest::Url::parse("https://accounts.google.com/o/oauth2/v2/auth").unwrap();
            url.query_pairs_mut()
                .append_pair("client_id", client_id)
                .append_pair("redirect_uri", &backend_callback)
                .append_pair("response_type", "code")
                .append_pair("scope", "email profile")
                .append_pair("state", frontend_redirect_uri);
            url.to_string()
        }
        "kakao" => {
            let client_id = require_config(config.kakao_client_id.as_deref(), "Kakao")?;
            let mut url = reqwest::Url::parse("https://kauth.kakao.com/oauth/authorize").unwrap();
            url.query_pairs_mut()
                .append_pair("client_id", client_id)
                .append_pair("redirect_uri", &backend_callback)
                .append_pair("response_type", "code")
                .append_pair("state", frontend_redirect_uri);
            url.to_string()
        }
        "naver" => {
            let client_id = require_config(config.naver_client_id.as_deref(), "Naver")?;
            let mut url = reqwest::Url::parse("https://nid.naver.com/oauth2.0/authorize").unwrap();
            url.query_pairs_mut()
                .append_pair("client_id", client_id)
                .append_pair("redirect_uri", &backend_callback)
                .append_pair("response_type", "code")
                .append_pair("state", frontend_redirect_uri);
            url.to_string()
        }
        _ => {
            return Err(AppError::Validation(format!(
                "지원하지 않는 OAuth 제공자입니다: {}",
                provider
            )))
        }
    };

    Ok(url)
}

// ── Callback handler ──────────────────────────────────────────────────────────

pub async fn handle_callback(
    provider: &str,
    code: &str,
    config: &AppConfig,
    db: &PgPool,
) -> AppResult<AuthResponse> {
    let client = Client::new();
    let redirect_uri = callback_uri(provider, config);

    let oauth_user = match provider {
        "google" => {
            let client_id = require_config(config.google_client_id.as_deref(), "Google")?;
            let client_secret = require_config(config.google_client_secret.as_deref(), "Google")?;

            let token: TokenResponse = client
                .post("https://oauth2.googleapis.com/token")
                .form(&[
                    ("code", code),
                    ("client_id", client_id),
                    ("client_secret", client_secret),
                    ("redirect_uri", redirect_uri.as_str()),
                    ("grant_type", "authorization_code"),
                ])
                .send()
                .await
                .context("Google 토큰 교환 실패")?
                .json()
                .await
                .context("Google 토큰 응답 파싱 실패")?;

            fetch_google_user(&client, &token.access_token).await?
        }
        "kakao" => {
            let client_id = require_config(config.kakao_client_id.as_deref(), "Kakao")?;

            let mut form = vec![
                ("code", code.to_string()),
                ("client_id", client_id.to_string()),
                ("redirect_uri", redirect_uri.clone()),
                ("grant_type", "authorization_code".to_string()),
            ];
            if let Some(s) = config.kakao_client_secret.as_deref() {
                form.push(("client_secret", s.to_string()));
            }

            let token: TokenResponse = client
                .post("https://kauth.kakao.com/oauth/token")
                .form(&form)
                .send()
                .await
                .context("Kakao 토큰 교환 실패")?
                .json()
                .await
                .context("Kakao 토큰 응답 파싱 실패")?;

            fetch_kakao_user(&client, &token.access_token).await?
        }
        "naver" => {
            let client_id = require_config(config.naver_client_id.as_deref(), "Naver")?;
            let client_secret = require_config(config.naver_client_secret.as_deref(), "Naver")?;

            let token: TokenResponse = client
                .post("https://nid.naver.com/oauth2.0/token")
                .form(&[
                    ("code", code),
                    ("client_id", client_id),
                    ("client_secret", client_secret),
                    ("redirect_uri", redirect_uri.as_str()),
                    ("grant_type", "authorization_code"),
                    ("state", "aurora"),
                ])
                .send()
                .await
                .context("Naver 토큰 교환 실패")?
                .json()
                .await
                .context("Naver 토큰 응답 파싱 실패")?;

            fetch_naver_user(&client, &token.access_token).await?
        }
        _ => {
            return Err(AppError::Validation(format!(
                "지원하지 않는 OAuth 제공자입니다: {}",
                provider
            )))
        }
    };

    find_or_create_user(provider, oauth_user, config, db).await
}

// ── Provider-specific user info ───────────────────────────────────────────────

#[derive(Deserialize)]
struct GoogleUserInfo {
    id: String,
    email: Option<String>,
    name: Option<String>,
    picture: Option<String>,
}

#[derive(Deserialize)]
struct KakaoUserInfo {
    id: i64,
    kakao_account: Option<KakaoAccount>,
}

#[derive(Deserialize)]
struct KakaoAccount {
    email: Option<String>,
    profile: Option<KakaoProfile>,
}

#[derive(Deserialize)]
struct KakaoProfile {
    nickname: Option<String>,
    profile_image_url: Option<String>,
}

#[derive(Deserialize)]
struct NaverUserInfo {
    response: NaverUserResponse,
}

#[derive(Deserialize)]
struct NaverUserResponse {
    id: String,
    email: Option<String>,
    name: Option<String>,
    nickname: Option<String>,
    profile_image: Option<String>,
}

async fn fetch_google_user(client: &Client, access_token: &str) -> AppResult<OAuthUser> {
    let info: GoogleUserInfo = client
        .get("https://www.googleapis.com/oauth2/v2/userinfo")
        .bearer_auth(access_token)
        .send()
        .await
        .context("Google 사용자 정보 조회 실패")?
        .json()
        .await
        .context("Google 사용자 정보 파싱 실패")?;

    Ok(OAuthUser {
        provider_id: info.id,
        email: info.email,
        nickname: info.name.unwrap_or_else(|| "Google 사용자".to_string()),
        profile_image_url: info.picture,
    })
}

async fn fetch_kakao_user(client: &Client, access_token: &str) -> AppResult<OAuthUser> {
    let info: KakaoUserInfo = client
        .get("https://kapi.kakao.com/v2/user/me")
        .bearer_auth(access_token)
        .send()
        .await
        .context("Kakao 사용자 정보 조회 실패")?
        .json()
        .await
        .context("Kakao 사용자 정보 파싱 실패")?;

    let account = info.kakao_account.as_ref();
    let profile = account.and_then(|a| a.profile.as_ref());

    Ok(OAuthUser {
        provider_id: info.id.to_string(),
        email: account.and_then(|a| a.email.clone()),
        nickname: profile
            .and_then(|p| p.nickname.clone())
            .unwrap_or_else(|| "Kakao 사용자".to_string()),
        profile_image_url: profile.and_then(|p| p.profile_image_url.clone()),
    })
}

async fn fetch_naver_user(client: &Client, access_token: &str) -> AppResult<OAuthUser> {
    let info: NaverUserInfo = client
        .get("https://openapi.naver.com/v1/nid/me")
        .bearer_auth(access_token)
        .send()
        .await
        .context("Naver 사용자 정보 조회 실패")?
        .json()
        .await
        .context("Naver 사용자 정보 파싱 실패")?;

    Ok(OAuthUser {
        provider_id: info.response.id,
        email: info.response.email,
        nickname: info.response.name.unwrap_or_else(|| {
            info.response
                .nickname
                .unwrap_or_else(|| "Naver 사용자".to_string())
        }),
        profile_image_url: info.response.profile_image,
    })
}

// ── DB: find or create user ───────────────────────────────────────────────────

async fn find_or_create_user(
    provider: &str,
    user: OAuthUser,
    config: &AppConfig,
    db: &PgPool,
) -> AppResult<AuthResponse> {
    // 1. Find by (provider, provider_id)
    let existing = sqlx::query_as::<_, (i64, Option<String>, String, Option<String>)>(
        "SELECT id, email, nickname, profile_image_url FROM tb_user \
         WHERE oauth_provider = $1 AND oauth_id = $2",
    )
    .bind(provider)
    .bind(&user.provider_id)
    .fetch_optional(db)
    .await
    .context("사용자 조회 실패")?;

    if let Some((id, email, nickname, profile_image_url)) = existing {
        let token = create_token(id, &config.jwt_secret, config.jwt_expiry_hours)?;
        return Ok(make_response(token, id, email, nickname, profile_image_url));
    }

    // 2. If email provided, check if local account exists → link it
    if let Some(ref email) = user.email {
        let by_email = sqlx::query_as::<_, (i64, Option<String>, String, Option<String>)>(
            "SELECT id, email, nickname, profile_image_url FROM tb_user WHERE email = $1",
        )
        .bind(email)
        .fetch_optional(db)
        .await
        .context("이메일로 사용자 조회 실패")?;

        if let Some((id, db_email, nickname, profile_image_url)) = by_email {
            // Link this OAuth provider to the existing account
            sqlx::query("UPDATE tb_user SET oauth_provider = $1, oauth_id = $2 WHERE id = $3")
                .bind(provider)
                .bind(&user.provider_id)
                .bind(id)
                .execute(db)
                .await
                .context("OAuth 계정 연결 실패")?;

            let token = create_token(id, &config.jwt_secret, config.jwt_expiry_hours)?;
            return Ok(make_response(
                token,
                id,
                db_email,
                nickname,
                profile_image_url,
            ));
        }
    }

    // 3. Create new user
    // email placeholder when provider doesn't return one
    let email = user
        .email
        .clone()
        .unwrap_or_else(|| format!("{}_{}@oauth.aurora", provider, user.provider_id));

    let (id, db_email, nickname, profile_image_url) =
        sqlx::query_as::<_, (i64, Option<String>, String, Option<String>)>(
            r#"
        INSERT INTO tb_user (email, oauth_provider, oauth_id, nickname, profile_image_url)
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id, email, nickname, profile_image_url
        "#,
        )
        .bind(&email)
        .bind(provider)
        .bind(&user.provider_id)
        .bind(&user.nickname)
        .bind(&user.profile_image_url)
        .fetch_one(db)
        .await
        .context("OAuth 사용자 생성 실패")?;

    // Default bookmark folder
    sqlx::query("INSERT INTO tb_bookmark_folder (user_id, name) VALUES ($1, '기본 여행')")
        .bind(id)
        .execute(db)
        .await
        .context("기본 북마크 폴더 생성 실패")?;

    let token = create_token(id, &config.jwt_secret, config.jwt_expiry_hours)?;
    Ok(make_response(
        token,
        id,
        db_email,
        nickname,
        profile_image_url,
    ))
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn callback_uri(provider: &str, config: &AppConfig) -> String {
    format!(
        "{}/v1/auth/oauth/{}/callback",
        config.oauth_redirect_base, provider
    )
}

fn require_config<'a>(val: Option<&'a str>, provider: &str) -> AppResult<&'a str> {
    val.ok_or_else(|| AppError::Validation(format!("{} OAuth가 설정되지 않았습니다.", provider)))
}

fn make_response(
    token: String,
    id: i64,
    email: Option<String>,
    nickname: String,
    profile_image_url: Option<String>,
) -> AuthResponse {
    AuthResponse {
        access_token: token,
        token_type: "Bearer".to_string(),
        user: UserProfile {
            id,
            email: email.unwrap_or_default(),
            nickname,
            profile_image_url,
        },
    }
}
