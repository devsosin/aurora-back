use anyhow::Context;
use sqlx::{FromRow, PgPool};

use crate::{
    dto::article::{
        ArticleListItem, ArticleRouteResponse, ArticleSummaryResponse, PlaceInTimeline,
        PlaceTimelineItem, RoutePoint, SearchArticlesRequest, SearchArticlesResponse,
    },
    error::{AppError, AppResult},
    services::place,
};

const DEFAULT_PAGE_SIZE: i64 = 10;
const MAX_PAGE_SIZE: i64 = 50;

#[derive(Debug, FromRow)]
struct ArticleListRow {
    id: i64,
    thumbnail: Option<String>,
    title: String,
    summary: Option<String>,
    quality: Option<f32>,
    keywords: Option<Vec<String>>,
}

#[derive(Debug, FromRow)]
#[allow(dead_code)]
struct ArticleDetailRow {
    id: i64,
    title: String,
    link: String,
    summary: Option<String>,
    continent: Option<String>,
    country: Option<Vec<String>>,
    city: Option<Vec<String>>,
    post_type: Option<String>,
    companion: Option<String>,
    duration: Option<String>,
    budget_level: Option<String>,
    best_season: Option<String>,
    quality: Option<f32>,
    keywords: Option<Vec<String>>,
}

#[derive(Debug, FromRow)]
struct PlaceTimelineRow {
    sequence: Option<i32>,
    /// The linked place. It differs from `place_id` when that place was merged.
    stored_place_id: i32,
    place_id: i32,
    name: String,
    lat: f64,
    lng: f64,
    category: String,
    formatted_address: Option<String>,
    rating: Option<f32>,
    google_name: Option<String>,
    review_context: Option<String>,
}

#[derive(Debug, FromRow)]
struct ThemeRow {
    name: String,
}

#[derive(Debug, FromRow)]
struct RouteRow {
    sequence: Option<i32>,
    /// The linked place. It differs from `place_id` when that place was merged.
    stored_place_id: i32,
    place_id: i32,
    lat: f64,
    lng: f64,
    name: String,
}

pub async fn search_articles(
    db: &PgPool,
    req: SearchArticlesRequest,
    user_id: Option<i64>,
) -> AppResult<SearchArticlesResponse> {
    let page = req.page.unwrap_or(0).max(0);
    let page_size = req
        .page_size
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .clamp(1, MAX_PAGE_SIZE);
    let offset = page * page_size;

    let (west, south, east, north) = match &req.bounds {
        Some(b) => (Some(b.west), Some(b.south), Some(b.east), Some(b.north)),
        None => (None, None, None, None),
    };

    let filters = req.filters.as_ref();
    let continent = filters.and_then(|f| f.continent.as_deref());
    let country = filters.and_then(|f| f.country.as_deref());
    let city = filters.and_then(|f| f.city.as_deref());
    let post_type = filters.and_then(|f| f.post_type.as_deref());
    let companion = filters.and_then(|f| f.companion.as_deref());
    let duration = filters.and_then(|f| f.duration.as_deref());
    let budget = filters.and_then(|f| f.budget.as_deref());
    let best_season = filters.and_then(|f| f.best_season.as_deref());
    let keyword = filters.and_then(|f| f.keyword.as_deref());

    // An article is also found by any name of a place it visits, whatever its text calls it.
    let named_places = match keyword {
        Some(keyword) => place::ids_named(db, keyword).await?,
        None => Vec::new(),
    };

    let themes: Option<Vec<String>> = filters
        .and_then(|f| f.themes.as_ref())
        .filter(|t| !t.is_empty())
        .cloned();

    let rows = sqlx::query_as::<_, ArticleListRow>(
        r#"
        SELECT DISTINCT
            a.id, a.thumbnail, a.title, a.summary, a.quality, a.keywords
        FROM tb_article_metadata a
        INNER JOIN tb_mentioned_place mp ON mp.article_id = a.id
        LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
        INNER JOIN tb_place p ON p.id = COALESCE(r.new_place_id, mp.place_id)
        WHERE
            ($1::double precision IS NULL
                OR p.geom && ST_MakeEnvelope($1, $2, $3, $4, 4326))
            AND ($5::text IS NULL OR a.continent = $5)
            AND ($6::text IS NULL OR $6 = ANY(a.country))
            AND ($7::text IS NULL OR $7 = ANY(a.city))
            AND ($8::text IS NULL OR a.post_type = $8)
            AND ($9::text IS NULL OR a.companion = $9)
            AND ($10::text IS NULL OR a.duration = $10)
            AND ($11::text IS NULL OR a.budget_level = $11)
            AND ($12::text IS NULL OR a.best_season = $12)
            AND ($13::text IS NULL OR a.id IN (
                SELECT id FROM tb_article_metadata
                WHERE search_vector @@ plainto_tsquery('simple', $13)
                UNION
                SELECT article_id FROM tb_mentioned_place WHERE place_id = ANY($17)
            ))
            AND (
                $14::text[] IS NULL
                OR (
                    SELECT COUNT(DISTINCT t.id)
                    FROM tb_theme_meta tm
                    JOIN tb_theme t ON t.id = tm.theme_id
                    WHERE tm.article_id = a.id
                      AND t.name = ANY($14)
                ) = cardinality($14::text[])
            )
        ORDER BY a.quality DESC NULLS LAST
        LIMIT $15 OFFSET $16
        "#,
    )
    .bind(west)
    .bind(south)
    .bind(east)
    .bind(north)
    .bind(continent)
    .bind(country)
    .bind(city)
    .bind(post_type)
    .bind(companion)
    .bind(duration)
    .bind(budget)
    .bind(best_season)
    .bind(keyword)
    .bind(themes.clone())
    .bind(page_size)
    .bind(offset)
    .bind(&named_places)
    .fetch_all(db)
    .await
    .context("아티클 검색 중 오류가 발생했습니다.")?;

    let total: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(DISTINCT a.id)
        FROM tb_article_metadata a
        INNER JOIN tb_mentioned_place mp ON mp.article_id = a.id
        LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
        INNER JOIN tb_place p ON p.id = COALESCE(r.new_place_id, mp.place_id)
        WHERE
            ($1::double precision IS NULL
                OR p.geom && ST_MakeEnvelope($1, $2, $3, $4, 4326))
            AND ($5::text IS NULL OR a.continent = $5)
            AND ($6::text IS NULL OR $6 = ANY(a.country))
            AND ($7::text IS NULL OR $7 = ANY(a.city))
            AND ($8::text IS NULL OR a.post_type = $8)
            AND ($9::text IS NULL OR a.companion = $9)
            AND ($10::text IS NULL OR a.duration = $10)
            AND ($11::text IS NULL OR a.budget_level = $11)
            AND ($12::text IS NULL OR a.best_season = $12)
            AND ($13::text IS NULL OR a.id IN (
                SELECT id FROM tb_article_metadata
                WHERE search_vector @@ plainto_tsquery('simple', $13)
                UNION
                SELECT article_id FROM tb_mentioned_place WHERE place_id = ANY($15)
            ))
            AND (
                $14::text[] IS NULL
                OR (
                    SELECT COUNT(DISTINCT t.id)
                    FROM tb_theme_meta tm
                    JOIN tb_theme t ON t.id = tm.theme_id
                    WHERE tm.article_id = a.id
                      AND t.name = ANY($14)
                ) = cardinality($14::text[])
            )
        "#,
    )
    .bind(west)
    .bind(south)
    .bind(east)
    .bind(north)
    .bind(continent)
    .bind(country)
    .bind(city)
    .bind(post_type)
    .bind(companion)
    .bind(duration)
    .bind(budget)
    .bind(best_season)
    .bind(keyword)
    .bind(themes)
    .bind(&named_places)
    .fetch_one(db)
    .await
    .context("아티클 총 개수 조회 중 오류가 발생했습니다.")?;

    if rows.is_empty() {
        return Ok(SearchArticlesResponse {
            articles: vec![],
            has_more: false,
            total,
        });
    }

    // ── Batch fetch bookmarks for current user ────────────────────────────────
    let bookmarked_ids: std::collections::HashSet<i64> = if let Some(uid) = user_id {
        let article_ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        sqlx::query_scalar(
            r#"
            SELECT article_id FROM tb_bookmark
            WHERE user_id = $1 AND article_id = ANY($2) AND bookmark_type = 'ARTICLE'
            "#,
        )
        .bind(uid)
        .bind(&article_ids)
        .fetch_all(db)
        .await
        .context("북마크 조회 중 오류가 발생했습니다.")?
        .into_iter()
        .collect()
    } else {
        std::collections::HashSet::new()
    };

    // ── Assemble response ─────────────────────────────────────────────────────
    let articles: Vec<ArticleListItem> = rows
        .into_iter()
        .map(|r| ArticleListItem {
            is_bookmarked: bookmarked_ids.contains(&r.id),
            id: r.id,
            thumbnail: r.thumbnail,
            title: r.title,
            summary: r.summary.unwrap_or_default(),
            quality: r.quality.unwrap_or(0.0),
            keywords: r.keywords.unwrap_or_default(),
        })
        .collect();

    let has_more = offset + (articles.len() as i64) < total;

    Ok(SearchArticlesResponse {
        articles,
        has_more,
        total,
    })
}

pub async fn get_article(db: &PgPool, id: i64) -> AppResult<ArticleSummaryResponse> {
    let row = sqlx::query_as::<_, ArticleDetailRow>(
        r#"
        SELECT id, title, link, summary,
               continent, country, city,
               post_type, companion, duration, budget_level, best_season,
               quality, keywords
        FROM tb_article_metadata
        WHERE id = $1
        "#,
    )
    .bind(id)
    .fetch_optional(db)
    .await
    .context("아티클 조회 중 오류가 발생했습니다.")?
    .ok_or_else(|| AppError::NotFound(format!("아티클 {}을 찾을 수 없습니다.", id)))?;

    let mut place_rows = sqlx::query_as::<_, PlaceTimelineRow>(
        r#"
        SELECT
            mp.sequence,
            mp.place_id  AS stored_place_id,
            p.id          AS place_id,
            p.name,
            ST_Y(p.geom)  AS lat,
            ST_X(p.geom)  AS lng,
            p.category,
            p.formatted_address,
            p.rating,
            p.google_name,
            mp.review_context
        FROM tb_mentioned_place mp
        LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
        JOIN tb_place p ON p.id = COALESCE(r.new_place_id, mp.place_id)
        WHERE mp.article_id = $1
        ORDER BY mp.sequence ASC NULLS LAST
        "#,
    )
    .bind(id)
    .fetch_all(db)
    .await
    .context("장소 타임라인 조회 중 오류가 발생했습니다.")?;
    place_rows.dedup_by(|next, kept| {
        let repeats = repeats_merged(
            (next.stored_place_id, next.place_id),
            (&mut kept.stored_place_id, kept.place_id),
        );
        if repeats && kept.review_context.is_none() {
            kept.review_context = next.review_context.take();
        }
        repeats
    });

    let theme_rows = sqlx::query_as::<_, ThemeRow>(
        r#"
        SELECT t.name
        FROM tb_theme_meta tm
        JOIN tb_theme t ON t.id = tm.theme_id
        WHERE tm.article_id = $1
        "#,
    )
    .bind(id)
    .fetch_all(db)
    .await
    .context("테마 조회 중 오류가 발생했습니다.")?;

    let place_timeline = place_rows
        .into_iter()
        .enumerate()
        .map(|(i, p)| PlaceTimelineItem {
            order: p.sequence.unwrap_or(i as i32 + 1),
            place: PlaceInTimeline {
                id: p.place_id,
                name: p.name,
                lat: p.lat,
                lng: p.lng,
                category: p.category,
                formatted_address: p.formatted_address,
                rating: p.rating,
                google_name: p.google_name,
            },
            review_context: p.review_context,
        })
        .collect();

    let themes = theme_rows.into_iter().map(|t| t.name).collect();

    let best_seasons = row.best_season.map(|s| {
        s.split('/')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
    });

    Ok(ArticleSummaryResponse {
        id: row.id,
        title: row.title,
        original_url: row.link,
        quality: row.quality.unwrap_or(0.0),
        place_timeline,
        keywords: row.keywords.unwrap_or_default(),
        summary: row.summary.unwrap_or_default(),
        themes,
        continent: row.continent,
        country: row.country.and_then(|v| v.into_iter().next()),
        city: row.city.and_then(|v| v.into_iter().next()),
        post_type: row.post_type,
        duration: row.duration,
        budget: row.budget_level,
        best_seasons,
    })
}

pub async fn get_article_route(db: &PgPool, article_id: i64) -> AppResult<ArticleRouteResponse> {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tb_article_metadata WHERE id = $1)")
            .bind(article_id)
            .fetch_one(db)
            .await
            .context("아티클 존재 여부 확인 중 오류")?;

    if !exists {
        return Err(AppError::NotFound(format!(
            "아티클 {}을 찾을 수 없습니다.",
            article_id
        )));
    }

    let mut rows = sqlx::query_as::<_, RouteRow>(
        r#"
        SELECT
            mp.sequence,
            mp.place_id  AS stored_place_id,
            p.id   AS place_id,
            ST_Y(p.geom) AS lat,
            ST_X(p.geom) AS lng,
            p.name
        FROM tb_mentioned_place mp
        LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
        JOIN tb_place p ON p.id = COALESCE(r.new_place_id, mp.place_id)
        WHERE mp.article_id = $1
        ORDER BY mp.sequence ASC NULLS LAST
        "#,
    )
    .bind(article_id)
    .fetch_all(db)
    .await
    .context("아티클 동선 조회 중 오류가 발생했습니다.")?;
    rows.dedup_by(|next, kept| {
        repeats_merged(
            (next.stored_place_id, next.place_id),
            (&mut kept.stored_place_id, kept.place_id),
        )
    });

    let route = rows
        .into_iter()
        .enumerate()
        .map(|(i, r)| RoutePoint {
            sequence: r.sequence.unwrap_or(i as i32 + 1),
            place_id: r.place_id,
            lat: r.lat,
            lng: r.lng,
            name: r.name,
        })
        .collect();

    Ok(ArticleRouteResponse { article_id, route })
}

/// Whether two rows in a row show one place only because their places were merged. The same place
/// linked twice is left as it is. `kept` then takes the ID of the row that goes, so the one after
/// it is compared with its true neighbour.
pub(crate) fn repeats_merged(next: (i32, i32), kept: (&mut i32, i32)) -> bool {
    let repeats = next.1 == kept.1 && next.0 != *kept.0;
    if repeats {
        *kept.0 = next.0;
    }
    repeats
}
