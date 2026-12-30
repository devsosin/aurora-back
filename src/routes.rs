use axum::{
    extract::Request,
    routing::{get, post},
    Router,
};
use tower_http::{cors::CorsLayer, trace::TraceLayer};

use crate::{handlers, AppState};

pub fn create_router(state: AppState) -> Router {
    Router::new()
        // Auth
        .route("/v1/auth/oauth/:provider", get(handlers::auth::oauth_url))
        .route(
            "/v1/auth/oauth/:provider/callback",
            get(handlers::auth::oauth_callback),
        )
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
        // The query of a request can hold codes and tokens, so only the path is logged.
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
        .layer(CorsLayer::permissive())
        .with_state(state)
}
