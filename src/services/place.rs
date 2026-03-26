use anyhow::Context;
use sqlx::{FromRow, PgPool};

use crate::{
    dto::place::{MapPlacesRequest, PlaceMentionResponse, PlacePinResponse},
    error::{AppError, AppResult},
};

const MAX_PAGE_SIZE: i64 = 50;
/// Bounds span (degrees) above which clustering kicks in
const CLUSTER_THRESHOLD: f64 = 2.0;
/// Max individual pins returned when not clustering
const MAX_INDIVIDUAL_PINS: i64 = 500;
/// Number of cluster cells along the longest axis
const CLUSTER_CELLS: f64 = 15.0;

#[derive(Debug, FromRow)]
struct PlacePinRow {
    id: i32,
    name: String,
    category: String,
    lat: f64,
    lng: f64,
}

#[derive(Debug, FromRow)]
struct PlaceClusterRow {
    id: Option<i32>,
    name: Option<String>,
    category: Option<String>,
    lat: f64,
    lng: f64,
    count: i32,
}

#[derive(Debug, FromRow)]
struct PlaceMentionRow {
    article_id: i64,
    article_title: String,
    article_link: String,
    summary: Option<String>,
    quality_score: Option<f32>,
    review_context: Option<String>,
    sequence: Option<i32>,
}

pub async fn get_map_places(
    db: &PgPool,
    req: MapPlacesRequest,
    user_id: Option<i64>,
) -> AppResult<Vec<PlacePinResponse>> {
    let b = &req.bounds;
    let categories = req.categories.as_ref().filter(|c| !c.is_empty()).cloned();

    let span = (b.east - b.west).abs().max((b.north - b.south).abs());

    if span >= CLUSTER_THRESHOLD {
        get_clustered_places(db, b.west, b.south, b.east, b.north, categories, span).await
    } else {
        get_individual_places(db, b.west, b.south, b.east, b.north, categories, user_id).await
    }
}

async fn get_individual_places(
    db: &PgPool,
    west: f64,
    south: f64,
    east: f64,
    north: f64,
    categories: Option<Vec<String>>,
    user_id: Option<i64>,
) -> AppResult<Vec<PlacePinResponse>> {
    let rows = sqlx::query_as::<_, PlacePinRow>(
        r#"
        SELECT id, name, category, ST_Y(geom) AS lat, ST_X(geom) AS lng
        FROM tb_place
        WHERE geom && ST_MakeEnvelope($1, $2, $3, $4, 4326)
          AND ($5::text[] IS NULL OR category = ANY($5))
        ORDER BY id
        LIMIT $6
        "#,
    )
    .bind(west)
    .bind(south)
    .bind(east)
    .bind(north)
    .bind(&categories)
    .bind(MAX_INDIVIDUAL_PINS)
    .fetch_all(db)
    .await
    .context("지도 장소 조회 중 오류가 발생했습니다.")?;

    let bookmarked_ids: std::collections::HashSet<i32> = if let Some(uid) = user_id {
        let place_ids: Vec<i32> = rows.iter().map(|r| r.id).collect();
        sqlx::query_scalar(
            "SELECT place_id FROM tb_bookmark \
             WHERE user_id = $1 AND place_id = ANY($2) AND bookmark_type = 'PLACE'",
        )
        .bind(uid)
        .bind(&place_ids)
        .fetch_all(db)
        .await
        .context("장소 북마크 확인 중 오류가 발생했습니다.")?
        .into_iter()
        .collect()
    } else {
        std::collections::HashSet::new()
    };

    Ok(rows
        .into_iter()
        .map(|r| PlacePinResponse {
            is_bookmarked: bookmarked_ids.contains(&r.id),
            id: Some(r.id),
            name: Some(r.name),
            category: Some(r.category),
            lat: r.lat,
            lng: r.lng,
            count: 1,
        })
        .collect())
}

async fn get_clustered_places(
    db: &PgPool,
    west: f64,
    south: f64,
    east: f64,
    north: f64,
    categories: Option<Vec<String>>,
    span: f64,
) -> AppResult<Vec<PlacePinResponse>> {
    // epsilon scales with the bounds span so we get ~CLUSTER_CELLS cells
    let epsilon = span / CLUSTER_CELLS;

    let rows = sqlx::query_as::<_, PlaceClusterRow>(
        r#"
        WITH clustered AS (
            SELECT
                ST_ClusterDBSCAN(geom, eps := $6, minpoints := 1) OVER () AS cid,
                id, name, category, geom
            FROM tb_place
            WHERE geom && ST_MakeEnvelope($1, $2, $3, $4, 4326)
              AND ($5::text[] IS NULL OR category = ANY($5))
        )
        SELECT
            CASE WHEN COUNT(*) = 1 THEN MIN(id)       END AS id,
            CASE WHEN COUNT(*) = 1 THEN MIN(name)     END AS name,
            CASE WHEN COUNT(*) = 1 THEN MIN(category) END AS category,
            ST_Y(ST_Centroid(ST_Collect(geom)))            AS lat,
            ST_X(ST_Centroid(ST_Collect(geom)))            AS lng,
            COUNT(*)::int                                  AS count
        FROM clustered
        GROUP BY cid
        ORDER BY count DESC, MIN(id)
        "#,
    )
    .bind(west)
    .bind(south)
    .bind(east)
    .bind(north)
    .bind(&categories)
    .bind(epsilon)
    .fetch_all(db)
    .await
    .context("클러스터 장소 조회 중 오류가 발생했습니다.")?;

    Ok(rows
        .into_iter()
        .map(|r| PlacePinResponse {
            id: r.id,
            name: r.name,
            category: r.category,
            lat: r.lat,
            lng: r.lng,
            count: r.count,
            is_bookmarked: false, // clusters don't have individual bookmark state
        })
        .collect())
}

pub async fn get_place_mentions(
    db: &PgPool,
    place_id: i32,
    page: i64,
    page_size: i64,
) -> AppResult<Vec<PlaceMentionResponse>> {
    // Verify place exists
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tb_place WHERE id = $1)")
            .bind(place_id)
            .fetch_one(db)
            .await
            .context("장소 존재 여부 확인 중 오류")?;

    if !exists {
        return Err(AppError::NotFound(format!(
            "장소 {}를 찾을 수 없습니다.",
            place_id
        )));
    }

    let page_size = page_size.min(MAX_PAGE_SIZE).max(1);
    let offset = page.max(0) * page_size;

    let rows = sqlx::query_as::<_, PlaceMentionRow>(
        r#"
        SELECT
            a.id           AS article_id,
            a.title        AS article_title,
            a.link         AS article_link,
            a.summary,
            a.quality      AS quality_score,
            mp.review_context,
            mp.sequence
        FROM tb_mentioned_place mp
        JOIN tb_article_metadata a ON a.id = mp.article_id
        WHERE mp.place_id = $1
        ORDER BY a.quality DESC NULLS LAST
        LIMIT $2 OFFSET $3
        "#,
    )
    .bind(place_id)
    .bind(page_size)
    .bind(offset)
    .fetch_all(db)
    .await
    .context("장소 언급 아티클 조회 중 오류가 발생했습니다.")?;

    Ok(rows
        .into_iter()
        .map(|r| PlaceMentionResponse {
            article_id: r.article_id,
            article_title: r.article_title,
            article_link: r.article_link,
            summary: r.summary,
            quality_score: r.quality_score,
            review_context: r.review_context,
            sequence: r.sequence,
        })
        .collect())
}
