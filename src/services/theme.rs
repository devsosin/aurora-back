//! Themes of places. The active run of aurora-collector has them, from what people say about each
//! place (PLACE_THEMES.md there). A place that is in no active run gets its themes from its category
//! and from the share of its articles with each theme (DATA_PLAN.md 5).

use std::collections::HashMap;

use anyhow::Context;
use sqlx::{FromRow, PgPool};

use crate::{
    error::{AppError, AppResult},
    services::place,
};

/// The themes that people can choose. The others in `tb_theme` have next to no articles.
pub const THEMES: [&str; 9] = [
    "관광/명소",
    "식도락",
    "휴양/호캉스",
    "쇼핑",
    "자연/풍경",
    "액티비티/테마파크",
    "야경/도시",
    "문화/역사",
    "카페투어",
];

/// The themes about eating and drinking, whose lists are about the city itself.
pub const FOOD_THEMES: [&str; 2] = ["식도락", "카페투어"];

/// Score from which a place is one of that theme.
pub const MIN_SCORE: i16 = 2;
const CATEGORY_SCORE: i16 = 3;
/// Two or more articles, at least half of them with the theme.
const MOST_ARTICLES_SCORE: i16 = 2;
/// The same for a theme that some category stands for. Most articles about a city are about food,
/// so the articles alone would make every temple there a place to eat.
const MOST_ARTICLES_OTHER_CATEGORY_SCORE: i16 = 1;
const ONLY_ARTICLE_SCORE: i16 = 1;

/// The themes that no category stands for: only articles can tell.
const THEMES_WITHOUT_CATEGORY: [&str; 3] = ["자연/풍경", "야경/도시", "문화/역사"];

/// CTE `line`, over the place IDs in `$1` and the asked themes in `$3`: the lines that give a reason
/// to go, by the active run. `rank` 1 is the best of its place; `fits` = it is about an asked theme.
pub(crate) const LINES_SQL: &str = "line AS (
    SELECT place_id, mention_id, bool_or(fits) AS fits, min(rank) AS rank
    FROM (
        SELECT pt.place_id, said.mention_id, pt.theme_id IS NOT NULL AS fits,
            row_number() OVER (
                PARTITION BY pt.place_id
                ORDER BY pt.theme_id IS NULL, pt.score DESC, pt.author_count DESC, pt.theme_id,
                    said.position
            ) AS rank
        FROM tb_place_theme pt
        JOIN tb_place_theme_run run ON run.id = pt.run_id AND run.is_active
        LEFT JOIN tb_theme t ON t.id = pt.theme_id
        CROSS JOIN LATERAL unnest(pt.mention_ids) WITH ORDINALITY AS said(mention_id, position)
        WHERE pt.place_id = ANY($1) AND (pt.theme_id IS NULL OR t.name = ANY($3))
    ) AS ranked
    GROUP BY place_id, mention_id
)";

/// How surely a place is one of a theme.
#[derive(Debug, Clone)]
pub struct Theme {
    pub name: String,
    pub score: i16,
    /// People who mention the theme. 0 when the place is in no active run
    pub author_count: i32,
}

#[derive(Debug, FromRow)]
struct RunRow {
    place_id: i32,
    theme: Option<String>,
    score: i16,
    author_count: i32,
}

#[derive(Debug, FromRow)]
struct ArticleThemeRow {
    place_id: i32,
    theme: String,
    /// Articles of the place with this theme, of all its articles
    themed: i64,
    articles: i64,
}

fn of_category(category: &str) -> Option<&'static str> {
    match category {
        "식당" => Some("식도락"),
        "카페" => Some("카페투어"),
        "숙소" => Some("휴양/호캉스"),
        "쇼핑몰" => Some("쇼핑"),
        "관광명소" => Some("관광/명소"),
        "액티비티/테마파크" | "액티비티" => Some("액티비티/테마파크"),
        _ => None,
    }
}

/// A comma-separated list of theme names.
pub fn parse(names: Option<&str>) -> AppResult<Vec<String>> {
    let names = names.unwrap_or_default().split(',').map(str::trim);
    let mut themes = Vec::new();
    for name in names.filter(|name| !name.is_empty()) {
        if !THEMES.contains(&name) {
            return Err(AppError::Validation(format!(
                "알 수 없는 테마입니다: {name}"
            )));
        }
        if !themes.iter().any(|theme| theme == name) {
            themes.push(name.to_owned());
        }
    }
    Ok(themes)
}

/// Every theme with a score, the highest first, for kept places given with their category.
pub async fn of_places(db: &PgPool, places: &[(i32, &str)]) -> AppResult<HashMap<i32, Vec<Theme>>> {
    let computed = of_active_run(db, places).await?;
    with_articles(db, places, computed).await
}

/// The places that the active run knows, also those it found no theme for.
pub async fn of_active_run(
    db: &PgPool,
    places: &[(i32, &str)],
) -> AppResult<HashMap<i32, Vec<Theme>>> {
    let ids: Vec<i32> = places.iter().map(|(id, _)| *id).collect();
    let rows: Vec<RunRow> = sqlx::query_as(
        "SELECT pt.place_id, t.name AS theme, pt.score, pt.author_count
         FROM tb_place_theme pt
         JOIN tb_place_theme_run run ON run.id = pt.run_id AND run.is_active
         LEFT JOIN tb_theme t ON t.id = pt.theme_id
         WHERE pt.place_id = ANY($1)
         ORDER BY pt.score DESC, pt.author_count DESC, t.name",
    )
    .bind(ids)
    .fetch_all(db)
    .await
    .context("계산된 장소 테마 조회 중 오류가 발생했습니다.")?;
    let mut themes: HashMap<i32, Vec<Theme>> = HashMap::new();
    for row in rows {
        let of_place = themes.entry(row.place_id).or_default();
        if let Some(name) = row.theme {
            of_place.push(Theme {
                name,
                score: row.score,
                author_count: row.author_count,
            });
        }
    }
    Ok(themes)
}

/// Adds the places that `computed`, from the active run, does not have.
pub async fn with_articles(
    db: &PgPool,
    places: &[(i32, &str)],
    mut computed: HashMap<i32, Vec<Theme>>,
) -> AppResult<HashMap<i32, Vec<Theme>>> {
    let others: Vec<_> = places
        .iter()
        .copied()
        .filter(|(id, _)| !computed.contains_key(id))
        .collect();
    if !others.is_empty() {
        computed.extend(of_articles(db, &others).await?);
    }
    Ok(computed)
}

async fn of_articles(db: &PgPool, places: &[(i32, &str)]) -> AppResult<HashMap<i32, Vec<Theme>>> {
    let ids: Vec<i32> = places.iter().map(|(id, _)| *id).collect();
    let rows: Vec<ArticleThemeRow> = sqlx::query_as(
        r#"
        WITH visit AS MATERIALIZED (
            SELECT DISTINCT COALESCE(r.new_place_id, mp.place_id) AS place_id, mp.article_id
            FROM tb_mentioned_place mp
            LEFT JOIN tb_place_redirect r ON r.old_place_id = mp.place_id
            WHERE mp.place_id = ANY($1)
        ), total AS (
            SELECT place_id, count(*) AS articles FROM visit GROUP BY place_id
        )
        SELECT v.place_id, t.name AS theme, count(*) AS themed, total.articles
        FROM visit v
        JOIN total ON total.place_id = v.place_id
        JOIN tb_theme_meta tm ON tm.article_id = v.article_id
        JOIN tb_theme t ON t.id = tm.theme_id
        WHERE t.name = ANY($2)
        GROUP BY v.place_id, t.name, total.articles
        "#,
    )
    .bind(place::with_merged(db, &ids).await?)
    .bind(&THEMES[..])
    .fetch_all(db)
    .await
    .context("장소 테마 조회 중 오류가 발생했습니다.")?;

    let mut scores: HashMap<i32, HashMap<&str, i16>> = HashMap::new();
    for (id, category) in places {
        let of_place = scores.entry(*id).or_default();
        if let Some(theme) = of_category(category) {
            of_place.insert(theme, CATEGORY_SCORE);
        }
    }
    for row in &rows {
        let score = match row.articles {
            1 => ONLY_ARTICLE_SCORE,
            _ if row.themed * 2 < row.articles => continue,
            _ if THEMES_WITHOUT_CATEGORY.contains(&row.theme.as_str()) => MOST_ARTICLES_SCORE,
            _ => MOST_ARTICLES_OTHER_CATEGORY_SCORE,
        };
        if let Some(of_place) = scores.get_mut(&row.place_id) {
            *of_place.entry(&row.theme).or_default() += score;
        }
    }
    Ok(scores
        .into_iter()
        .map(|(id, scores)| {
            let themes = scores.into_iter().map(|(name, score)| Theme {
                name: name.to_owned(),
                score,
                author_count: 0,
            });
            let mut themes: Vec<_> = themes.collect();
            themes.sort_by(|a, b| b.score.cmp(&a.score).then(a.name.cmp(&b.name)));
            (id, themes)
        })
        .collect())
}
