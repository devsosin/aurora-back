use axum::{
    extract::{Query, State},
    http::{header, HeaderName, StatusCode},
    response::{Html, IntoResponse, Response},
    Json,
};

use crate::{
    dto::{
        auth::AccountResponse,
        consent::{ConsentRequest, ConsentTextResponse, WithdrawQuery},
    },
    error::{AppError, AppResult},
    middleware::{auth::Session, json::JsonBody},
    services::{
        self,
        consent::{Source, WORDING, WORDING_VERSION},
        letter::{korean_date, CONTACT},
    },
    AppState,
};

const PAGE_HEADERS: [(HeaderName, &str); 4] = [
    (header::CACHE_CONTROL, "no-store"),
    (header::REFERRER_POLICY, "no-referrer"),
    (header::X_FRAME_OPTIONS, "DENY"),
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; style-src 'unsafe-inline'",
    ),
];

pub async fn get_text() -> Json<ConsentTextResponse> {
    Json(ConsentTextResponse {
        version: WORDING_VERSION,
        text: WORDING,
    })
}

pub async fn change(
    State(state): State<AppState>,
    session: Session,
    JsonBody(payload): JsonBody<ConsentRequest>,
) -> AppResult<Json<AccountResponse>> {
    if payload.agreed {
        let version = payload
            .version
            .ok_or_else(|| AppError::BadRequest("요청 형식이 올바르지 않아요.".to_owned()))?;
        services::consent::agree(&state.db, &state.limits, session.user_id, version).await?;
    } else {
        services::consent::withdraw(&state.db, session.user_id, Source::Account).await?;
    }
    state.notices.notify_one();
    let account = services::auth::get_account(&state.db, session.user_id).await?;
    Ok(Json(account))
}

/// Changes nothing: programs that check mails open links by themselves.
pub async fn withdraw_page(
    State(state): State<AppState>,
    Query(query): Query<WithdrawQuery>,
) -> AppResult<Response> {
    let found = services::consent::find_by_token(&state.db, &query.token).await?;
    if found.is_none() {
        return Ok(unknown_link());
    }
    Ok(page(
        StatusCode::OK,
        "<h1>광고 메일 수신거부</h1>\n\
         <p>오로라의 광고성 정보 수신 동의를 철회할까요?</p>\n\
         <p lang=\"en\">Unsubscribe from Aurora advertising e-mails?</p>\n\
         <form method=\"post\"><button>수신거부 (Unsubscribe)</button></form>",
    ))
}

/// The button of the page above. Mail programs send it too, for `List-Unsubscribe-Post` (RFC 8058).
pub async fn withdraw(
    State(state): State<AppState>,
    Query(query): Query<WithdrawQuery>,
) -> AppResult<Response> {
    let Some(user_id) = services::consent::find_by_token(&state.db, &query.token).await? else {
        return Ok(unknown_link());
    };
    let withdrawn = services::consent::withdraw(&state.db, user_id, Source::Link).await?;
    state.notices.notify_one();
    let result = match withdrawn {
        Some(at) => format!(
            "<p>{}에 오로라의 광고성 정보 수신 동의를 철회하셨고, 철회가 정상적으로 처리됐어요. \
             앞으로 광고 메일을 보내지 않아요.</p>",
            korean_date(at)
        ),
        None => {
            "<p>오로라의 광고성 정보 수신에 동의하지 않은 상태예요. 광고 메일을 보내지 않아요.</p>"
                .to_owned()
        }
    };
    Ok(page(
        StatusCode::OK,
        &format!(
            "<h1>광고 메일 수신거부</h1>\n{result}\n\
             <p lang=\"en\">You will get no advertising e-mails from Aurora.</p>"
        ),
    ))
}

fn unknown_link() -> Response {
    page(
        StatusCode::NOT_FOUND,
        &format!(
            "<h1>사용할 수 없는 링크예요</h1>\n\
             <p>계정을 삭제했다면 광고 메일은 더 이상 보내지 않아요. \
             그래도 메일이 온다면 {CONTACT}으로 알려 주세요.</p>\n\
             <p lang=\"en\">This link is not valid. Please write to {CONTACT}.</p>"
        ),
    )
}

fn page(status: StatusCode, body: &str) -> Response {
    let html = format!(
        "<!doctype html>\n<html lang=\"ko\"><head><meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n\
         <meta name=\"robots\" content=\"noindex\"><title>오로라</title>\n\
         <style>body{{font:16px/1.6 sans-serif;max-width:32rem;margin:3rem auto;padding:0 1rem}}\
         h1{{font-size:1.3rem}}button{{font:inherit;padding:.6rem 1.2rem}}</style></head>\n\
         <body>{body}</body></html>\n"
    );
    (status, PAGE_HEADERS, Html(html)).into_response()
}
