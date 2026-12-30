//! No `Debug` on what holds a password, so that it cannot end up in a log.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub struct Credentials {
    pub email: String,
    pub password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignupRequest {
    pub email: String,
    pub password: String,
    /// Of the text that the person agreed to; missing without a consent
    pub ad_consent_version: Option<i32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResendRequest {
    pub request_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeRequest {
    pub request_id: String,
    pub code: String,
}

#[derive(Deserialize)]
pub struct PasswordCodeRequest {
    pub email: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResetPasswordRequest {
    pub request_id: String,
    pub code: String,
    pub new_password: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeSentResponse {
    /// Needed together with the code
    pub request_id: String,
    /// Seconds
    pub expires_in: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordRequest {
    pub password: String,
    pub new_password: String,
}

#[derive(Deserialize)]
pub struct DeleteAccountRequest {
    pub password: String,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AccountResponse {
    pub account_id: i64,
    pub email: String,
    /// False only for accounts from before that have not used a code yet
    pub email_verified: bool,
    pub ad_consent: bool,
    /// When it was given or withdrawn; `null` if there never was one
    pub ad_consent_changed_at: Option<DateTime<Utc>>,
}
