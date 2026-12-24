//! Which account a social login ends up in. Providers are not called.

mod common;

use axum::http::StatusCode;
use backend::services::oauth::{find_or_create_user, OAuthUser};
use serde_json::json;
use sqlx::PgPool;

use common::{app, post_json, test_config};

const EMAIL: &str = "user@example.com";

fn social_user(provider_id: &str) -> OAuthUser {
    OAuthUser {
        provider_id: provider_id.to_string(),
        email: Some(EMAIL.to_string()),
        nickname: "social".to_string(),
        profile_image_url: None,
    }
}

async fn signup(db: &PgPool) {
    let (status, _) = post_json(
        app(db.clone(), test_config()),
        "/v1/auth/signup",
        json!({
            "email": EMAIL,
            "nickname": "tester",
            "password": "password123",
            "passwordConfirm": "password123",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
}

async fn accounts(db: &PgPool) -> Vec<(String, String)> {
    sqlx::query_as("SELECT oauth_provider, oauth_id FROM tb_user ORDER BY id")
        .fetch_all(db)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn matching_email_does_not_join_a_password_account(db: PgPool) {
    signup(&db).await;

    let result = find_or_create_user("google", social_user("g1"), &test_config(), &db).await;

    let message = result.err().unwrap().to_string();
    assert!(message.contains("이메일 로그인"), "{message}");
    assert_eq!(
        accounts(&db).await,
        [("local".to_string(), EMAIL.to_string())]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn returning_social_user_gets_the_same_account(db: PgPool) {
    let config = test_config();
    let first = find_or_create_user("google", social_user("g1"), &config, &db)
        .await
        .unwrap();

    let second = find_or_create_user("google", social_user("g1"), &config, &db)
        .await
        .unwrap();

    assert_eq!(second.user.id, first.user.id);
    assert_eq!(accounts(&db).await.len(), 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn already_linked_password_account_keeps_working(db: PgPool) {
    signup(&db).await;
    sqlx::query("UPDATE tb_user SET oauth_provider = 'google', oauth_id = 'g1'")
        .execute(&db)
        .await
        .unwrap();

    let result = find_or_create_user("google", social_user("g1"), &test_config(), &db).await;

    assert_eq!(result.unwrap().user.nickname, "tester");
}
