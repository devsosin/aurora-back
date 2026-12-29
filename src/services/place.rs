use std::collections::HashSet;

use anyhow::Context;
use sqlx::{types::Json, FromRow, PgPool};

use crate::{
    dto::{
        city::PlaceReason,
        place::{
            MapPlacesRequest, PlaceArticle, PlaceArticlesResponse, PlaceDetailResponse,
            PlaceMentionResponse, PlacePinResponse, PlaceReasonsResponse, PlaceSearchItem,
            PlaceStatus, PlaceTheme,
        },
    },
    error::{AppError, AppResult},
    services::{
        city::{self, AUTHOR_SQL, COMPANIONS_SQL, REASON_ORDER_SQL},
        fact,
        map::MapCache,
        season::{self, Season},
        theme::{self, LINES_SQL},
    },
};

const MAX_PAGE_SIZE: i64 = 50;
/// Reasons and articles of a place on a page, when the request does not say
pub const DEFAULT_TEXT_PAGE: i64 = 10;
/// Bounds span (degrees) above which clustering kicks in
const CLUSTER_THRESHOLD: f64 = 2.0;
/// Max individual pins returned when not clustering
const MAX_INDIVIDUAL_PINS: i64 = 500;
/// Max places returned by a name search
const MAX_NAMED_PLACES: i64 = 20;
/// Longest text a name search accepts, the size of `tb_place.name`
const MAX_NAME_CHARS: usize = 255;
/// Number of cluster cells along the longest axis
const CLUSTER_CELLS: f64 = 15.0;

/// The lines that aurora-collector loads (LOAD_LINES.md there), as a table `(place_id, line)` of kept
/// places. A place's own line goes before that of a place merged into it.
pub(crate) const PLACE_LINES_SQL: &str = "(
    SELECT DISTINCT ON (COALESCE(r.new_place_id, l.place_id))
        COALESCE(r.new_place_id, l.place_id) AS place_id, l.line
    FROM tb_place_line l
    LEFT JOIN tb_place_redirect r ON r.old_place_id = l.place_id
    WHERE l.undone_at IS NULL
    ORDER BY COALESCE(r.new_place_id, l.place_id), r.new_place_id NULLS FIRST, l.id
)";

#[derive(Debug, FromRow)]
struct PlacePinRow {
    id: i32,
    name: String,
    category: String,
    lat: f64,
    lng: f64,
    status: Option<Json<PlaceStatus>>,
}

#[derive(Debug, FromRow)]
struct KeptPlaceRow {
    id: i32,
    name: String,
    category: String,
    lat: f64,
    lng: f64,
    line: Option<String>,
}

#[derive(Debug, FromRow)]
struct PlaceClusterRow {
    id: Option<i32>,
    name: Option<String>,
    category: Option<String>,
    lat: f64,
    lng: f64,
    count: i32,
    status: Option<Json<PlaceStatus>>,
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

#[derive(Debug, FromRow)]
struct PlaceArticleRow {
    id: i64,
    title: String,
    source_url: String,
    thumbnail: Option<String>,
    author: String,
    companions: Vec<String>,
}

impl From<PlaceArticleRow> for PlaceArticle {
    fn from(row: PlaceArticleRow) -> Self {
        PlaceArticle {
            id: row.id,
            title: row.title,
            source_url: row.source_url,
            thumbnail: row.thumbnail,
            companions: row.companions,
        }
    }
}

#[derive(Debug, FromRow)]
struct PlaceReasonRow {
    text: String,
    article_id: i64,
    source_url: String,
    companions: Vec<String>,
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
    let rows = sqlx::query_as::<_, PlacePinRow>(&format!(
        r#"
        SELECT id, name, category, ST_Y(geom) AS lat, ST_X(geom) AS lng, today.status
        FROM tb_place
        LEFT JOIN {statuses} AS today ON today.place_id = tb_place.id
        WHERE geom && ST_MakeEnvelope($1, $2, $3, $4, 4326)
          AND ($5::text[] IS NULL OR category = ANY($5))
          AND NOT EXISTS (SELECT 1 FROM tb_place_redirect r WHERE r.old_place_id = tb_place.id)
          AND today.is_closed IS NOT TRUE
        ORDER BY id
        LIMIT $6
        "#,
        statuses = fact::statuses_sql(),
    ))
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
            "SELECT COALESCE(r.new_place_id, b.place_id) FROM tb_bookmark b \
             LEFT JOIN tb_place_redirect r ON r.old_place_id = b.place_id \
             WHERE b.user_id = $1 AND b.bookmark_type = 'PLACE' \
               AND COALESCE(r.new_place_id, b.place_id) = ANY($2)",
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
            status: r.status.map(|Json(status)| status),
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

    let rows = sqlx::query_as::<_, PlaceClusterRow>(&format!(
        r#"
        WITH clustered AS (
            SELECT
                ST_ClusterDBSCAN(geom, eps := $6, minpoints := 1) OVER () AS cid,
                id, name, category, geom, today.status
            FROM tb_place
            LEFT JOIN {statuses} AS today ON today.place_id = tb_place.id
            WHERE geom && ST_MakeEnvelope($1, $2, $3, $4, 4326)
              AND ($5::text[] IS NULL OR category = ANY($5))
              AND NOT EXISTS (
                  SELECT 1 FROM tb_place_redirect r WHERE r.old_place_id = tb_place.id
              )
              AND today.is_closed IS NOT TRUE
        )
        SELECT
            CASE WHEN COUNT(*) = 1 THEN MIN(id)       END AS id,
            CASE WHEN COUNT(*) = 1 THEN MIN(name)     END AS name,
            CASE WHEN COUNT(*) = 1 THEN MIN(category) END AS category,
            ST_Y(ST_Centroid(ST_Collect(geom)))            AS lat,
            ST_X(ST_Centroid(ST_Collect(geom)))            AS lng,
            COUNT(*)::int                                  AS count,
            CASE WHEN COUNT(*) = 1 THEN MIN(status::text)::json END AS status
        FROM clustered
        GROUP BY cid
        ORDER BY count DESC, MIN(id)
        "#,
        statuses = fact::statuses_sql(),
    ))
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
            status: r.status.map(|Json(status)| status),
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
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tb_place WHERE id = $1)")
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

    let page_size = page_size.clamp(1, MAX_PAGE_SIZE);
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
        WHERE mp.place_id = ANY($1)
        ORDER BY a.quality DESC NULLS LAST
        LIMIT $2 OFFSET $3
        "#,
    )
    .bind(with_merged(db, &[place_id]).await?)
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

/// The page of reasons and articles that comes with the place is the first of the two lists below.
pub async fn get_place(
    db: &PgPool,
    map: &MapCache,
    place_id: i32,
    companion: Option<&str>,
) -> AppResult<PlaceDetailResponse> {
    city::check_companion(companion)?;
    let place = find_kept(db, place_id).await?;
    let ids = with_merged(db, &[place_id]).await?;

    let aliases: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM (
             SELECT DISTINCT ON (place_name_norm(name)) name, is_alias FROM (
                 SELECT name, FALSE AS is_alias FROM tb_place WHERE id = ANY($1)
                 UNION ALL
                 SELECT name, TRUE FROM tb_place_alias WHERE place_id = ANY($1)
             ) AS named
             WHERE place_name_norm(name) <> place_name_norm($2)
             ORDER BY place_name_norm(name), is_alias, name
         ) AS other ORDER BY is_alias, name",
    )
    .bind(&ids)
    .bind(&place.name)
    .fetch_all(db)
    .await
    .context("장소 별칭 조회 중 오류가 발생했습니다.")?;

    let facts = fact::of_place(db, place.id).await?;
    let articles = articles_of(db, &ids).await?;
    let reasons = reasons_of(db, &ids, companion).await?;
    let themes = theme::of_places(db, &[(place.id, &place.category)])
        .await?
        .remove(&place.id)
        .unwrap_or_default();
    let in_city = city::place_in_city(db, map, place.id, &ids).await?;
    let seasons = season::of_places(db, &[place.id], companion)
        .await?
        .remove(&place.id)
        .unwrap_or_default();

    let authors: HashSet<&str> = articles.iter().map(|a| a.author.as_str()).collect();
    let author_count = authors.len() as i64;
    let article_count = articles.len();
    let reason_count = reasons.len();

    Ok(PlaceDetailResponse {
        id: place.id,
        name: place.name,
        aliases,
        category: place.category,
        lat: place.lat,
        lng: place.lng,
        line: place.line,
        facts,
        themes: themes
            .into_iter()
            .filter(|theme| theme.score >= theme::MIN_SCORE)
            .map(|theme| PlaceTheme {
                name: theme.name,
                score: theme.score,
            })
            .collect(),
        author_count,
        in_city,
        seasons: seasons.into_iter().map(Season::into_detail).collect(),
        reasons: page_of(reasons, 0, DEFAULT_TEXT_PAGE),
        reason_count,
        articles: page_of(articles, 0, DEFAULT_TEXT_PAGE)
            .into_iter()
            .map(PlaceArticle::from)
            .collect(),
        article_count,
    })
}

pub async fn get_place_reasons(
    db: &PgPool,
    place_id: i32,
    companion: Option<&str>,
    page: i64,
    page_size: i64,
) -> AppResult<PlaceReasonsResponse> {
    city::check_companion(companion)?;
    find_kept(db, place_id).await?;
    let ids = with_merged(db, &[place_id]).await?;
    let reasons = reasons_of(db, &ids, companion).await?;
    let total = reasons.len();
    Ok(PlaceReasonsResponse {
        has_more: has_more(total, page, page_size),
        reasons: page_of(reasons, page, page_size),
        total,
    })
}

pub async fn get_place_articles(
    db: &PgPool,
    place_id: i32,
    page: i64,
    page_size: i64,
) -> AppResult<PlaceArticlesResponse> {
    find_kept(db, place_id).await?;
    let ids = with_merged(db, &[place_id]).await?;
    let articles = articles_of(db, &ids).await?;
    let total = articles.len();
    Ok(PlaceArticlesResponse {
        has_more: has_more(total, page, page_size),
        articles: page_of(articles, page, page_size)
            .into_iter()
            .map(PlaceArticle::from)
            .collect(),
        total,
    })
}

/// The place, or the one it was merged into.
async fn find_kept(db: &PgPool, place_id: i32) -> AppResult<KeptPlaceRow> {
    sqlx::query_as(&format!(
        "SELECT p.id, p.name, p.category, ST_Y(p.geom) AS lat, ST_X(p.geom) AS lng, line.line
         FROM tb_place p
         LEFT JOIN tb_place_redirect r ON r.old_place_id = $1
         LEFT JOIN {PLACE_LINES_SQL} AS line ON line.place_id = p.id
         WHERE p.id = COALESCE(r.new_place_id, $1)"
    ))
    .bind(place_id)
    .fetch_optional(db)
    .await
    .context("장소 조회 중 오류가 발생했습니다.")?
    .ok_or_else(|| AppError::NotFound(format!("장소 {place_id}를 찾을 수 없습니다.")))
}

/// Every article that names one of these places, the best first.
async fn articles_of(db: &PgPool, ids: &[i32]) -> AppResult<Vec<PlaceArticleRow>> {
    sqlx::query_as(&format!(
        "SELECT a.id, a.title, a.link AS source_url, a.thumbnail, {AUTHOR_SQL} AS author,
             {COMPANIONS_SQL} AS companions
         FROM tb_article_metadata a
         WHERE a.id IN (SELECT article_id FROM tb_mentioned_place WHERE place_id = ANY($1))
         ORDER BY a.quality DESC NULLS LAST, a.id"
    ))
    .bind(ids)
    .fetch_all(db)
    .await
    .context("장소의 아티클 조회 중 오류가 발생했습니다.")
    .map_err(Into::into)
}

/// What the articles say about these places, each text of an article once, in the order by which
/// the city lists choose their line.
async fn reasons_of(
    db: &PgPool,
    ids: &[i32],
    companion: Option<&str>,
) -> AppResult<Vec<PlaceReason>> {
    let rows: Vec<PlaceReasonRow> = sqlx::query_as(&format!(
        "WITH {LINES_SQL}
         SELECT text, article_id, source_url, companions
         FROM (
             SELECT mp.id AS mention_id, btrim(mp.review_context) AS text, a.id AS article_id,
                 a.link AS source_url, a.quality, {COMPANIONS_SQL} AS companions,
                 line.fits, line.rank
             FROM tb_mentioned_place mp
             JOIN tb_article_metadata a ON a.id = mp.article_id
             LEFT JOIN line ON line.mention_id = mp.id
             WHERE mp.place_id = ANY($1) AND btrim(mp.review_context) <> ''
         ) AS reason
         ORDER BY {REASON_ORDER_SQL}"
    ))
    .bind(ids)
    .bind(companion)
    .bind(&[] as &[&str])
    .fetch_all(db)
    .await
    .context("장소 이유 조회 중 오류가 발생했습니다.")?;
    let mut seen = HashSet::new();
    Ok(rows
        .into_iter()
        .filter(|r| seen.insert((r.article_id, r.text.clone())))
        .map(|r| PlaceReason {
            text: r.text,
            article_id: r.article_id,
            source_url: r.source_url,
            companions: r.companions,
        })
        .collect())
}

/// Page 0 is the first one.
fn page_of<T>(all: Vec<T>, page: i64, page_size: i64) -> Vec<T> {
    let size = page_size.clamp(1, MAX_PAGE_SIZE);
    let skipped = page.max(0).saturating_mul(size);
    all.into_iter()
        .skip(skipped as usize)
        .take(size as usize)
        .collect()
}

fn has_more(total: usize, page: i64, page_size: i64) -> bool {
    let size = page_size.clamp(1, MAX_PAGE_SIZE);
    page.max(0).saturating_add(1).saturating_mul(size) < total as i64
}

/// The places called exactly `name`, now or by an alias, and every place merged with one of them.
/// Spaces, punctuation and case do not count.
pub async fn ids_named(db: &PgPool, name: &str) -> AppResult<Vec<i32>> {
    let ids: Vec<i32> = sqlx::query_scalar(
        "SELECT id FROM tb_place WHERE place_name_keys(name) @> ARRAY[place_name_norm($1)]
         UNION
         SELECT place_id FROM tb_place_alias
         WHERE place_name_keys(name) @> ARRAY[place_name_norm($1)]",
    )
    .bind(name)
    .fetch_all(db)
    .await
    .context("장소 이름 조회 중 오류가 발생했습니다.")?;
    if ids.is_empty() {
        return Ok(ids);
    }
    with_merged(db, &ids).await
}

/// The IDs that show as the same places as these: the kept places and all merged into them.
pub(crate) async fn with_merged(db: &PgPool, ids: &[i32]) -> AppResult<Vec<i32>> {
    sqlx::query_scalar(
        "WITH kept AS (
             SELECT COALESCE(r.new_place_id, i.id) AS id
             FROM unnest($1::int[]) AS i(id)
             LEFT JOIN tb_place_redirect r ON r.old_place_id = i.id
         )
         SELECT id FROM kept
         UNION
         SELECT r.old_place_id FROM tb_place_redirect r JOIN kept ON kept.id = r.new_place_id",
    )
    .bind(ids)
    .fetch_all(db)
    .await
    .context("합쳐진 장소 조회 중 오류가 발생했습니다.")
    .map_err(Into::into)
}

/// Places with a name that has every word of `name` in it. The best match comes first, then the
/// place with the most links. Places that closed for good come after all others.
pub async fn search_places(
    db: &PgPool,
    name: &str,
    city: Option<&str>,
) -> AppResult<Vec<PlaceSearchItem>> {
    if name.trim().is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(AppError::Validation(format!(
            "검색어는 1~{MAX_NAME_CHARS}자여야 합니다."
        )));
    }
    // A name without brackets has one key, all of it, so the keys are made only for the others.
    // Normalized words have no `%`, `_` or `\`, so they need no escaping for LIKE.
    let rows = sqlx::query_as::<_, PlaceSearchItem>(&format!(
        r#"
        WITH query AS MATERIALIZED (
            SELECT place_name_norm($1) AS whole, (
                SELECT array_agg('%' || w || '%') FROM (
                    SELECT place_name_norm(w) AS w FROM regexp_split_to_table($1, '\s+') AS w
                ) AS s WHERE w <> ''
            ) AS words
        ), named AS (
            SELECT id AS place_id, name, name_norm AS norm, FALSE AS is_alias FROM tb_place
            UNION ALL
            SELECT place_id, name, name_norm, TRUE FROM tb_place_alias
        ), hit AS (
            SELECT COALESCE(r.new_place_id, n.place_id) AS id, n.name,
                n.is_alias OR r.new_place_id IS NOT NULL AS is_alias,
                CASE WHEN n.norm = q.whole
                          OR (n.name ~ '[(（\[]' AND place_name_keys(n.name) @> ARRAY[q.whole]) THEN 0
                     WHEN starts_with(n.norm, q.whole) THEN 1
                     ELSE 2 END AS rank
            FROM named n
            CROSS JOIN query q
            LEFT JOIN tb_place_redirect r ON r.old_place_id = n.place_id
            WHERE n.norm LIKE ALL ((SELECT words FROM query)::text[])
        ), best AS (
            SELECT DISTINCT ON (id) id, name, is_alias, rank
            FROM hit ORDER BY id, rank, is_alias, name
        )
        SELECT p.id, p.name, p.category, ST_Y(p.geom) AS lat, ST_X(p.geom) AS lng,
            CASE WHEN b.is_alias THEN b.name END AS matched_alias, today.status
        FROM best b
        JOIN tb_place p ON p.id = b.id
        LEFT JOIN {statuses} AS today ON today.place_id = p.id
        CROSS JOIN LATERAL (
            SELECT count(*) AS links, bool_or($2 = ANY(a.city)) AS in_city
            FROM tb_mentioned_place mp
            JOIN tb_article_metadata a ON a.id = mp.article_id
            WHERE mp.place_id IN (
                SELECT b.id UNION ALL
                SELECT r.old_place_id FROM tb_place_redirect r WHERE r.new_place_id = b.id
            )
        ) AS m
        WHERE $2::text IS NULL OR m.in_city
        ORDER BY today.is_closed IS TRUE, b.rank, m.links DESC, p.id
        LIMIT $3
        "#,
        statuses = fact::statuses_sql(),
    ))
    .bind(name)
    .bind(city)
    .bind(MAX_NAMED_PLACES)
    .fetch_all(db)
    .await
    .context("장소 검색 중 오류가 발생했습니다.")?;
    Ok(rows)
}
