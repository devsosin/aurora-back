use serde::{Deserialize, Serialize};

/// What the person must see, word for word, before agreeing
#[derive(Serialize)]
pub struct ConsentTextResponse {
    pub version: i32,
    pub text: &'static str,
}

#[derive(Deserialize)]
pub struct ConsentRequest {
    pub agreed: bool,
    /// Of the text that was shown; needed to agree
    pub version: Option<i32>,
}

#[derive(Deserialize)]
pub struct WithdrawQuery {
    #[serde(default)]
    pub token: String,
}
