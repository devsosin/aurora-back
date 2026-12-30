use axum::{
    extract::{DefaultBodyLimit, Request},
    middleware::from_fn_with_state,
    routing::{get, post, put},
    Router,
};
use tower_http::{cors::CorsLayer, trace::TraceLayer};

use crate::{handlers, middleware::auth::own_page_only, AppState};

/// An address and two passwords fit many times.
const MAX_ACCOUNT_BODY: usize = 4 * 1024;
/// More than the limit of a trip, because the text of the request can be written less compactly.
const MAX_TRIP_BODY: usize = 256 * 1024;

pub fn create_router(state: AppState) -> Router {
    // Accounts and their trips: only for our own pages, so without CORS
    let own = Router::new()
        .route("/v1/auth/signup", post(handlers::auth::signup))
        .route(
            "/v1/auth/signup/resend",
            post(handlers::auth::resend_signup_code),
        )
        .route(
            "/v1/auth/signup/verify",
            post(handlers::auth::finish_signup),
        )
        .route(
            "/v1/auth/password-code",
            post(handlers::auth::send_password_code),
        )
        .route(
            "/v1/auth/password-reset",
            post(handlers::auth::reset_password),
        )
        .route("/v1/auth/login", post(handlers::auth::login))
        .route("/v1/auth/logout", post(handlers::auth::logout))
        .route(
            "/v1/auth/logout-all",
            post(handlers::auth::logout_everywhere),
        )
        .route(
            "/v1/me",
            get(handlers::auth::get_me).delete(handlers::auth::delete_me),
        )
        .route("/v1/me/password", post(handlers::auth::change_password))
        .route("/v1/ad-consent", get(handlers::consent::get_text))
        .route("/v1/me/ad-consent", put(handlers::consent::change))
        .layer(DefaultBodyLimit::max(MAX_ACCOUNT_BODY))
        .merge(
            Router::new()
                .route("/v1/trips", get(handlers::trip::list_trips))
                .route(
                    "/v1/trips/:id",
                    put(handlers::trip::save_trip).delete(handlers::trip::delete_trip),
                )
                .layer(DefaultBodyLimit::max(MAX_TRIP_BODY)),
        )
        .route_layer(from_fn_with_state(state.clone(), own_page_only));

    // Opened from a mail, and sent by mail programs: without a login, an origin or JSON
    let from_mail = Router::new().route(
        "/v1/ad-consent/withdraw",
        get(handlers::consent::withdraw_page).post(handlers::consent::withdraw),
    );

    let public = Router::new()
        // Articles
        .route(
            "/v1/articles/search",
            post(handlers::article::search_articles),
        )
        .route("/v1/articles/:id", get(handlers::article::get_article))
        .route(
            "/v1/articles/:id/route",
            get(handlers::article::get_article_route),
        )
        // Cities
        .route("/v1/cities", get(handlers::city::list_cities))
        .route(
            "/v1/cities/:city/picks",
            get(handlers::city::get_city_picks),
        )
        .route(
            "/v1/cities/:city/routes",
            get(handlers::city::get_city_routes),
        )
        // Map & Places
        .route("/v1/map/places", post(handlers::place::get_map_places))
        .route("/v1/map/picks", get(handlers::map::get_map_picks))
        .route("/v1/places/search", get(handlers::place::search_places))
        .route("/v1/places/:id", get(handlers::place::get_place))
        .route(
            "/v1/places/:id/reasons",
            get(handlers::place::get_place_reasons),
        )
        .route(
            "/v1/places/:id/articles",
            get(handlers::place::get_place_articles),
        )
        .route(
            "/v1/places/:id/mentions",
            get(handlers::place::get_place_mentions),
        )
        // Reports of visitors
        .route(
            "/v1/places/:id/reports",
            post(handlers::report::create_report),
        )
        .route("/v1/reports", get(handlers::report::list_reports))
        .layer(CorsLayer::permissive());

    public
        .merge(own)
        .merge(from_mail)
        // Only the path is logged, never the query.
        .layer(
            TraceLayer::new_for_http().make_span_with(|request: &Request| {
                // The target of the default span, so that the same log filters show it.
                tracing::debug_span!(
                    target: "tower_http::trace::make_span",
                    "request",
                    method = %request.method(),
                    path = request.uri().path(),
                    version = ?request.version(),
                )
            }),
        )
        .with_state(state)
}
