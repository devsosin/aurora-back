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

pub struct OAuthUser {
    pub provider_id: String,
    /// Only set when the provider does not report the address as unverified
    pub email: Option<String>,
    pub nickname: String,
    pub profile_image_url: Option<String>,
}

// ── Auth URL builder ──────────────────────────────────────────────────────────

/// Builds the provider's authorization URL.
/// The provider returns `state` unchanged to the callback.
pub fn get_auth_url(provider: &str, state: &str, config: &AppConfig) -> AppResult<String> {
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
                .append_pair("state", state);
            url.to_string()
        }
        "kakao" => {
            let client_id = require_config(config.kakao_client_id.as_deref(), "Kakao")?;
            let mut url = reqwest::Url::parse("https://kauth.kakao.com/oauth/authorize").unwrap();
            url.query_pairs_mut()
                .append_pair("client_id", client_id)
                .append_pair("redirect_uri", &backend_callback)
                .append_pair("response_type", "code")
                .append_pair("state", state);
            url.to_string()
        }
        "naver" => {
            let client_id = require_config(config.naver_client_id.as_deref(), "Naver")?;
            let mut url = reqwest::Url::parse("https://nid.naver.com/oauth2.0/authorize").unwrap();
            url.query_pairs_mut()
                .append_pair("client_id", client_id)
                .append_pair("redirect_uri", &backend_callback)
                .append_pair("response_type", "code")
                .append_pair("state", state);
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
    #[serde(default)]
    verified_email: bool,
    name: Option<String>,
    picture: Option<String>,
}

impl From<GoogleUserInfo> for OAuthUser {
    fn from(info: GoogleUserInfo) -> Self {
        OAuthUser {
            provider_id: info.id,
            email: info.email.filter(|_| info.verified_email),
            nickname: info.name.unwrap_or_else(|| "Google 사용자".to_string()),
            profile_image_url: info.picture,
        }
    }
}

impl From<KakaoUserInfo> for OAuthUser {
    fn from(info: KakaoUserInfo) -> Self {
        let (email, profile) = match info.kakao_account {
            Some(a) => (
                a.email.filter(|_| a.is_email_valid && a.is_email_verified),
                a.profile,
            ),
            None => (None, None),
        };
        let (nickname, profile_image_url) = match profile {
            Some(p) => (p.nickname, p.profile_image_url),
            None => (None, None),
        };

        OAuthUser {
            provider_id: info.id.to_string(),
            email,
            nickname: nickname.unwrap_or_else(|| "Kakao 사용자".to_string()),
            profile_image_url,
        }
    }
}

/// Naver does not report whether the address is verified. The real name is never used.
impl From<NaverUserInfo> for OAuthUser {
    fn from(info: NaverUserInfo) -> Self {
        let info = info.response;
        OAuthUser {
            provider_id: info.id,
            email: info.email,
            nickname: info
                .nickname
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| format!("여행자_{:08x}", rand::random::<u32>())),
            profile_image_url: info.profile_image,
        }
    }
}

#[derive(Deserialize)]
struct KakaoUserInfo {
    id: i64,
    kakao_account: Option<KakaoAccount>,
}

#[derive(Deserialize)]
struct KakaoAccount {
    email: Option<String>,
    #[serde(default)]
    is_email_valid: bool,
    #[serde(default)]
    is_email_verified: bool,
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

    Ok(info.into())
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

    Ok(info.into())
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

    Ok(info.into())
}

// ── DB: find or create user ───────────────────────────────────────────────────

pub async fn find_or_create_user(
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

    // 2. Same email: never attach to a password account, since signup does not verify emails
    if let Some(ref email) = user.email {
        let by_email = sqlx::query_as::<_, (i64, Option<String>, String, Option<String>, bool)>(
            "SELECT id, email, nickname, profile_image_url, password_hash IS NOT NULL \
             FROM tb_user WHERE email = $1",
        )
        .bind(email)
        .fetch_optional(db)
        .await
        .context("이메일로 사용자 조회 실패")?;

        if let Some((id, db_email, nickname, profile_image_url, has_password)) = by_email {
            if has_password {
                return Err(AppError::Unauthorized(
                    "이미 이메일과 비밀번호로 가입된 계정입니다. 이메일 로그인을 이용해주세요."
                        .to_string(),
                ));
            }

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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn google(value: serde_json::Value) -> OAuthUser {
        serde_json::from_value::<GoogleUserInfo>(value)
            .unwrap()
            .into()
    }

    fn kakao(valid: bool, verified: bool) -> OAuthUser {
        serde_json::from_value::<KakaoUserInfo>(json!({
            "id": 1,
            "kakao_account": {
                "email": "a@example.com",
                "is_email_valid": valid,
                "is_email_verified": verified,
            },
        }))
        .unwrap()
        .into()
    }

    fn naver(value: serde_json::Value) -> OAuthUser {
        serde_json::from_value::<NaverUserInfo>(json!({ "response": value }))
            .unwrap()
            .into()
    }

    #[test]
    fn google_email_requires_verification() {
        let verified =
            google(json!({ "id": "1", "email": "a@example.com", "verified_email": true }));
        let unverified =
            google(json!({ "id": "1", "email": "a@example.com", "verified_email": false }));
        let unknown = google(json!({ "id": "1", "email": "a@example.com" }));

        assert_eq!(verified.email.as_deref(), Some("a@example.com"));
        assert_eq!(unverified.email, None);
        assert_eq!(unknown.email, None);
    }

    #[test]
    fn kakao_email_requires_valid_and_verified() {
        assert_eq!(kakao(true, true).email.as_deref(), Some("a@example.com"));
        assert_eq!(kakao(false, true).email, None);
        assert_eq!(kakao(true, false).email, None);
    }

    #[test]
    fn naver_uses_nickname_and_never_the_real_name() {
        let named = naver(json!({ "id": "1", "name": "실명", "nickname": "별명" }));
        let unnamed = naver(json!({ "id": "1", "name": "실명" }));

        assert_eq!(named.nickname, "별명");
        assert!(unnamed.nickname.starts_with("여행자_"));
    }
}
